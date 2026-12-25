//! Windowed field comparison: the estimator's observation model. No dynamics are simulated.
//!
//! The engine scheme (velocity Verlet, `n` substeps per tick) gives exactly
//! `x[m+1] - 2 x[m] + x[m-1] = dt^2 a[m]` for substep positions, so the second difference of the
//! observed tick positions at tick `s` is `dt^2` times the triangle-weighted (`n - |i|`) sum of
//! the substep accelerations around it. Each row compares that observed second difference with
//! the same kernel applied to the model field at positions on the observed path. Between ticks
//! the path is a cubic Hermite interpolant with 4th-order central-difference tangents (the exact
//! launch velocity at tick 0).
//!
//! Noise: the measurement floor is the f32 rounding of the observed tick positions (uniform, sd
//! `ulp / sqrt(12)`; neighbouring rows share ticks, so it is correlated) plus an
//! interpolation-error variance per row estimated from the observed ticks alone
//! (`interpolation_error`). On top of it a model-error process for unseen planets can be set
//! (`set_noise`); `noise.rs` whitens both exactly. The interpolation error dominates near planets:
//! without it the true map has a chi-square 10^3 to 10^5 times its degrees of freedom on a near
//! pass. Rows are one tick wide, which keeps the most information; the variance term, not a
//! longer window, handles near passes (`docs/estimator-evaluation.md`).
//!
//! There is deliberately no launch row. The engine starts a debris shot with a stale
//! acceleration, which corrupts the first tick's relation to the launch velocity but no row built
//! from observed ticks only.
use super::noise::{Floor, Gains, Noise};
use crate::protocol::Point;
use crate::simulation::WorldParameters;

/// Shorter paths are not used: the interpolation error cannot be estimated from them (it needs
/// 4th differences of the ticks).
const MIN_TICKS: usize = 5;
/// Position error of the Hermite interpolant per unit of the ticks' 4th difference (the error of
/// a cubic Hermite interpolant with exact tangents peaks at 1/384 of the 4th derivative; the
/// tangent estimates and the amplification by the field gradient are folded into this one
/// number). Set so that the true map has a chi-square per coordinate near 1 on synthetic and
/// live paths (`measure_residual_scale_*` in `measurements.rs`).
const INTERPOLATION_SCALE: f64 = 1.0 / 15.0;

/// Three-point symmetric rule matched to the kernel's second and fourth moments: used for planets
/// farther than `max(FAR_DISTANCE, FAR_SPEEDS * v)` from a row's centre (matches the 60.0 cutoff
/// for all normal speeds up to 10.7 px/tick while keeping error below 0.05 sigma up to 50 px/tick).
const FAR_DISTANCE: f64 = 60.0;
const FAR_SPEEDS: f64 = 5.6;

/// Seven-point split Gauss-Radau rule (centre tick plus 3 symmetric interior nodes on each
/// half-interval, exact to degree 6 on `[-1, 0]` and `[0, 1]` separately): handles near passes
/// down to `max(RADAU7_MIN_DISTANCE, RADAU7_MIN_SPEEDS * v)` below 0.05 sigma (marginal and
/// whitened); closer extreme grazing rows fall back to all `2n - 1` discrete nodes.
const RADAU7_MIN_DISTANCE: f64 = 20.0;
const RADAU7_MIN_SPEEDS: f64 = 2.2;

type V2 = [f64; 2];

/// Per-row data for the 3-pt rule and 7-pt Gauss-Radau threshold (64 bytes/row, one cache line).
#[derive(Clone, Copy, Debug)]
struct FarRow {
    /// Three-point rule positions `[before, centre, after]`.
    points: [V2; 3],
    /// Minimum `d^2` for the 3-pt rule (`max(FAR_DISTANCE, FAR_SPEEDS * speed)^2`).
    far2: f64,
    /// Minimum `d^2` for the 7-pt split Gauss-Radau rule (`INFINITY` when `substeps < 4`).
    radau_min2: f64,
}

/// Minimum squared distance from `(x, y)` to an axis-aligned bounding box `[(xlo, xhi), (ylo, yhi)]`.
#[inline]
fn bbox_min_dist2(bounds: [(f64, f64); 2], x: f64, y: f64) -> f64 {
    let dx = (bounds[0].0 - x).max(0.0).max(x - bounds[0].1);
    let dy = (bounds[1].0 - y).max(0.0).max(y - bounds[1].1);
    dx * dx + dy * dy
}

/// Standard deviation of the float32 rounding of a position value (uniform within +-ulp/2).
fn f32_sd(x: f64) -> f64 {
    let a = (x as f32).abs();
    if a == 0.0 || !a.is_finite() {
        return 1e-6;
    }
    (2f64.powi(a.log2().floor() as i32 - 23) / 12f64.sqrt()).max(1e-7)
}

/// One path's observations prepared for the windowed comparison.
#[derive(Clone, Debug)]
pub(super) struct PathData {
    /// Substep positions through the last regular tick (interpolated between ticks).
    pub nodes: Vec<V2>,
    /// Regular tick positions.
    pub ticks: Vec<V2>,
    tick_bounds: [(f64, f64); 2],
    /// Row `r` is the second difference at tick `r + 1`; its nodes start at `r * n + 1`.
    kernel: Vec<f64>,
    substeps: usize,
    /// Observed second difference per axis and row.
    y: [Vec<f64>; 2],
    /// Measurement floor of the rows.
    floor: Floor,
    /// Model-error process (sd, length) per row (`noise.rs`); sd 0 without one.
    shape: Vec<(f64, f64)>,
    /// White excess variance per row (`noise.rs`); 0 without one.
    excess: f64,
    /// Whitening of each axis under the floor, `shape` and `excess`.
    whitener: [Gains; 2],
    /// First node of each row of a thinned path (`thinned`): kept rows that are neighbours on
    /// the path share nodes. `None` for a full path (row `r` starts at node `r * n + 1`).
    row_node: Option<Vec<usize>>,
    /// Row centres of a thinned path (a full path's are its ticks).
    centers: Option<Vec<V2>>,
    /// Axis-aligned bounding box of the row centres and path-wide max `far2` for the whole-path
    /// branchless 3-pt fast loop.
    fast_bounds: [(f64, f64); 2],
    fast_max_far2: f64,
    /// Per row: 3-pt rule positions and 3-pt / 7-pt Radau thresholds.
    far: Vec<FarRow>,
    /// Weights of the three-point rule's outer and centre positions.
    quad_weights: [f64; 2],
    /// Per tick interval of a full path: the 3 symmetric Gauss-Radau interior nodes
    /// `[0.5 - delta, 0.5, 0.5 + delta]`. Because `u[0] + u[2] = 1` and `u[1] = 0.5`, interval `s`
    /// serves both row `s - 1` (right half) and row `s` (left half in reverse order). Empty on
    /// thinned paths (which store per-row `[V2; 6]` in `radau_rows`) and when `substeps < 4`.
    radau_intervals: Vec<[V2; 3]>,
    /// Per row of a thinned path: `[left0, left1, left2, right0, right1, right2]` Gauss-Radau
    /// interior nodes matching `radau_weights[1..4]`. `None` for full paths.
    radau_rows: Option<Vec<[V2; 6]>>,
    /// Weights `[w_centre, w0, w1, w2]` of the 7-pt split Gauss-Radau rule.
    radau_weights: [f64; 4],
}

/// Test-only ceilings for the measurement model (`diagnose_measurement_ceiling`): while a thread
/// has twins installed, `PathData::new` replaces parts of a path by its exact fp64 flight.
#[cfg(test)]
pub(super) mod exact_twin {
    use super::{Point, V2};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::Arc;

    #[derive(Clone, Copy, Debug)]
    pub struct Arm {
        /// Exact tick positions instead of their f32 rounding.
        pub ticks: bool,
        /// True substep positions instead of the interpolated ones.
        pub nodes: bool,
        /// Sum all `2n - 1` substeps (required by `nodes`) instead of the quadrature rules.
        pub all_nodes: bool,
    }
    type Key = [u32; 4];
    type Twins = HashMap<Key, Arc<Vec<V2>>>;
    thread_local! {
        static INSTALLED: RefCell<Option<(Arm, Arc<Twins>)>> = const { RefCell::new(None) };
    }
    pub fn key(p: &[Point]) -> Key {
        [p[0].x, p[0].y, p[1].x, p[1].y].map(f32::to_bits)
    }
    pub fn install(value: Option<(Arm, Arc<Twins>)>) {
        INSTALLED.with(|cell| *cell.borrow_mut() = value);
    }
    pub(super) fn lookup(points: &[Point]) -> Option<(Arm, Arc<Vec<V2>>)> {
        INSTALLED.with(|cell| {
            let cell = cell.borrow();
            let (arm, twins) = cell.as_ref()?;
            Some((*arm, twins.get(&key(points)).expect("twin").clone()))
        })
    }
}

pub(super) fn without_duplicate_launch(points: &[Point]) -> &[Point] {
    // The engine records a debris shot's first dot without stepping it when the shot was
    // created after its slot was simulated that tick: the launch dot is then duplicated.
    match points {
        [first, second, ..] if first == second => &points[1..],
        _ => points,
    }
}

impl PathData {
    /// `None` when the path has fewer than `MIN_TICKS` regular ticks. The noise is the
    /// measurement floor alone until `set_noise`.
    pub fn new(
        points: &[Point],
        angle_degrees: f64,
        velocity: f64,
        world: WorldParameters,
    ) -> Option<Self> {
        let points = without_duplicate_launch(points);
        let t = points.len().checked_sub(1).filter(|t| *t >= MIN_TICKS)?;
        let n = world.substeps_per_tick;
        let ticks: Vec<V2> = points[..t]
            .iter()
            .map(|p| [f64::from(p.x), f64::from(p.y)])
            .collect();
        #[cfg(test)]
        let exact = exact_twin::lookup(points);
        #[cfg(test)]
        let ticks = match &exact {
            Some((arm, twin)) if arm.ticks => (0..t).map(|s| twin[s * n]).collect(),
            _ => ticks,
        };
        let angle = angle_degrees.to_radians();
        let v0 = [velocity * angle.cos(), -velocity * angle.sin()];
        let tangents: Vec<V2> = (0..t).map(|s| tangent(&ticks, v0, s)).collect();
        let nodes = interpolate_with_tangents(&ticks, &tangents, n);
        let dt = 1.0 / n as f64;
        let kernel: Vec<f64> = (0..2 * n - 1)
            .map(|i| (n - (i + 1).abs_diff(n)) as f64 * dt * dt)
            .collect();
        let rows = t - 2;
        // The symmetric 3-pt rule w1 f(-h) + w0 f(0) + w1 f(h) (h in ticks) matching the kernel's
        // weight, second and fourth moments.
        let moment = |k: i32| -> f64 {
            kernel
                .iter()
                .enumerate()
                .map(|(i, w)| w * ((i as f64 + 1.0 - n as f64) / n as f64).powi(k))
                .sum()
        };
        let (m2, m4) = (moment(2), moment(4));
        let (h, quad_weights) = if m2 > 0.0 && m4 > 0.0 {
            let h = (m4 / m2).sqrt();
            let outer = m2 * m2 / (2.0 * m4);
            (h, [outer, moment(0) - 2.0 * outer])
        } else {
            (0.0, [0.0, moment(0)])
        };
        // Exact 7-pt split Gauss-Radau rule on the discrete half-triangle (for n >= 4):
        // modified measure w_tilde[k] = (k/n) * (n-k)/n^2 is symmetric around u = 0.5, so its
        // 3-point Gaussian rule has closed-form nodes 0.5 - delta, 0.5, 0.5 + delta.
        let (radau_weights, radau_intervals) = if n >= 4 {
            let (mut rm0, mut rm2, mut rm4) = (0.0, 0.0, 0.0);
            let inv_n = 1.0 / n as f64;
            let inv_n3 = inv_n * inv_n * inv_n;
            for k in 1..n {
                let z = k as f64 * inv_n - 0.5;
                let wt = (k * (n - k)) as f64 * inv_n3;
                let z2 = z * z;
                rm0 += wt;
                rm2 += wt * z2;
                rm4 += wt * z2 * z2;
            }
            let delta = (rm4 / rm2).sqrt();
            let wt_out = rm2 * rm2 / (2.0 * rm4);
            let wt_mid = rm0 - 2.0 * wt_out;
            let u = [0.5 - delta, 0.5, 0.5 + delta];
            let w0 = wt_out / u[0];
            let w1 = wt_mid / u[1];
            let w2 = wt_out / u[2];
            let w_cen = 1.0 - 2.0 * (w0 + w1 + w2);
            let intervals: Vec<[V2; 3]> = (0..t - 1)
                .map(|s| {
                    [
                        hermite_with_tangents(&ticks, &tangents, s, u[0]),
                        hermite_with_tangents(&ticks, &tangents, s, u[1]),
                        hermite_with_tangents(&ticks, &tangents, s, u[2]),
                    ]
                })
                .collect();
            ([w_cen, w0, w1, w2], intervals)
        } else {
            ([1.0, 0.0, 0.0, 0.0], Vec::new())
        };
        let y = [0, 1].map(|axis| {
            (0..rows)
                .map(|r| ticks[r + 2][axis] - 2.0 * ticks[r + 1][axis] + ticks[r][axis])
                .collect::<Vec<f64>>()
        });

        // Interpolation-error variance of each row: the row's kernel weight on each tick interval
        // times that interval's estimated field error. Node `m` lies in interval `(m - 1) / n`.
        let interval_error = interpolation_error(&ticks);
        let interpolation_variance: Vec<f64> = (0..rows)
            .map(|r| {
                let mut error = 0.0;
                for (i, w) in kernel.iter().enumerate() {
                    error += w * interval_error[(r * n + i) / n];
                }
                error * error
            })
            .collect();
        let mut arc = Vec::with_capacity(rows);
        let mut length = 0.0;
        for r in 0..rows {
            let (a, b) = (ticks[r], ticks[r + 1]);
            length += (b[0] - a[0]).hypot(b[1] - a[1]);
            arc.push(length);
        }
        let floor = Floor {
            ticks: Some([0, 1].map(|axis| ticks.iter().map(|t| f32_sd(t[axis]).powi(2)).collect())),
            white: [interpolation_variance.clone(), interpolation_variance],
            arc,
        };
        let mut far = Vec::with_capacity(rows);
        let mut fbounds = [
            (f64::INFINITY, f64::NEG_INFINITY),
            (f64::INFINITY, f64::NEG_INFINITY),
        ];
        let mut fast_max_far2 = 0.0_f64;
        for r in 0..rows {
            let s = r + 1;
            let center = ticks[s];
            let speed =
                (ticks[s + 1][0] - ticks[s - 1][0]).hypot(ticks[s + 1][1] - ticks[s - 1][1]) / 2.0;
            let points = [
                hermite_with_tangents(&ticks, &tangents, s - 1, 1.0 - h),
                center,
                hermite_with_tangents(&ticks, &tangents, s, h),
            ];
            let far2 = FAR_DISTANCE.max(FAR_SPEEDS * speed).powi(2);
            let radau_min2 = if n >= 4 {
                RADAU7_MIN_DISTANCE.max(RADAU7_MIN_SPEEDS * speed).powi(2)
            } else {
                f64::INFINITY
            };
            fbounds[0] = (fbounds[0].0.min(center[0]), fbounds[0].1.max(center[0]));
            fbounds[1] = (fbounds[1].0.min(center[1]), fbounds[1].1.max(center[1]));
            fast_max_far2 = fast_max_far2.max(far2);
            far.push(FarRow {
                points,
                far2,
                radau_min2,
            });
        }
        #[cfg(test)]
        let (mut nodes, mut floor, mut fast_max_far2) = (nodes, floor, fast_max_far2);
        #[cfg(test)]
        if let Some((arm, twin)) = &exact {
            if arm.nodes {
                nodes = twin[..=(t - 1) * n].to_vec();
                floor.white = [vec![0.0; rows], vec![0.0; rows]];
            }
            if arm.ticks {
                floor.ticks = Some([0, 1].map(|_| vec![1e-24; t]));
            }
            if arm.all_nodes {
                fast_max_far2 = f64::INFINITY;
                for row in &mut far {
                    (row.far2, row.radau_min2) = (f64::INFINITY, f64::INFINITY);
                }
            }
        }
        let shape = vec![(0.0, f64::INFINITY); rows];
        let whitener = Gains::pair(&floor, &shape, 0.0);
        Some(Self {
            nodes,
            tick_bounds: [0, 1].map(|axis| {
                ticks
                    .iter()
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                        (lo.min(p[axis]), hi.max(p[axis]))
                    })
            }),
            ticks,
            kernel,
            substeps: n,
            y,
            floor,
            shape,
            excess: 0.0,
            whitener,
            row_node: None,
            centers: None,
            fast_bounds: fbounds,
            fast_max_far2,
            far,
            quad_weights,
            radau_intervals,
            radau_rows: None,
            radau_weights,
        })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    /// Observed acceleration magnitude (second difference) of row `r`.
    pub fn strength(&self, r: usize) -> f64 {
        self.y[0][r].hypot(self.y[1][r])
    }

    /// A path of only the rows `keep` (ascending), each with its own `2n - 1` nodes. The row
    /// floor is the original's marginal variance (its correlation between neighbouring rows is
    /// dropped, an approximation); the model-error process steps by arc length. It has no noise
    /// until `set_noise` (whitening it before panics), because every user sets its own.
    pub fn thinned(&self, keep: &[usize]) -> Option<Self> {
        if keep.is_empty() || self.row_node.is_some() {
            return None;
        }
        let n = self.substeps;
        let mut nodes: Vec<V2> = Vec::new();
        let mut row_node = Vec::with_capacity(keep.len());
        let mut previous: Option<usize> = None;
        for &r in keep {
            match previous {
                // Neighbouring row: its nodes continue the previous row's.
                Some(p) if r == p + 1 => {
                    let start = row_node[row_node.len() - 1] + n;
                    nodes.extend_from_slice(&self.nodes[r * n + n..r * n + 2 * n]);
                    row_node.push(start);
                }
                _ => {
                    row_node.push(nodes.len());
                    nodes.extend_from_slice(&self.nodes[r * n + 1..r * n + 2 * n]);
                }
            }
            previous = Some(r);
        }
        let floor = Floor {
            ticks: None,
            white: [0, 1].map(|axis| keep.iter().map(|&r| self.floor.marginal(axis, r)).collect()),
            arc: keep.iter().map(|&r| self.floor.arc[r]).collect(),
        };
        let radau_rows = (!self.radau_intervals.is_empty()).then(|| {
            keep.iter()
                .map(|&r| {
                    let left = self.radau_intervals[r];
                    let right = self.radau_intervals[r + 1];
                    [left[2], left[1], left[0], right[0], right[1], right[2]]
                })
                .collect()
        });
        let mut far = Vec::with_capacity(keep.len());
        let mut fbounds = [
            (f64::INFINITY, f64::NEG_INFINITY),
            (f64::INFINITY, f64::NEG_INFINITY),
        ];
        let mut fast_max_far2 = 0.0_f64;
        for &r in keep {
            let row = self.far[r];
            let center = row.points[1];
            fbounds[0] = (fbounds[0].0.min(center[0]), fbounds[0].1.max(center[0]));
            fbounds[1] = (fbounds[1].0.min(center[1]), fbounds[1].1.max(center[1]));
            fast_max_far2 = fast_max_far2.max(row.far2);
            far.push(row);
        }
        Some(Self {
            nodes,
            ticks: self.ticks.clone(),
            tick_bounds: self.tick_bounds,
            kernel: self.kernel.clone(),
            substeps: n,
            y: [0, 1].map(|axis| keep.iter().map(|&r| self.y[axis][r]).collect()),
            floor,
            shape: Vec::new(),
            excess: 0.0,
            whitener: Default::default(),
            row_node: Some(row_node),
            centers: Some(keep.iter().map(|&r| self.ticks[r + 1]).collect()),
            fast_bounds: fbounds,
            fast_max_far2,
            far,
            quad_weights: self.quad_weights,
            radau_intervals: Vec::new(),
            radau_rows,
            radau_weights: self.radau_weights,
        })
    }

    /// All chords lie inside the full tick bounds, even when fitting thinned rows.
    pub fn may_cross_planet(&self, [x, y, radius]: [f64; 3]) -> bool {
        let [(left, right), (bottom, top)] = self.tick_bounds;
        x + radius >= left && x - radius <= right && y + radius >= bottom && y - radius <= top
    }

    fn first_node(&self, r: usize) -> usize {
        self.row_node
            .as_ref()
            .map_or(r * self.substeps + 1, |v| v[r])
    }

    pub fn row_count(&self) -> usize {
        self.y[0].len()
    }

    /// Marginal measurement-floor variance (f32 rounding and interpolation) of row `r` on `axis`.
    #[cfg(test)]
    pub fn floor_variance(&self, axis: usize, r: usize) -> f64 {
        self.floor.marginal(axis, r)
    }

    pub fn floor(&self) -> &Floor {
        &self.floor
    }

    /// Use `noise`'s model-error process on top of the floor.
    pub fn set_noise(&mut self, noise: &Noise) {
        let rows = self.y[0].len();
        let centers = self.centers.as_deref();
        let ticks = &self.ticks;
        self.shape.clear();
        self.shape
            .extend((0..rows).map(|r| noise.shape(centers.map_or(ticks[r + 1], |c| c[r]))));
        self.excess = noise.model.white * noise.model.white;
        self.whitener = Gains::pair(&self.floor, &self.shape, self.excess);
    }

    /// Position on the path at the centre of row `r`.
    pub fn center(&self, r: usize) -> V2 {
        self.centers.as_ref().map_or(self.ticks[r + 1], |c| c[r])
    }

    /// `out[r] = sum_i kernel_i * field[node r * n + 1 + i]` for the rows `rows` (others are left
    /// alone) of one axis of the field at the nodes.
    #[cfg(test)]
    pub fn apply(&self, field: &[f64], out: &mut [f64], rows: std::ops::Range<usize>) {
        for r in rows {
            let first = self.first_node(r);
            out[r] = self
                .kernel
                .iter()
                .zip(&field[first..])
                .map(|(w, f)| w * f)
                .sum();
        }
    }

    #[inline]
    fn radau_points(&self, r: usize) -> [V2; 6] {
        if let Some(rows) = &self.radau_rows {
            rows[r]
        } else {
            let left = self.radau_intervals[r];
            let right = self.radau_intervals[r + 1];
            [left[2], left[1], left[0], right[0], right[1], right[2]]
        }
    }

    /// Cold fallback for near rows (`radau7` or exact `2n - 1` nodes) in `add_planet`.
    #[cold]
    #[inline(never)]
    fn eval_near_field(
        &self,
        r: usize,
        x: f64,
        y: f64,
        mass: f64,
        cdx: f64,
        cdy: f64,
        cd2: f64,
        radau_min2: f64,
    ) -> [f64; 2] {
        let term = |p: V2| -> [f64; 2] {
            let (dx, dy) = (x - p[0], y - p[1]);
            let d2 = (dx * dx + dy * dy).max(1e-18);
            let inv_r = 1.0 / d2.sqrt();
            let scale = mass * inv_r * inv_r * inv_r;
            [dx * scale, dy * scale]
        };
        if cd2 > radau_min2 {
            let [rw_c, rw0, rw1, rw2] = self.radau_weights;
            let rp = self.radau_points(r);
            let inv_r = 1.0 / cd2.sqrt();
            let scale = mass * inv_r * inv_r * inv_r;
            let (l0, r0) = (term(rp[0]), term(rp[3]));
            let (l1, r1) = (term(rp[1]), term(rp[4]));
            let (l2, r2) = (term(rp[2]), term(rp[5]));
            [
                rw_c * (cdx * scale)
                    + rw0 * (l0[0] + r0[0])
                    + rw1 * (l1[0] + r1[0])
                    + rw2 * (l2[0] + r2[0]),
                rw_c * (cdy * scale)
                    + rw0 * (l0[1] + r0[1])
                    + rw1 * (l1[1] + r1[1])
                    + rw2 * (l2[1] + r2[1]),
            ]
        } else {
            let first = self.first_node(r);
            let (mut s0, mut s1) = (0.0, 0.0);
            for (w, p) in self.kernel.iter().zip(&self.nodes[first..]) {
                let v = term(*p);
                s0 += w * v[0];
                s1 += w * v[1];
            }
            [s0, s1]
        }
    }

    /// Cold fallback for near rows (`radau7` or exact `2n - 1` nodes) in
    /// `add_planet_and_whitened_jacobian`.
    #[cold]
    #[inline(never)]
    fn eval_near_jacobian(
        &self,
        r: usize,
        x: f64,
        y: f64,
        mass: f64,
        cdx: f64,
        cdy: f64,
        cd2: f64,
        radau_min2: f64,
    ) -> [f64; 5] {
        let eval_delta = |dx: f64, dy: f64, d2: f64| -> [f64; 5] {
            let inv_r = 1.0 / d2.sqrt();
            let inv_d2 = inv_r * inv_r;
            let m_r3 = mass * inv_d2 * inv_r;
            let three_m_r5 = 3.0 * m_r3 * inv_d2;
            [
                dx * m_r3,
                dy * m_r3,
                m_r3 - dx * dx * three_m_r5,
                -dx * dy * three_m_r5,
                m_r3 - dy * dy * three_m_r5,
            ]
        };
        let term = |p: V2| -> [f64; 5] {
            let (dx, dy) = (x - p[0], y - p[1]);
            let d2 = (dx * dx + dy * dy).max(1e-18);
            eval_delta(dx, dy, d2)
        };
        if cd2 > radau_min2 {
            let [rw_c, rw0, rw1, rw2] = self.radau_weights;
            let rp = self.radau_points(r);
            let b = eval_delta(cdx, cdy, cd2);
            let (l0, r0) = (term(rp[0]), term(rp[3]));
            let (l1, r1) = (term(rp[1]), term(rp[4]));
            let (l2, r2) = (term(rp[2]), term(rp[5]));
            [
                rw_c * b[0] + rw0 * (l0[0] + r0[0]) + rw1 * (l1[0] + r1[0]) + rw2 * (l2[0] + r2[0]),
                rw_c * b[1] + rw0 * (l0[1] + r0[1]) + rw1 * (l1[1] + r1[1]) + rw2 * (l2[1] + r2[1]),
                rw_c * b[2] + rw0 * (l0[2] + r0[2]) + rw1 * (l1[2] + r1[2]) + rw2 * (l2[2] + r2[2]),
                rw_c * b[3] + rw0 * (l0[3] + r0[3]) + rw1 * (l1[3] + r1[3]) + rw2 * (l2[3] + r2[3]),
                rw_c * b[4] + rw0 * (l0[4] + r0[4]) + rw1 * (l1[4] + r1[4]) + rw2 * (l2[4] + r2[4]),
            ]
        } else {
            let first = self.first_node(r);
            let (mut s0, mut s1, mut s2, mut s3, mut s4) = (0.0, 0.0, 0.0, 0.0, 0.0);
            for (w, p) in self.kernel.iter().zip(&self.nodes[first..]) {
                let v = term(*p);
                s0 += w * v[0];
                s1 += w * v[1];
                s2 += w * v[2];
                s3 += w * v[3];
                s4 += w * v[4];
            }
            [s0, s1, s2, s3, s4]
        }
    }

    /// Add one planet's kernel-weighted field to every row's prediction `rows` (per axis) using
    /// 3-pt symmetric quadrature, 7-pt split Gauss-Radau for near passes, and exact `2n - 1`
    /// fallback for extreme grazing passes.
    pub fn add_planet(&self, x: f64, y: f64, mass: f64, rows: &mut [Vec<f64>; 2]) {
        self.add_planet_to(0..self.far.len(), x, y, mass, rows);
    }

    /// `add_planet` for the path's rows `range` only; `rows` holds just those.
    pub fn add_planet_to(
        &self,
        range: std::ops::Range<usize>,
        x: f64,
        y: f64,
        mass: f64,
        rows: &mut [Vec<f64>; 2],
    ) {
        let first = range.start;
        let n = range.len();
        let [fx, fy] = rows;
        let (fx, fy) = (&mut fx[..n], &mut fy[..n]);
        let [outer, centre] = self.quad_weights;
        let far_rows = &self.far[range];
        if bbox_min_dist2(self.fast_bounds, x, y) > self.fast_max_far2 {
            // Branchless whole-path 3-pt fast loop.
            for r in 0..n {
                let pts = far_rows[r].points;
                let (adx, ady) = (x - pts[0][0], y - pts[0][1]);
                let a_inv_r = 1.0 / (adx * adx + ady * ady).sqrt();
                let a_scale = mass * a_inv_r * a_inv_r * a_inv_r;
                let (cdx, cdy) = (x - pts[1][0], y - pts[1][1]);
                let c_inv_r = 1.0 / (cdx * cdx + cdy * cdy).sqrt();
                let c_scale = mass * c_inv_r * c_inv_r * c_inv_r;
                let (bdx, bdy) = (x - pts[2][0], y - pts[2][1]);
                let b_inv_r = 1.0 / (bdx * bdx + bdy * bdy).sqrt();
                let b_scale = mass * b_inv_r * b_inv_r * b_inv_r;
                fx[r] += outer * (adx * a_scale + bdx * b_scale) + centre * (cdx * c_scale);
                fy[r] += outer * (ady * a_scale + bdy * b_scale) + centre * (cdy * c_scale);
            }
            return;
        }
        for r in 0..n {
            let far = &far_rows[r];
            let (cdx, cdy) = (x - far.points[1][0], y - far.points[1][1]);
            let cd2 = cdx * cdx + cdy * cdy;
            let sum = if cd2 > far.far2 {
                let (adx, ady) = (x - far.points[0][0], y - far.points[0][1]);
                let ad2 = (adx * adx + ady * ady).max(1e-18);
                let a_inv_r = 1.0 / ad2.sqrt();
                let a_scale = mass * a_inv_r * a_inv_r * a_inv_r;
                let (bdx, bdy) = (x - far.points[2][0], y - far.points[2][1]);
                let bd2 = (bdx * bdx + bdy * bdy).max(1e-18);
                let b_inv_r = 1.0 / bd2.sqrt();
                let b_scale = mass * b_inv_r * b_inv_r * b_inv_r;
                let c_inv_r = 1.0 / cd2.sqrt();
                let c_scale = mass * c_inv_r * c_inv_r * c_inv_r;
                [
                    outer * (adx * a_scale + bdx * b_scale) + centre * (cdx * c_scale),
                    outer * (ady * a_scale + bdy * b_scale) + centre * (cdy * c_scale),
                ]
            } else {
                self.eval_near_field(first + r, x, y, mass, cdx, cdy, cd2, far.radau_min2)
            };
            fx[r] += sum[0];
            fy[r] += sum[1];
        }
    }

    /// Add one planet's kernel-weighted field to `field` (per axis), write the negated
    /// kernel-weighted derivatives with respect to `[x, y, radius]` (`theta`, indexed
    /// `parameter * 2 + axis`) into `columns`, and whiten `columns` in place.
    pub fn add_planet_and_whitened_jacobian(
        &self,
        theta: [f64; 3],
        mass: f64,
        dmass_over_mass: f64,
        field: &mut [Vec<f64>; 2],
        mut columns: [&mut [f64]; 6],
    ) {
        let (x, y) = (theta[0], theta[1]);
        let n = self.far.len();
        let [outer, centre] = self.quad_weights;
        let far_rows = &self.far[..n];
        let eval_delta = |dx: f64, dy: f64, d2: f64| -> [f64; 5] {
            let inv_r = 1.0 / d2.sqrt();
            let inv_d2 = inv_r * inv_r;
            let m_r3 = mass * inv_d2 * inv_r;
            let three_m_r5 = 3.0 * m_r3 * inv_d2;
            [
                dx * m_r3,
                dy * m_r3,
                m_r3 - dx * dx * three_m_r5,
                -dx * dy * three_m_r5,
                m_r3 - dy * dy * three_m_r5,
            ]
        };
        {
            let [fx, fy] = field;
            let (fx, fy) = (&mut fx[..n], &mut fy[..n]);
            let [xx, xy, yx, yy, rx, ry] = &mut columns;
            let xx = &mut xx[..n];
            let xy = &mut xy[..n];
            let yx = &mut yx[..n];
            let yy = &mut yy[..n];
            let rx = &mut rx[..n];
            let ry = &mut ry[..n];
            if bbox_min_dist2(self.fast_bounds, x, y) > self.fast_max_far2 {
                // Branchless whole-path 3-pt fast loop.
                for r in 0..n {
                    let pts = far_rows[r].points;
                    let (adx, ady) = (x - pts[0][0], y - pts[0][1]);
                    let a = eval_delta(adx, ady, adx * adx + ady * ady);
                    let (cdx, cdy) = (x - pts[1][0], y - pts[1][1]);
                    let b = eval_delta(cdx, cdy, cdx * cdx + cdy * cdy);
                    let (pdx, pdy) = (x - pts[2][0], y - pts[2][1]);
                    let c = eval_delta(pdx, pdy, pdx * pdx + pdy * pdy);
                    let f0 = outer * (a[0] + c[0]) + centre * b[0];
                    let f1 = outer * (a[1] + c[1]) + centre * b[1];
                    let hxy = -(outer * (a[3] + c[3]) + centre * b[3]);
                    fx[r] += f0;
                    fy[r] += f1;
                    xx[r] = -(outer * (a[2] + c[2]) + centre * b[2]);
                    xy[r] = hxy;
                    yx[r] = hxy;
                    yy[r] = -(outer * (a[4] + c[4]) + centre * b[4]);
                    rx[r] = -dmass_over_mass * f0;
                    ry[r] = -dmass_over_mass * f1;
                }
            } else {
                for r in 0..n {
                    let far = &far_rows[r];
                    let (cdx, cdy) = (x - far.points[1][0], y - far.points[1][1]);
                    let cd2 = cdx * cdx + cdy * cdy;
                    let sum = if cd2 > far.far2 {
                        let (adx, ady) = (x - far.points[0][0], y - far.points[0][1]);
                        let a = eval_delta(adx, ady, (adx * adx + ady * ady).max(1e-18));
                        let b = eval_delta(cdx, cdy, cd2);
                        let (pdx, pdy) = (x - far.points[2][0], y - far.points[2][1]);
                        let c = eval_delta(pdx, pdy, (pdx * pdx + pdy * pdy).max(1e-18));
                        [
                            outer * (a[0] + c[0]) + centre * b[0],
                            outer * (a[1] + c[1]) + centre * b[1],
                            outer * (a[2] + c[2]) + centre * b[2],
                            outer * (a[3] + c[3]) + centre * b[3],
                            outer * (a[4] + c[4]) + centre * b[4],
                        ]
                    } else {
                        self.eval_near_jacobian(r, x, y, mass, cdx, cdy, cd2, far.radau_min2)
                    };
                    fx[r] += sum[0];
                    fy[r] += sum[1];
                    xx[r] = -sum[2];
                    xy[r] = -sum[3];
                    yx[r] = -sum[3];
                    yy[r] = -sum[4];
                    rx[r] = -dmass_over_mass * sum[0];
                    ry[r] = -dmass_over_mass * sum[1];
                }
            }
        }
        let [xx, xy, yx, yy, rx, ry] = &mut columns;
        self.whitener[0].whiten_columns([xx, yx, rx]);
        self.whitener[1].whiten_columns([xy, yy, ry]);
    }

    /// Add the kernel-weighted derivatives of one planet's field with respect to its
    /// `[x, y, radius]` (`theta`), indexed `parameter * 2 + axis`, to `rows`.
    #[cfg(test)]
    pub fn add_planet_derivatives(
        &self,
        theta: [f64; 3],
        mass: f64,
        dmass: f64,
        rows: &mut [Vec<f64>; 6],
    ) {
        self.add_planet_terms(
            theta[0],
            theta[1],
            |p| {
                let (dx, dy) = (theta[0] - p[0], theta[1] - p[1]);
                let d2 = (dx * dx + dy * dy).max(1e-18);
                let inv_r = 1.0 / d2.sqrt();
                let inv_d2 = inv_r * inv_r;
                let m_r3 = mass * inv_d2 * inv_r;
                let three_m_r5 = 3.0 * m_r3 * inv_d2;
                let cross = -dx * dy * three_m_r5;
                [
                    m_r3 - dx * dx * three_m_r5,
                    cross,
                    cross,
                    m_r3 - dy * dy * three_m_r5,
                    dmass * dx * inv_d2 * inv_r,
                    dmass * dy * inv_d2 * inv_r,
                ]
            },
            rows,
        );
    }

    #[cfg(test)]
    fn add_planet_terms<const N: usize>(
        &self,
        x: f64,
        y: f64,
        term: impl Fn(V2) -> [f64; N],
        rows: &mut [Vec<f64>; N],
    ) {
        let [outer, centre] = self.quad_weights;
        let [rw_c, rw0, rw1, rw2] = self.radau_weights;
        let n = self.far.len();
        for r in 0..n {
            let mut sum = [0.0; N];
            let far = &self.far[r];
            let cd2 = (x - far.points[1][0]).powi(2) + (y - far.points[1][1]).powi(2);
            if cd2 > far.far2 {
                let (a, b, c) = (
                    term(far.points[0]),
                    term(far.points[1]),
                    term(far.points[2]),
                );
                for k in 0..N {
                    sum[k] = outer * (a[k] + c[k]) + centre * b[k];
                }
            } else if cd2 > far.radau_min2 {
                let rp = self.radau_points(r);
                let b = term(far.points[1]);
                let (l0, r0) = (term(rp[0]), term(rp[3]));
                let (l1, r1) = (term(rp[1]), term(rp[4]));
                let (l2, r2) = (term(rp[2]), term(rp[5]));
                for k in 0..N {
                    sum[k] = rw_c * b[k]
                        + rw0 * (l0[k] + r0[k])
                        + rw1 * (l1[k] + r1[k])
                        + rw2 * (l2[k] + r2[k]);
                }
            } else {
                let first = self.first_node(r);
                for (w, p) in self.kernel.iter().zip(&self.nodes[first..]) {
                    let v = term(*p);
                    for k in 0..N {
                        sum[k] += w * v[k];
                    }
                }
            }
            for k in 0..N {
                rows[k][r] += sum[k];
            }
        }
    }

    /// Whitened residual (normalized innovations of `y - prediction`) of one axis, from per-row
    /// predictions.
    pub fn residual(&self, axis: usize, prediction: &[f64], out: &mut [f64]) {
        self.raw_residual(axis, 0, prediction, out);
        self.whiten(axis, out);
    }

    /// Whitened residual (normalized innovations of `y - prediction`) of one axis, in place in
    /// `prediction`.
    pub fn residual_in_place(&self, axis: usize, prediction: &mut [f64]) {
        for (p, y) in prediction.iter_mut().zip(&self.y[axis]) {
            *p = y - *p;
        }
        self.whiten(axis, prediction);
    }

    /// Unwhitened `y - prediction` of one axis.
    pub fn raw_residual(&self, axis: usize, first: usize, prediction: &[f64], out: &mut [f64]) {
        for ((o, y), p) in out.iter_mut().zip(&self.y[axis][first..]).zip(prediction) {
            *o = y - p;
        }
    }

    #[cfg(test)]
    pub fn whiten_derivatives(&self, columns: &mut [Vec<f64>; 6]) {
        let [xx, xy, yx, yy, rx, ry] = columns;
        self.whitener[0].whiten_columns([xx, yx, rx]);
        self.whitener[1].whiten_columns([xy, yy, ry]);
    }

    /// Replace one axis's per-row values `v` by their normalized innovations (linear in `v`).
    pub fn whiten(&self, axis: usize, v: &mut [f64]) {
        self.whitener[axis].whiten(v);
    }
}

/// Per tick interval, an estimate (acceleration units, from the observed ticks alone) of how far
/// the cubic Hermite nodes can push the model field off: the interval's position error
/// (`INTERPOLATION_SCALE` times the 4th difference of the ticks) times the observed rate of
/// change of the acceleration per unit distance along the path.
fn interpolation_error(ticks: &[V2]) -> Vec<f64> {
    let t = ticks.len();
    let second =
        |s: usize| -> V2 { [0, 1].map(|a| ticks[s + 1][a] - 2.0 * ticks[s][a] + ticks[s - 1][a]) };
    let fourth = |s: usize| -> f64 {
        // Central 4th difference at tick `s`, clamped to the available ticks (t >= MIN_TICKS).
        let s = s.clamp(2, t - 3);
        (0..2)
            .map(|a| {
                (ticks[s + 2][a] - 4.0 * ticks[s + 1][a] + 6.0 * ticks[s][a]
                    - 4.0 * ticks[s - 1][a]
                    + ticks[s - 2][a])
                    .powi(2)
            })
            .sum::<f64>()
            .sqrt()
    };
    (0..t - 1)
        .map(|s| {
            let position_error = INTERPOLATION_SCALE * (fourth(s) + fourth(s + 1)) / 2.0;
            // Rate of change of the observed acceleration across this interval.
            // The end intervals borrow the neighbouring pair of ticks (second differences exist
            // only at ticks 1..=t-2), so no interval gets a zero rate.
            let lo = s.clamp(1, t - 3);
            let (a0, a1) = (second(lo), second(lo + 1));
            let da = (a1[0] - a0[0]).hypot(a1[1] - a0[1]);
            let step = (ticks[s + 1][0] - ticks[s][0]).hypot(ticks[s + 1][1] - ticks[s][1]);
            position_error * da / step.max(1e-9)
        })
        .collect()
}

/// Per-tick velocity estimate: exact launch velocity at tick 0, 4th-order central difference
/// inside, 2nd-order central or one-sided near the ends.
fn tangent(ticks: &[V2], v0: V2, s: usize) -> V2 {
    let t = ticks.len();
    [0, 1].map(|a| {
        let p = |i: usize| ticks[i][a];
        if s == 0 {
            v0[a]
        } else if s == t - 1 {
            (3.0 * p(s) - 4.0 * p(s - 1) + p(s - 2)) / 2.0
        } else if s == 1 || s + 2 > t - 1 {
            (p(s + 1) - p(s - 1)) / 2.0
        } else {
            (-p(s + 2) + 8.0 * p(s + 1) - 8.0 * p(s - 1) + p(s - 2)) / 12.0
        }
    })
}

/// The cubic Hermite interpolant at fraction `u` of tick interval `s` using precomputed tangents.
#[inline]
fn hermite_with_tangents(ticks: &[V2], tangents: &[V2], s: usize, u: f64) -> V2 {
    let u2 = u * u;
    let u3 = u2 * u;
    let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
    let h10 = u3 - 2.0 * u2 + u;
    let h01 = -2.0 * u3 + 3.0 * u2;
    let h11 = u3 - u2;
    let (p0, p1) = (ticks[s], ticks[s + 1]);
    let (m0, m1) = (tangents[s], tangents[s + 1]);
    [
        h00 * p0[0] + h10 * m0[0] + h01 * p1[0] + h11 * m1[0],
        h00 * p0[1] + h10 * m0[1] + h01 * p1[1] + h11 * m1[1],
    ]
}

/// Cubic Hermite interpolation of the ticks at every substep using precomputed tangents.
fn interpolate_with_tangents(ticks: &[V2], tangents: &[V2], n: usize) -> Vec<V2> {
    let t = ticks.len();
    let inv_n = 1.0 / n as f64;
    (0..=(t - 1) * n)
        .map(|m| {
            let (s, i) = (m / n, m % n);
            if s == t - 1 {
                return ticks[s];
            }
            hermite_with_tangents(ticks, tangents, s, i as f64 * inv_n)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every tick interval, the first and the last included, gets a nonzero error estimate on a
    /// path whose acceleration changes.
    #[test]
    fn end_intervals_get_interpolation_variance() {
        let ticks: Vec<V2> = (0..12)
            .map(|i| [10.0 * i as f64, 0.05 * (i as f64).powi(4)])
            .collect();
        let error = interpolation_error(&ticks);
        assert_eq!(error.len(), ticks.len() - 1);
        assert!(error.iter().all(|e| *e > 0.0), "{error:?}");
    }

    #[test]
    fn penalty_bounds_include_chords_and_ticks_dropped_by_thinning() {
        let points = [0., 10., 20., 30., 40., 100.].map(|x| Point { x, y: 8. });
        let path = PathData::new(&points, 0., 10., WorldParameters::default()).unwrap();
        let thin = path.thinned(&[0]).unwrap();
        for data in [&path, &thin] {
            assert!(data.may_cross_planet([35., 8., 1.]));
            assert!(data.may_cross_planet([42., 8., 2.]));
            assert!(!data.may_cross_planet([43., 8., 2.]));
            assert!(!data.may_cross_planet([20., 5., 2.]));
        }
    }

    #[test]
    fn joint_derivative_whitening_matches_each_column_alone() {
        let points: Vec<_> = (0..15)
            .map(|i| Point {
                x: 1000. + i as f32 * 4.,
                y: 20. + (i * i) as f32,
            })
            .collect();
        let path = PathData::new(&points, 0., 4., WorldParameters::default()).unwrap();
        let mut columns: [Vec<f64>; 6] =
            std::array::from_fn(|i| (0..path.row_count()).map(|r| (r + 3 * i) as f64).collect());
        let mut expected = columns.clone();
        for (i, column) in expected.iter_mut().enumerate() {
            path.whiten(i % 2, column);
        }
        path.whiten_derivatives(&mut columns);
        assert_eq!(columns, expected);
    }

    /// A thinned path (neighbouring kept rows share nodes) reads the same field values as the full
    /// path: its raw residuals are the full path's at the kept rows.
    #[test]
    fn thinned_path_matches_full_rows() {
        let points: Vec<Point> = (0..40)
            .map(|i| Point {
                x: 500.0 + 4.0 * i as f32 + 0.01 * (i * i) as f32,
                y: 300.0 - 3.0 * i as f32 + 0.02 * (i * i * i) as f32 * 0.01,
            })
            .collect();
        let world = WorldParameters::default();
        let full = PathData::new(&points, 0.0, 3.0, world).unwrap();
        let keep = [0, 1, 2, 7, 12, 13, 30];
        let thin = full.thinned(&keep).unwrap();
        assert_eq!(thin.row_count(), keep.len());
        let field: [Vec<f64>; 2] = [0, 1].map(|axis| {
            full.nodes
                .iter()
                .map(|p| 0.001 * p[axis] + 0.0003 * p[1 - axis])
                .collect()
        });
        let thin_field: [Vec<f64>; 2] = [0, 1].map(|axis| {
            thin.nodes
                .iter()
                .map(|p| 0.001 * p[axis] + 0.0003 * p[1 - axis])
                .collect()
        });
        for axis in 0..2 {
            let mut a = vec![0.0; full.row_count()];
            let mut b = vec![0.0; thin.row_count()];
            full.apply(&field[axis], &mut a, 0..full.row_count());
            thin.apply(&thin_field[axis], &mut b, 0..thin.row_count());
            for (i, &r) in keep.iter().enumerate() {
                assert!((a[r] - b[i]).abs() < 1e-12, "row {r}: {} vs {}", a[r], b[i]);
            }
        }
        assert!(thin.nodes.len() < keep.len() * (2 * world.substeps_per_tick - 1));
    }

    /// Three-tier quadrature (3-pt / 7-pt split Gauss-Radau / exact 2n - 1 on both full and
    /// thinned paths) stays below 5% of every row's measurement floor against the full kernel
    /// across speeds from slow to the velocity cap and radii 10..40, for both the field and all
    /// parameter derivatives (x, y, radius), and keeps whitened L2 error below 0.075 sigma on full
    /// paths and below 0.05 sigma on thinned paths.
    #[test]
    fn far_planets_use_the_three_point_rule() {
        use crate::map::PlanetMap;
        use crate::protocol::Planet;
        use crate::simulation::{ShotObservation, simulate_shot};
        let world = WorldParameters::default();
        let planet = |x: f64, y: f64, radius: f64| Planet {
            x,
            y,
            radius,
            mass: radius.powi(3) / 10.0,
        };
        let planets = vec![
            planet(700.0, 600.0, 40.0),
            planet(1100.0, 900.0, 30.0),
            planet(900.0, 300.0, 20.0),
            planet(820.0, 620.0, 10.0),
        ];
        let map = PlanetMap {
            planets: planets.clone(),
        };
        let mut worst_full_marginal = 0.0_f64;
        let mut worst_thin_marginal = 0.0_f64;
        let mut worst_full_whitened_l2 = 0.0_f64;
        let mut worst_thin_whitened_l2 = 0.0_f64;
        let mut full_tiers = [0usize; 3]; // [3pt, radau7, exact]
        let mut thin_tiers = [0usize; 3]; // [3pt, radau7, exact]
        for velocity in [4.0, 8.0, 20.0, 50.0] {
            for angle in (0..360).step_by(45) {
                let angle = angle as f64;
                let shot = ShotObservation {
                    player_id: 1,
                    angle_degrees: angle,
                    velocity,
                    points: vec![Point { x: 900.0, y: 650.0 }],
                };
                let path = simulate_shot(&map, &shot, world, 400).unwrap();
                let Some(data) = PathData::new(&path.points, angle, velocity, world) else {
                    continue;
                };
                let rows = data.row_count();
                for p in &planets {
                    for r in 0..rows {
                        let far = &data.far[r];
                        let d2 =
                            (p.x - far.points[1][0]).powi(2) + (p.y - far.points[1][1]).powi(2);
                        if d2 > far.far2 {
                            full_tiers[0] += 1;
                        } else if d2 > far.radau_min2 {
                            full_tiers[1] += 1;
                        } else {
                            full_tiers[2] += 1;
                        }
                    }

                    let mut quick = [vec![0.0; rows], vec![0.0; rows]];
                    data.add_planet(p.x, p.y, p.mass, &mut quick);
                    let theta = [p.x, p.y, p.radius];
                    let mut quick_d: [Vec<f64>; 6] = std::array::from_fn(|_| vec![0.0; rows]);
                    data.add_planet_derivatives(
                        theta,
                        p.mass,
                        3.0 * p.mass / p.radius,
                        &mut quick_d,
                    );

                    // Check add_planet_and_whitened_jacobian matches add_planet + whitened derivs.
                    let mut jac_field = [vec![0.0; rows], vec![0.0; rows]];
                    let mut jac_cols: [Vec<f64>; 6] = std::array::from_fn(|_| vec![0.0; rows]);
                    let [c0, c1, c2, c3, c4, c5] = &mut jac_cols;
                    data.add_planet_and_whitened_jacobian(
                        theta,
                        p.mass,
                        3.0 / p.radius,
                        &mut jac_field,
                        [c0, c1, c2, c3, c4, c5],
                    );
                    let mut expected_cols = quick_d.clone();
                    for col in &mut expected_cols {
                        for v in col.iter_mut() {
                            *v = -*v;
                        }
                    }
                    data.whiten_derivatives(&mut expected_cols);
                    for axis in 0..2 {
                        for r in 0..rows {
                            assert!(
                                (jac_field[axis][r] - quick[axis][r]).abs() <= 1e-14,
                                "full field mismatch at axis {axis} row {r}"
                            );
                        }
                    }
                    for col in 0..6 {
                        for r in 0..rows {
                            assert!(
                                (jac_cols[col][r] - expected_cols[col][r]).abs()
                                    <= 1e-9 * expected_cols[col][r].abs().max(1.0),
                                "full jacobian mismatch at col {col} row {r}: {} vs {} (diff={})",
                                jac_cols[col][r],
                                expected_cols[col][r],
                                (jac_cols[col][r] - expected_cols[col][r]).abs()
                            );
                        }
                    }

                    for axis in 0..2 {
                        let field: Vec<f64> = data
                            .nodes
                            .iter()
                            .map(|n| {
                                let (dx, dy) = (p.x - n[0], p.y - n[1]);
                                let d = dx.hypot(dy);
                                [dx, dy][axis] / d * p.mass / (d * d)
                            })
                            .collect();
                        let mut exact = vec![0.0; rows];
                        data.apply(&field, &mut exact, 0..rows);
                        let mut diff: Vec<f64> =
                            (0..rows).map(|r| quick[axis][r] - exact[r]).collect();
                        data.whiten(axis, &mut diff);
                        worst_full_whitened_l2 = worst_full_whitened_l2
                            .max(diff.iter().map(|v| v * v).sum::<f64>().sqrt());
                        for r in 0..rows {
                            let floor = data.floor_variance(axis, r).sqrt();
                            let e = (quick[axis][r] - exact[r]).abs() / floor;
                            worst_full_marginal = worst_full_marginal.max(e);
                            let er =
                                0.1 * (3.0 / p.radius) * (quick[axis][r] - exact[r]).abs() / floor;
                            worst_full_marginal = worst_full_marginal.max(er);
                        }
                        let h = 1e-3;
                        for (param, shift) in [(0usize, (h, 0.0)), (1usize, (0.0, h))] {
                            let shifted = |sign: f64| -> Vec<f64> {
                                let f: Vec<f64> = data
                                    .nodes
                                    .iter()
                                    .map(|n| {
                                        let (dx, dy) = (
                                            p.x + sign * shift.0 - n[0],
                                            p.y + sign * shift.1 - n[1],
                                        );
                                        let d = dx.hypot(dy);
                                        [dx, dy][axis] / d * p.mass / (d * d)
                                    })
                                    .collect();
                                let mut out = vec![0.0; rows];
                                data.apply(&f, &mut out, 0..rows);
                                out
                            };
                            let (plus, minus) = (shifted(1.0), shifted(-1.0));
                            for r in 0..rows {
                                let numeric = (plus[r] - minus[r]) / (2.0 * h);
                                let floor = data.floor_variance(axis, r).sqrt();
                                let e =
                                    0.1 * (quick_d[param * 2 + axis][r] - numeric).abs() / floor;
                                worst_full_marginal = worst_full_marginal.max(e);
                            }
                        }
                    }
                }

                // Verify thinned path matches full path row-for-row across all tiers.
                if rows >= 6 {
                    let keep: Vec<usize> = (0..rows).step_by(2).collect();
                    let mut thin = data.thinned(&keep).unwrap();
                    let dummy_shot = crate::estimator::Shot {
                        obs: shot.clone(),
                        path: Some(data.clone()),
                        contact: None,
                    };
                    let noise = crate::estimator::noise::Noise::new(
                        crate::estimator::noise::ModelError::PRIOR,
                        &planets,
                        &[dummy_shot],
                        Some(planets.len()),
                    );
                    thin.set_noise(&noise);
                    let tn = keep.len();
                    for p in &planets {
                        let mut full_f = [vec![0.0; rows], vec![0.0; rows]];
                        data.add_planet(p.x, p.y, p.mass, &mut full_f);
                        let mut quick = [vec![0.0; tn], vec![0.0; tn]];
                        thin.add_planet(p.x, p.y, p.mass, &mut quick);
                        for (r, &fr) in keep.iter().enumerate() {
                            let far = &thin.far[r];
                            let cd2 =
                                (p.x - far.points[1][0]).powi(2) + (p.y - far.points[1][1]).powi(2);
                            if cd2 > far.far2 {
                                thin_tiers[0] += 1;
                            } else if cd2 > far.radau_min2 {
                                thin_tiers[1] += 1;
                            } else {
                                thin_tiers[2] += 1;
                            }
                            for axis in 0..2 {
                                assert!(
                                    (full_f[axis][fr] - quick[axis][r]).abs() <= 1e-14,
                                    "thinned mismatch at row {fr}"
                                );
                            }
                        }
                        let theta = [p.x, p.y, p.radius];
                        let mut quick_d: [Vec<f64>; 6] = std::array::from_fn(|_| vec![0.0; tn]);
                        thin.add_planet_derivatives(
                            theta,
                            p.mass,
                            3.0 * p.mass / p.radius,
                            &mut quick_d,
                        );
                        let mut jac_field = [vec![0.0; tn], vec![0.0; tn]];
                        let mut jac_cols: [Vec<f64>; 6] = std::array::from_fn(|_| vec![0.0; tn]);
                        let [c0, c1, c2, c3, c4, c5] = &mut jac_cols;
                        thin.add_planet_and_whitened_jacobian(
                            theta,
                            p.mass,
                            3.0 / p.radius,
                            &mut jac_field,
                            [c0, c1, c2, c3, c4, c5],
                        );
                        let mut expected_cols = quick_d.clone();
                        for col in &mut expected_cols {
                            for v in col.iter_mut() {
                                *v = -*v;
                            }
                        }
                        thin.whiten_derivatives(&mut expected_cols);
                        for axis in 0..2 {
                            for r in 0..tn {
                                assert!(
                                    (jac_field[axis][r] - quick[axis][r]).abs() <= 1e-14,
                                    "thin field mismatch at axis {axis} row {r}"
                                );
                            }
                        }
                        for col in 0..6 {
                            for r in 0..tn {
                                assert!(
                                    (jac_cols[col][r] - expected_cols[col][r]).abs()
                                        <= 1e-10 * expected_cols[col][r].abs().max(1.0),
                                    "thin jacobian mismatch at col {col} row {r}"
                                );
                            }
                        }
                        for axis in 0..2 {
                            let field: Vec<f64> = thin
                                .nodes
                                .iter()
                                .map(|n| {
                                    let (dx, dy) = (p.x - n[0], p.y - n[1]);
                                    let d = dx.hypot(dy);
                                    [dx, dy][axis] / d * p.mass / (d * d)
                                })
                                .collect();
                            let mut exact = vec![0.0; tn];
                            thin.apply(&field, &mut exact, 0..tn);
                            let mut diff: Vec<f64> =
                                (0..tn).map(|r| quick[axis][r] - exact[r]).collect();
                            thin.whiten(axis, &mut diff);
                            worst_thin_whitened_l2 = worst_thin_whitened_l2
                                .max(diff.iter().map(|v| v * v).sum::<f64>().sqrt());
                            for r in 0..tn {
                                let floor = thin.floor_variance(axis, r).sqrt();
                                let e = (quick[axis][r] - exact[r]).abs() / floor;
                                worst_thin_marginal = worst_thin_marginal.max(e);
                            }
                        }
                    }
                }
            }
        }
        assert!(
            full_tiers[0] > 1000 && full_tiers[1] > 10,
            "expected all full tiers exercised: {full_tiers:?}"
        );
        assert!(
            thin_tiers[0] > 500 && thin_tiers[1] > 5,
            "expected all thin tiers exercised: {thin_tiers:?}"
        );
        assert!(
            worst_full_marginal < 0.05 && worst_thin_marginal < 0.05,
            "worst marginal error full={worst_full_marginal} thin={worst_thin_marginal}"
        );
        assert!(
            worst_full_whitened_l2 < 0.075 && worst_thin_whitened_l2 < 0.05,
            "worst whitened L2 full={worst_full_whitened_l2} thin={worst_thin_whitened_l2}"
        );
    }
}
