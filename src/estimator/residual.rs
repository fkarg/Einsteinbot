//! Residual correction for aiming (P17): the conditional mean of the model-error process
//! (`noise.rs`) along each observed path, spread to nearby space for the targeting simulation.
//!
//! Along a path, the residual of every row against the published map is the model-error process
//! plus the measurement floor; both are the linear-Gaussian state-space model of `noise.rs`
//! (state `[f, f', n_r, n_r+1, n_r+2]`), so a Kalman filter and Rauch-Tung-Striebel smoother give
//! the exact posterior mean of the process `f` at each row centre (`smooth`). Rows within
//! `CLEARANCE` of a map planet's surface are not observed, as in the model-error estimate.
//!
//! Off the paths there is no exact model (the process is one-dimensional per path), so the
//! smoothed values are spread by a heuristic on a 15-unit raster (`spread`): the average of the
//! rows in and next to the nearest cell that holds rows, times the Matern-3/2 correlation of the
//! distance to that cell at the process length. It is strongest on observed rows, decays to zero
//! with distance, and is zero inside (and one raster cell around) every map planet. The process
//! length is the median over the rows of `length * max(d_U, rho0) / 100`.
//!
//! Gate: when the largest process sd anywhere (`scale * 100 / max(rho0, 20)`) or the largest
//! correction is below `GATE_ACCELERATION`, nothing is built or applied (`ResidualGate`).
use super::Shot;
use super::noise::{ModelError, Noise, nearest_free_rect_xy};
use super::work::par_map;
use crate::map::Vec2;
use crate::protocol::Planet;
use crate::simulation::WorldParameters;
use std::ops::Range;
use std::sync::{Arc, OnceLock};

/// An acceleration that moves a shot by about one unit over 100 ticks (`a t^2 / 2`), about five
/// times the f32 rounding floor of a row near coordinate 1000. Below it a correction cannot move
/// an aimed shot enough to matter.
pub const GATE_ACCELERATION: f64 = 2e-4;
/// Rows this close to a map planet's surface are not observed (`noise::Series`).
const CLEARANCE: f64 = 20.0;
/// `d_U` clamp of the process shape (`noise.rs`).
const MIN_DISTANCE: f64 = 20.0;
/// Raster cell size (world units).
const CELL: f64 = 15.0;
/// A sensitivity check for off-path extrapolation, in world units.
const SHORT_RANGE_LENGTH: f64 = 150.0;

/// The model-error scalars the correction was built with (serialized with the belief, so a
/// recorded decision can rebuild the same correction from its belief and the capture's paths).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ResidualModel {
    pub scale: f64,
    pub length: f64,
    pub white: f64,
    /// The known total planet count the noise used (`None`: the prior; also in captures before
    /// P18, which used a fixed 24).
    #[serde(default)]
    pub total_planets: Option<usize>,
}

impl ResidualModel {
    pub(super) fn new(m: ModelError, total_planets: Option<usize>) -> Self {
        Self {
            scale: m.scale,
            length: m.length,
            white: m.white,
            total_planets,
        }
    }
}

impl From<ResidualModel> for ModelError {
    fn from(m: ResidualModel) -> Self {
        Self {
            scale: m.scale,
            length: m.length,
            white: m.white,
        }
    }
}

/// Why no correction is applied. Not applied is not zero model error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResidualGate {
    /// The belief did not come from the estimator (oracle map, replay without the paths).
    NotComputed,
    /// The largest process sd is below `GATE_ACCELERATION` (complete or nearly complete map):
    /// nothing was computed.
    ScaleBelowThreshold,
    /// Built, but the largest correction is below `GATE_ACCELERATION`: not applied.
    MagnitudeBelowThreshold,
    /// No path has an observed row, or the process is off (no admissible region).
    NoEvidence,
}

/// The correction field on a raster over the battlefield and its margin (bilinear in between,
/// zero outside). Acceleration units (position per tick squared), like `PlanetMap::acceleration`.
#[derive(Clone, Debug)]
pub struct ResidualCorrection {
    origin: [f64; 2],
    inv_cell: f64,
    max_u: f64,
    max_v: f64,
    nx: usize,
    values: Arc<[[f64; 2]]>,
    short_range: Option<Arc<ResidualCorrection>>,
    /// The process length the field decays at (world units).
    pub length: f64,
    /// Largest correction magnitude on the raster.
    pub max_magnitude: f64,
    /// Observed rows that contributed.
    pub rows: usize,
    pub model: ResidualModel,
}

impl ResidualCorrection {
    pub(crate) fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.values, &other.values)
    }

    /// Whether `self` and `other` hold the same correction raster.
    pub(crate) fn same_field(&self, other: &Self) -> bool {
        self.ptr_eq(other)
            || (self.rows == other.rows
                && self.max_magnitude == other.max_magnitude
                && self.length == other.length
                && self.origin == other.origin
                && self.inv_cell == other.inv_cell
                && self.nx == other.nx
                && self.values.as_ref() == other.values.as_ref())
    }
}

/// 1-cell register cursor for sequential trajectory queries along a `ResidualCorrection`.
pub struct ResidualCursor<'a> {
    correction: &'a ResidualCorrection,
    cell_i: usize,
    cell_j: usize,
    a: [f64; 2],
    b: [f64; 2],
    c: [f64; 2],
    d: [f64; 2],
}

impl ResidualCursor<'_> {
    #[inline(always)]
    pub fn at(&mut self, p: Vec2) -> Vec2 {
        let u = (p.x - self.correction.origin[0]) * self.correction.inv_cell;
        let v = (p.y - self.correction.origin[1]) * self.correction.inv_cell;
        if !(u >= 0.0 && v >= 0.0 && u < self.correction.max_u && v < self.correction.max_v) {
            return Vec2::default();
        }
        let i = u as usize;
        let j = v as usize;
        if i != self.cell_i || j != self.cell_j {
            self.cell_i = i;
            self.cell_j = j;
            let row0 = j * self.correction.nx + i;
            let row1 = row0 + self.correction.nx;
            let vals = &self.correction.values;
            self.a = vals[row0];
            self.b = vals[row0 + 1];
            self.c = vals[row1];
            self.d = vals[row1 + 1];
        }
        let fu = u - i as f64;
        let fv = v - j as f64;
        let one_fu = 1.0 - fu;
        let one_fv = 1.0 - fv;
        Vec2::new(
            (self.a[0] * one_fu + self.b[0] * fu) * one_fv
                + (self.c[0] * one_fu + self.d[0] * fu) * fv,
            (self.a[1] * one_fu + self.b[1] * fu) * one_fv
                + (self.c[1] * one_fu + self.d[1] * fu) * fv,
        )
    }
}

impl ResidualCorrection {
    /// Create a 1-cell register cursor for sequential substep queries.
    #[inline]
    pub fn cursor(&self) -> ResidualCursor<'_> {
        ResidualCursor {
            correction: self,
            cell_i: usize::MAX,
            cell_j: usize::MAX,
            a: [0.0; 2],
            b: [0.0; 2],
            c: [0.0; 2],
            d: [0.0; 2],
        }
    }

    /// A second extrapolation of the same evidence, with distance decay capped at 150 units.
    /// The alternative exists only when shortening the length changes the field.
    pub(crate) fn short_range(&self) -> Option<&Self> {
        self.short_range.as_deref()
    }

    /// The correction at `p` (zero outside the raster).
    #[inline]
    pub fn at(&self, p: Vec2) -> Vec2 {
        let u = (p.x - self.origin[0]) * self.inv_cell;
        let v = (p.y - self.origin[1]) * self.inv_cell;
        if !(u >= 0.0 && v >= 0.0 && u < self.max_u && v < self.max_v) {
            return Vec2::default();
        }
        let (i, j) = (u as usize, v as usize);
        let (fu, fv) = (u - i as f64, v - j as f64);
        let row0 = j * self.nx + i;
        let row1 = row0 + self.nx;
        let a = self.values[row0];
        let b = self.values[row0 + 1];
        let c = self.values[row1];
        let d = self.values[row1 + 1];
        let one_fu = 1.0 - fu;
        let one_fv = 1.0 - fv;
        Vec2::new(
            (a[0] * one_fu + b[0] * fu) * one_fv + (c[0] * one_fu + d[0] * fu) * fv,
            (a[1] * one_fu + b[1] * fu) * one_fv + (c[1] * one_fu + d[1] * fu) * fv,
        )
    }
}

/// Largest process sd anywhere under `noise` (0 without an admissible region).
pub(super) fn peak_sd(noise: &Noise) -> f64 {
    if noise.rho0 <= 0.0 || !noise.rho0.is_finite() {
        return 0.0;
    }
    noise.model.scale * 100.0 / noise.rho0.max(MIN_DISTANCE)
}

/// One observed row: its centre, the smoothed process (both axes), its posterior variance over
/// the prior variance (both axes; 1 when not computed) and the process length there.
struct Row {
    center: [f64; 2],
    mean: [f64; 2],
    relative: [f64; 2],
    length: f64,
}

/// The correction for the map `planets` from the paths of `shots` under `noise` (built from the
/// same map and paths), on up to `threads` threads (the result does not depend on them).
pub(super) fn build(
    planets: &[Planet],
    shots: &[Shot],
    sections: &[Section],
    noise: &Noise,
    threads: usize,
) -> Result<ResidualCorrection, ResidualGate> {
    if peak_sd(noise) < GATE_ACCELERATION {
        return Err(if noise.rho0 > 0.0 {
            ResidualGate::ScaleBelowThreshold
        } else {
            ResidualGate::NoEvidence
        });
    }
    let rows = observed_rows(planets, shots, sections, noise, threads, false);
    if rows.is_empty() {
        return Err(ResidualGate::NoEvidence);
    }
    let correction = spread(
        &rows,
        median_length(&rows),
        planets,
        ResidualModel::new(noise.model, noise.total),
    );
    if correction.max_magnitude < GATE_ACCELERATION {
        return Err(ResidualGate::MagnitudeBelowThreshold);
    }
    Ok(correction)
}

/// The process length the fields decay at: the median over the rows (not empty).
fn median_length(rows: &[Row]) -> f64 {
    let mut lengths: Vec<f64> = rows.iter().map(|r| r.length).collect();
    let middle = lengths.len() / 2;
    let (_, &mut length, _) = lengths.select_nth_unstable_by(middle, f64::total_cmp);
    length
}

/// Rows of one shot's path.
pub(super) type Section = (usize, Range<usize>);

/// The path sections the correction is built from: the runs of rows in raster cells that no earlier
/// path has a row in. The field averages the rows around a cell, so more paths through covered
/// ground cost a smoothing pass each and only let busy cells outweigh their neighbours. Depends
/// only on the paths and their order, so the estimator extends it path by path (`cover`).
pub(super) struct NewGround {
    covered: Vec<bool>,
    /// Shots taken in (the first ones of the slice given to `cover`).
    shots: usize,
    pub sections: Vec<Section>,
}

impl NewGround {
    pub fn new() -> Self {
        let (_, nx, ny) = raster();
        Self {
            covered: vec![false; nx * ny],
            shots: 0,
            sections: Vec::new(),
        }
    }

    pub fn of(shots: &[Shot]) -> Self {
        let mut ground = Self::new();
        ground.cover(shots);
        ground
    }

    /// Take in the shots of `shots` not taken in yet.
    pub fn cover(&mut self, shots: &[Shot]) {
        let (origin, nx, ny) = raster();
        for (k, shot) in shots.iter().enumerate().skip(self.shots) {
            let Some(path) = &shot.path else { continue };
            let first = self.sections.len();
            let mut cells = Vec::new();
            for r in 0..path.row_count() {
                let Some(cell) = raster_index(path.center(r), origin, nx, ny) else {
                    continue;
                };
                if self.covered[cell] {
                    continue;
                }
                cells.push(cell);
                match self.sections[first..].last_mut() {
                    Some((_, rows)) if rows.end == r => rows.end = r + 1,
                    _ => self.sections.push((k, r..r + 1)),
                }
            }
            // Only now, so a path keeps all its rows in a cell it is the first to reach.
            for cell in cells {
                self.covered[cell] = true;
            }
        }
        self.shots = shots.len();
    }
}

/// The observed rows of `sections` of the paths of `shots` with the smoothed process, in order; with `variance`
/// also their relative posterior variance.
fn observed_rows(
    planets: &[Planet],
    shots: &[Shot],
    sections: &[Section],
    noise: &Noise,
    threads: usize,
    variance: bool,
) -> Vec<Row> {
    let excess = noise.model.white * noise.model.white;
    let planet_disks: Vec<(f64, f64, f64)> = planets
        .iter()
        .map(|p| {
            let r = p.radius + CLEARANCE;
            (p.x, p.y, r * r)
        })
        .collect();
    // Sections are smoothed independently, so in parallel; the rows keep their order.
    par_map(sections, threads, |(shot, section)| {
        let path = shots[*shot].path.as_ref().expect("a section has a path");
        let n = section.len();
        let centers: Vec<[f64; 2]> = section.clone().map(|r| path.center(r)).collect();
        let missing: Vec<bool> = centers
            .iter()
            .map(|c| {
                planet_disks.iter().any(|&(px, py, r2)| {
                    let dx = px - c[0];
                    let dy = py - c[1];
                    dx * dx + dy * dy <= r2
                })
            })
            .collect();
        if missing.iter().all(|m| *m) {
            return Vec::new();
        }
        let mut prediction = [vec![0.0; n], vec![0.0; n]];
        for p in planets {
            path.add_planet_to(section.clone(), p.x, p.y, p.mass, &mut prediction);
        }
        let shape: Vec<(f64, f64)> = centers.iter().map(|c| noise.shape(*c)).collect();
        let steps = build_steps(&path.floor().arc[section.clone()], &shape);
        let mut raw = vec![0.0; n];
        let posteriors = [0, 1].map(|axis| {
            path.raw_residual(axis, section.start, &prediction[axis], &mut raw);
            let ticks = path
                .floor()
                .ticks
                .as_ref()
                .map(|v| &v[axis][section.start..section.end + 2]);
            smooth_posterior_with_steps(
                &steps,
                ticks,
                &path.floor().white[axis][section.clone()],
                excess,
                &missing,
                &raw,
                variance,
            )
        });
        let relative = |axis: usize, r: usize| {
            let prior = shape[r].0 * shape[r].0;
            match posteriors[axis].1.get(r) {
                Some(v) if prior > 0.0 => (v / prior).min(1.0),
                _ => 1.0,
            }
        };
        (0..n)
            .filter(|r| !missing[*r])
            .map(|r| Row {
                center: centers[r],
                mean: [posteriors[0].0[r], posteriors[1].0[r]],
                relative: [relative(0, r), relative(1, r)],
                length: shape[r].1,
            })
            .collect()
    })
    .into_iter()
    .flatten()
    .collect()
}

/// Axis-independent state-space step parameters of one row: the 2x2 transition of `(f, f')`,
/// its symmetric 2x2 process noise `[q00, q01, q11]` and the stationary variance `[sd^2, (lambda*sd)^2]`.
#[derive(Clone, Copy)]
struct Step {
    tr: [f64; 4],
    q: [f64; 3],
    stat: [f64; 2],
}

fn build_steps(arc: &[f64], shape: &[(f64, f64)]) -> Vec<Step> {
    let n = arc.len();
    let root3 = 3f64.sqrt();
    let mut steps = Vec::with_capacity(n);
    for t in 0..n {
        let (sd, length) = shape[t];
        let lambda = root3 / length;
        let s0 = sd * sd;
        let s1 = lambda * lambda * s0;
        if t == 0 {
            steps.push(Step {
                tr: [0.0; 4],
                q: [0.0; 3],
                stat: [s0, s1],
            });
        } else {
            let previous = shape[t - 1].0;
            let ratio = if previous > 0.0 { sd / previous } else { 0.0 };
            let d = arc[t] - arc[t - 1];
            let ld = lambda * d;
            let e = (-ld).exp();
            let f0 = e * (1.0 + ld);
            let f1 = e * d;
            let f2 = -e * lambda * ld;
            let f3 = e * (1.0 - ld);
            let q00 = s0 - (f0 * f0 * s0 + f1 * f1 * s1);
            let q01 = -(f0 * f2 * s0 + f1 * f3 * s1);
            let q11 = s1 - (f2 * f2 * s0 + f3 * f3 * s1);
            steps.push(Step {
                tr: [f0 * ratio, f1 * ratio, f2 * ratio, f3 * ratio],
                q: [q00, q01, q11],
                stat: [s0, s1],
            });
        }
    }
    steps
}

/// Posterior mean of the process `f` at each row of one path axis (Kalman filter and exact
/// Bryson-Frazier adjoint smoother of the `noise.rs` state-space model). `shape` is the process
/// (sd, length) per row, `ticks` the rounding variance per tick (rows + 2), `white` the white
/// variance per row; rows with `missing` are not observed. With `variance` also the posterior
/// variance of `f` at each row (the smoothed covariance; empty without); the means are bit for
/// bit identical with or without `variance`.
#[cfg_attr(not(test), allow(dead_code))]
fn smooth_posterior(
    arc: &[f64],
    shape: &[(f64, f64)],
    ticks: &[f64],
    white: &[f64],
    missing: &[bool],
    y: &[f64],
    variance: bool,
) -> (Vec<f64>, Vec<f64>) {
    let steps = build_steps(arc, shape);
    smooth_posterior_with_steps(&steps, Some(ticks), white, 0.0, missing, y, variance)
}

fn smooth_posterior_with_steps(
    steps: &[Step],
    ticks: Option<&[f64]>,
    white: &[f64],
    excess: f64,
    missing: &[bool],
    y: &[f64],
    variance: bool,
) -> (Vec<f64>, Vec<f64>) {
    const H: [f64; 5] = [1.0, 0.0, 1.0, -2.0, 1.0];
    let n = steps.len();
    if n == 0 {
        return (Vec::new(), Vec::new());
    }
    let tick = |t: usize| ticks.map_or(0.0, |v| v[t]);
    let mut m_pred0 = Vec::with_capacity(n);
    let mut p_pred0 = Vec::with_capacity(n);
    let mut gains = Vec::with_capacity(n);
    let mut innov_over_s = Vec::with_capacity(n);
    let mut inv_s_vec = if variance {
        Vec::with_capacity(n)
    } else {
        Vec::new()
    };

    let mut m = [0.0; 5];
    let mut p = [[0.0; 5]; 5];
    for t in 0..n {
        let step = steps[t];
        if t == 0 {
            p[0][0] = step.stat[0];
            p[1][1] = step.stat[1];
            p[2][2] = tick(0);
            p[3][3] = tick(1);
            p[4][4] = tick(2);
        } else {
            let [a0, a1, a2, a3] = step.tr;
            m = [
                a0 * m[0] + a1 * m[1],
                a2 * m[0] + a3 * m[1],
                m[3],
                m[4],
                0.0,
            ];
            let (p00, p01, p11) = (p[0][0], p[0][1], p[1][1]);
            let t00 = a0 * p00 + a1 * p01;
            let t01 = a0 * p01 + a1 * p11;
            let t10 = a2 * p00 + a3 * p01;
            let t11 = a2 * p01 + a3 * p11;
            let q00 = a0 * t00 + a1 * t01 + step.q[0];
            let q01 = a0 * t10 + a1 * t11 + step.q[1];
            let q11 = a2 * t10 + a3 * t11 + step.q[2];
            let q02 = a0 * p[0][3] + a1 * p[1][3];
            let q03 = a0 * p[0][4] + a1 * p[1][4];
            let q12 = a2 * p[0][3] + a3 * p[1][3];
            let q13 = a2 * p[0][4] + a3 * p[1][4];
            let q22 = p[3][3];
            let q23 = p[3][4];
            let q33 = p[4][4];
            let q44 = tick(t + 2);
            p[0] = [q00, q01, q02, q03, 0.0];
            p[1] = [0.0, q11, q12, q13, 0.0];
            p[2] = [0.0, 0.0, q22, q23, 0.0];
            p[3] = [0.0, 0.0, 0.0, q33, 0.0];
            p[4] = [0.0, 0.0, 0.0, 0.0, q44];
        }
        m_pred0.push(m[0]);
        p_pred0.push(p[0]);
        if !missing[t] {
            let ph = [
                p[0][0] + p[0][2] - 2.0 * p[0][3],
                p[0][1] + p[1][2] - 2.0 * p[1][3],
                p[0][2] + p[2][2] - 2.0 * p[2][3],
                p[0][3] + p[2][3] - 2.0 * p[3][3],
                p[4][4],
            ];
            let s = ph[0] + ph[2] - 2.0 * ph[3] + ph[4] + white[t] + excess;
            let inv_s = 1.0 / s;
            let gain = ph.map(|v| v * inv_s);
            let innov = y[t] - (m[0] + m[2] - 2.0 * m[3] + m[4]);
            for i in 0..5 {
                m[i] += gain[i] * innov;
            }
            for i in 0..5 {
                let gi = gain[i];
                for j in i..5 {
                    p[i][j] -= gi * ph[j];
                }
            }
            gains.push(gain);
            innov_over_s.push(innov * inv_s);
            if variance {
                inv_s_vec.push(inv_s);
            }
        } else {
            gains.push([0.0; 5]);
            innov_over_s.push(0.0);
            if variance {
                inv_s_vec.push(0.0);
            }
        }
    }

    // Backward Bryson-Frazier adjoint pass:
    // u_t = A_{t+1}^T r_t, r_{t-1} = u_t + H * (innov_t / S_t - K_t^T u_t),
    // smoothed mean f_t = m_pred[t][0] + p_pred[t][0] . r_{t-1}.
    let mut mean = vec![0.0; n];
    let mut variances = if variance { vec![0.0; n] } else { Vec::new() };
    let mut r = [0.0; 5];
    let mut n_mat = [[0.0; 5]; 5];
    for t in (0..n).rev() {
        let u = if t + 1 < n {
            let tr = steps[t + 1].tr;
            [
                tr[0] * r[0] + tr[2] * r[1],
                tr[1] * r[0] + tr[3] * r[1],
                0.0,
                r[2],
                r[3],
            ]
        } else {
            [0.0; 5]
        };
        if !missing[t] {
            let g = gains[t];
            let ku = g[0] * u[0] + g[1] * u[1] + g[2] * u[2] + g[3] * u[3] + g[4] * u[4];
            let alpha = innov_over_s[t] - ku;
            r = [
                u[0] + alpha,
                u[1],
                u[2] + alpha,
                u[3] - 2.0 * alpha,
                u[4] + alpha,
            ];
        } else {
            r = u;
        }
        let p0 = p_pred0[t];
        mean[t] =
            m_pred0[t] + p0[0] * r[0] + p0[1] * r[1] + p0[2] * r[2] + p0[3] * r[3] + p0[4] * r[4];

        if variance {
            let m_mat = if t + 1 < n {
                let tr = steps[t + 1].tr;
                let mut m_mat = [[0.0; 5]; 5];
                // Top-left 2x2: T^T N_{0:2, 0:2} T
                for i in 0..2 {
                    let (a0, a1) = (tr[i], tr[2 + i]);
                    for k in 0..2 {
                        let (b0, b1) = (tr[k], tr[2 + k]);
                        m_mat[i][k] = a0 * (b0 * n_mat[0][0] + b1 * n_mat[0][1])
                            + a1 * (b0 * n_mat[1][0] + b1 * n_mat[1][1]);
                    }
                    // Cross terms with cols 3, 4 (which map from rows 2, 3 of N)
                    for j in 0..2 {
                        let v = a0 * n_mat[0][2 + j] + a1 * n_mat[1][2 + j];
                        m_mat[i][3 + j] = v;
                        m_mat[3 + j][i] = v;
                    }
                }
                for i in 0..2 {
                    for j in 0..2 {
                        m_mat[3 + i][3 + j] = n_mat[2 + i][2 + j];
                    }
                }
                m_mat
            } else {
                [[0.0; 5]; 5]
            };
            if !missing[t] {
                let g = gains[t];
                let v: [f64; 5] = std::array::from_fn(|i| {
                    m_mat[i][0] * g[0]
                        + m_mat[i][1] * g[1]
                        + m_mat[i][2] * g[2]
                        + m_mat[i][3] * g[3]
                        + m_mat[i][4] * g[4]
                });
                let beta = g[0] * v[0] + g[1] * v[1] + g[2] * v[2] + g[3] * v[3] + g[4] * v[4];
                let h_scale = inv_s_vec[t] + beta;
                for i in 0..5 {
                    for j in 0..5 {
                        n_mat[i][j] =
                            m_mat[i][j] - H[i] * v[j] - v[i] * H[j] + h_scale * H[i] * H[j];
                    }
                }
            } else {
                n_mat = m_mat;
            }
            let mut reduction = 0.0;
            for i in 0..5 {
                let row_dot = n_mat[i][0] * p0[0]
                    + n_mat[i][1] * p0[1]
                    + n_mat[i][2] * p0[2]
                    + n_mat[i][3] * p0[3]
                    + n_mat[i][4] * p0[4];
                reduction += p0[i] * row_dot;
            }
            variances[t] = (p0[0] - reduction).max(0.0);
        }
    }
    (mean, variances)
}

/// The posterior sd of the model-error process off the observed paths (P5b, offline): the prior
/// sd (`Noise::shape`) times the square root of a relative posterior variance on a 15-unit raster
/// (bilinear in between, 1 outside). The correction (`ResidualCorrection`) is its mean.
///
/// On a path the relative variance is exact (the smoothed variance over the prior variance per
/// row and axis). Off the paths it is conditioned on the nearest observed cell only, as the mean
/// is spread: with Matern-3/2 correlation `rho` of the distance at the process length and
/// relative variance `u` there, `1 - rho^2 (1 - u)`. Ignoring the other paths overstates the
/// variance between paths; it tends to the prior far from every path.
#[derive(Clone, Debug)]
pub struct ResidualPosterior {
    origin: [f64; 2],
    cell: f64,
    nx: usize,
    ny: usize,
    relative: Vec<[f64; 2]>,
    noise: Noise,
    /// The process length the variance relaxes at (world units).
    pub length: f64,
    /// Observed rows that contributed.
    pub rows: usize,
}

impl ResidualPosterior {
    /// Posterior variance over prior variance at `p`, per axis (1 outside the raster or without
    /// rows).
    pub fn relative_at(&self, p: Vec2) -> Vec2 {
        let u = (p.x - self.origin[0]) / self.cell;
        let v = (p.y - self.origin[1]) / self.cell;
        if !(u >= 0.0 && v >= 0.0) {
            return Vec2::new(1.0, 1.0);
        }
        let (i, j) = (u.floor() as usize, v.floor() as usize);
        if i + 1 >= self.nx || j + 1 >= self.ny {
            return Vec2::new(1.0, 1.0);
        }
        let (fu, fv) = (u - i as f64, v - j as f64);
        let at = |i: usize, j: usize| self.relative[j * self.nx + i];
        let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1));
        let mix = |k: usize| {
            (a[k] * (1.0 - fu) + b[k] * fu) * (1.0 - fv) + (c[k] * (1.0 - fu) + d[k] * fu) * fv
        };
        Vec2::new(mix(0), mix(1))
    }

    /// Posterior sd of the process at `p` per axis (acceleration units).
    pub fn sd_at(&self, p: Vec2) -> Vec2 {
        let prior = self.noise.shape([p.x, p.y]).0;
        let u = self.relative_at(p);
        Vec2::new(prior * u.x.max(0.0).sqrt(), prior * u.y.max(0.0).sqrt())
    }

    /// Prior (sd, length) of the process at `p` (`Noise::shape`).
    pub fn prior_at(&self, p: Vec2) -> (f64, f64) {
        self.noise.shape([p.x, p.y])
    }
}

/// The posterior of the model-error process for the map `planets` from the paths of `shots` under
/// `noise`, as `build` conditions it (no gates: without rows it is the prior).
pub(super) fn posterior(
    planets: &[Planet],
    shots: &[Shot],
    noise: &Noise,
    threads: usize,
) -> ResidualPosterior {
    let rows = observed_rows(
        planets,
        shots,
        &NewGround::of(shots).sections,
        noise,
        threads,
        true,
    );
    let length = if rows.is_empty() {
        f64::INFINITY
    } else {
        median_length(&rows)
    };
    let (origin, nx, ny) = raster();
    let cell = CELL;
    // Channels: weight, weighted relative x, weighted relative y.
    let mut grid = vec![[0.0f64; 3]; nx * ny];
    let mut observed = vec![false; nx * ny];
    for row in &rows {
        if let Some(k) = raster_index(row.center, origin, nx, ny) {
            grid[k][0] += 1.0;
            grid[k][1] += row.relative[0];
            grid[k][2] += row.relative[1];
            observed[k] = true;
        }
    }
    blur_observed(&mut grid, &observed, nx, ny, 1.0);
    for (g, &obs) in grid.iter_mut().zip(&observed) {
        if obs {
            let inv = 1.0 / g[0];
            g[1] = (g[1] * inv).clamp(0.0, 1.0);
            g[2] = (g[2] * inv).clamp(0.0, 1.0);
        }
    }
    let nearest = nearest_free_rect_xy(&observed, nx, ny, 0, nx, 0, ny);
    let scale = 3f64.sqrt() * cell / length;
    let mut decay_cache = [f64::NAN; 2048];
    decay_cache[0] = 1.0;
    let mut relative = vec![[1.0; 2]; nx * ny];
    for j in 0..ny {
        let row_off = j * nx;
        for i in 0..nx {
            let k = row_off + i;
            let (si, sj) = nearest[k];
            if si == u16::MAX {
                continue;
            }
            let seed = sj as usize * nx + si as usize;
            let [_, ux, uy] = grid[seed];
            if seed == k {
                relative[k] = [ux, uy];
            } else {
                let di = i as isize - si as isize;
                let dj = j as isize - sj as isize;
                let d2 = (di * di + dj * dj) as usize;
                let rho = cached_matern(d2, scale, &mut decay_cache);
                let rho2 = rho * rho;
                relative[k] = [1.0 - rho2 * (1.0 - ux), 1.0 - rho2 * (1.0 - uy)];
            }
        }
    }
    ResidualPosterior {
        origin,
        cell,
        nx,
        ny,
        relative,
        noise: noise.clone(),
        length,
        rows: rows.len(),
    }
}

/// Origin and node counts of the 15-unit raster over the battlefield and its margin.
fn raster() -> ([f64; 2], usize, usize) {
    let world = WorldParameters::default();
    let origin = [-world.margin, -world.margin];
    let nx = ((world.battlefield_width + 2.0 * world.margin) / CELL).ceil() as usize + 1;
    let ny = ((world.battlefield_height + 2.0 * world.margin) / CELL).ceil() as usize + 1;
    (origin, nx, ny)
}

/// The raster node nearest to `c`, if it is on the raster.
fn raster_index(c: [f64; 2], origin: [f64; 2], nx: usize, ny: usize) -> Option<usize> {
    let i = ((c[0] - origin[0]) / CELL).round();
    let j = ((c[1] - origin[1]) / CELL).round();
    (i >= 0.0 && j >= 0.0 && (i as usize) < nx && (j as usize) < ny)
        .then(|| j as usize * nx + i as usize)
}

/// Spread the row values over a raster of the battlefield and its margin: each cell holding rows
/// gets the Gaussian-weighted average (sd one cell) of the rows around it; every other cell the
/// value of the nearest such cell times the Matern-3/2 correlation of the distance to it at
/// `length`. Zero within one cell of a planet disk.
fn spread(
    rows: &[Row],
    length: f64,
    planets: &[Planet],
    model: ResidualModel,
) -> ResidualCorrection {
    let cell = CELL;
    let (origin, nx, ny) = raster();
    // Channels: weight, weighted x, weighted y.
    let mut grid = vec![[0.0f64; 3]; nx * ny];
    let mut observed = vec![false; nx * ny];
    for row in rows {
        if let Some(k) = raster_index(row.center, origin, nx, ny) {
            grid[k][0] += 1.0;
            grid[k][1] += row.mean[0];
            grid[k][2] += row.mean[1];
            observed[k] = true;
        }
    }
    blur_observed(&mut grid, &observed, nx, ny, 1.0);
    for (g, &obs) in grid.iter_mut().zip(&observed) {
        if obs {
            let inv = 1.0 / g[0];
            g[1] *= inv;
            g[2] *= inv;
        }
    }
    let nearest = nearest_free_rect_xy(&observed, nx, ny, 0, nx, 0, ny);
    let mut masked = vec![false; nx * ny];
    for p in planets {
        let radius = p.radius + cell;
        let r2 = radius * radius;
        let i0 = ((p.x - radius - origin[0]) / cell).floor().max(0.0) as usize;
        let i1 = (((p.x + radius - origin[0]) / cell).ceil().max(0.0) as usize).min(nx - 1);
        let j0 = ((p.y - radius - origin[1]) / cell).floor().max(0.0) as usize;
        let j1 = (((p.y + radius - origin[1]) / cell).ceil().max(0.0) as usize).min(ny - 1);
        for j in j0..=j1 {
            let dy = p.y - (origin[1] + j as f64 * cell);
            let dy2 = dy * dy;
            if dy2 > r2 {
                continue;
            }
            let row = &mut masked[j * nx..];
            for i in i0..=i1 {
                let dx = p.x - (origin[0] + i as f64 * cell);
                if dx * dx + dy2 <= r2 {
                    row[i] = true;
                }
            }
        }
    }
    let mut values = vec![[0.0; 2]; nx * ny];
    let mut short_values = (length > SHORT_RANGE_LENGTH).then(|| vec![[0.0; 2]; nx * ny]);
    let mut max_mag2: f64 = 0.0;
    let mut short_max_mag2: f64 = 0.0;
    let scale = 3f64.sqrt() * cell / length;
    let short_scale = 3f64.sqrt() * cell / SHORT_RANGE_LENGTH;
    let mut decay_cache = [f64::NAN; 2048];
    decay_cache[0] = 1.0;
    let short_lut = short_range_lut();
    for j in 0..ny {
        let row_off = j * nx;
        for i in 0..nx {
            let k = row_off + i;
            if masked[k] {
                continue;
            }
            let (si, sj) = nearest[k];
            if si == u16::MAX {
                continue;
            }
            let seed = sj as usize * nx + si as usize;
            let [_, sx, sy] = grid[seed];
            if seed == k {
                let v = [sx, sy];
                let m2 = sx * sx + sy * sy;
                max_mag2 = max_mag2.max(m2);
                values[k] = v;
                if let Some(short_values) = &mut short_values {
                    short_max_mag2 = short_max_mag2.max(m2);
                    short_values[k] = v;
                }
            } else {
                let di = i as isize - si as isize;
                let dj = j as isize - sj as isize;
                let d2 = (di * di + dj * dj) as usize;
                let decay = cached_matern(d2, scale, &mut decay_cache);
                let v = [sx * decay, sy * decay];
                max_mag2 = max_mag2.max(v[0] * v[0] + v[1] * v[1]);
                values[k] = v;
                if let Some(short_values) = &mut short_values {
                    let decay = if let Some(&v) = short_lut.get(d2) {
                        v
                    } else {
                        let z = short_scale * (d2 as f64).sqrt();
                        (1.0 + z) * (-z).exp()
                    };
                    let v = [sx * decay, sy * decay];
                    short_max_mag2 = short_max_mag2.max(v[0] * v[0] + v[1] * v[1]);
                    short_values[k] = v;
                }
            }
        }
    }
    let max_magnitude = max_mag2.sqrt();
    let short_max_magnitude = short_max_mag2.sqrt();
    let inv_cell = 1.0 / cell;
    let max_u = nx.saturating_sub(1) as f64;
    let max_v = ny.saturating_sub(1) as f64;
    ResidualCorrection {
        origin,
        inv_cell,
        max_u,
        max_v,
        nx,
        values: values.into(),
        short_range: short_values.map(|values| {
            Arc::new(ResidualCorrection {
                origin,
                inv_cell,
                max_u,
                max_v,
                nx,
                values: values.into(),
                short_range: None,
                length: SHORT_RANGE_LENGTH,
                max_magnitude: short_max_magnitude,
                rows: rows.len(),
                model,
            })
        }),
        length,
        max_magnitude,
        rows: rows.len(),
        model,
    }
}

#[inline]
fn cached_matern(d2: usize, scale: f64, cache: &mut [f64; 2048]) -> f64 {
    if let Some(slot) = cache.get_mut(d2) {
        if slot.is_nan() {
            let z = scale * (d2 as f64).sqrt();
            *slot = (1.0 + z) * (-z).exp();
        }
        *slot
    } else {
        let z = scale * (d2 as f64).sqrt();
        (1.0 + z) * (-z).exp()
    }
}

fn short_range_lut() -> &'static [f64] {
    static LUT: OnceLock<Vec<f64>> = OnceLock::new();
    LUT.get_or_init(|| {
        let scale = 3f64.sqrt() * CELL / SHORT_RANGE_LENGTH;
        (0..4096)
            .map(|d2| {
                let z = scale * (d2 as f64).sqrt();
                (1.0 + z) * (-z).exp()
            })
            .collect()
    })
}

/// Separable Gaussian blur (sd `sigma` cells, truncated at 3 sd) evaluated on the `observed`
/// cells only (every other cell is never read after `nearest_free`).
fn blur_observed(grid: &mut [[f64; 3]], observed: &[bool], nx: usize, ny: usize, sigma: f64) {
    let radius = (3.0 * sigma).ceil() as isize;
    let weights: Vec<f64> = (-radius..=radius)
        .map(|k| (-0.5 * (k as f64 / sigma).powi(2)).exp())
        .collect();
    // Only rows that are observed or within `radius` of an observed row need the horizontal pass.
    let mut row_has_obs = vec![false; ny];
    let mut row_needed = vec![false; ny];
    let mut obs_cells: Vec<(usize, usize)> = Vec::new();
    for j in 0..ny {
        let obs_row = &observed[j * nx..(j + 1) * nx];
        let mut any = false;
        for (i, &o) in obs_row.iter().enumerate() {
            if o {
                obs_cells.push((i, j));
                any = true;
            }
        }
        if any {
            row_has_obs[j] = true;
            let lo = (j as isize - radius).max(0) as usize;
            let hi = (j as isize + radius).min(ny as isize - 1) as usize;
            row_needed[lo..=hi].fill(true);
        }
    }
    let mut horiz = vec![[0.0; 3]; grid.len()];
    for j in 0..ny {
        if !row_needed[j] || !row_has_obs[j] {
            continue;
        }
        let src_row = &grid[j * nx..(j + 1) * nx];
        let dst_row = &mut horiz[j * nx..(j + 1) * nx];
        for i in 0..nx {
            let v = src_row[i];
            if v[0] == 0.0 {
                continue;
            }
            let lo = (i as isize - radius).max(0) as usize;
            let hi = (i as isize + radius).min(nx as isize - 1) as usize;
            let w_off = (lo as isize - (i as isize - radius)) as usize;
            for (idx, dst_i) in (lo..=hi).enumerate() {
                let w = weights[w_off + idx];
                dst_row[dst_i][0] += w * v[0];
                dst_row[dst_i][1] += w * v[1];
                dst_row[dst_i][2] += w * v[2];
            }
        }
    }
    for (i, j) in obs_cells {
        let mut acc = [0.0; 3];
        let lo = (j as isize - radius).max(0) as usize;
        let hi = (j as isize + radius).min(ny as isize - 1) as usize;
        let w_off = (lo as isize - (j as isize - radius)) as usize;
        for (idx, src_j) in (lo..=hi).enumerate() {
            let w = weights[w_off + idx];
            let v = horiz[src_j * nx + i];
            acc[0] += w * v[0];
            acc[1] += w * v[1];
            acc[2] += w * v[2];
        }
        grid[j * nx + i] = acc;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::PlanetMap;
    use crate::protocol::Point;
    use crate::simulation::{ShotObservation, simulate_sampled_path};
    use nalgebra::{DMatrix, DVector};

    #[test]
    fn short_range_alternative_keeps_observed_pull_and_decays_faster() {
        let model = ResidualModel {
            scale: 0.1,
            length: 600.0,
            white: 0.0,
            total_planets: None,
        };
        let rows = [Row {
            center: [100.0, 100.0],
            mean: [0.2, 0.1],
            relative: [1.0; 2],
            length: 600.0,
        }];
        let nominal = spread(&rows, 600.0, &[], model);
        let short = nominal.short_range().unwrap();
        let observed = Vec2::new(100.0, 100.0);
        let away = Vec2::new(250.0, 100.0);
        assert_eq!(short.at(observed), nominal.at(observed));
        let z = 3.0f64.sqrt();
        assert!((short.at(away).x - 0.2 * (1.0 + z) * (-z).exp()).abs() < 1e-12);
        assert!(short.at(away).x < nominal.at(away).x);
        assert!(spread(&rows, 150.0, &[], model).short_range().is_none());
    }

    fn matern(d: f64, sd: f64, length: f64) -> f64 {
        let z = 3f64.sqrt() * d.abs() / length;
        sd * sd * (1.0 + z) * (-z).exp()
    }

    /// The smoother is the exact posterior of the process: the dense Gaussian conditional mean
    /// `K_f (K_f + N)^-1 y` and variance under the Matern-3/2 process and the banded rounding floor, with
    /// missing rows left out of the conditioning; and with a high signal-to-noise ratio it
    /// recovers an injected smooth field.
    #[test]
    fn smoother_is_the_dense_conditional_posterior_and_recovers_a_smooth_field() {
        let n = 60;
        let arc: Vec<f64> = (0..n)
            .map(|t| 4.0 * t as f64 + 0.01 * (t * t) as f64)
            .collect();
        let (sd, length) = (2e-3, 60.0);
        let shape = vec![(sd, length); n];
        let ticks: Vec<f64> = (0..n + 2).map(|k| 1e-10 * (1.0 + (k % 3) as f64)).collect();
        let white: Vec<f64> = (0..n).map(|t| 1e-9 * (1.0 + (t % 5) as f64)).collect();
        let missing: Vec<bool> = (0..n).map(|t| (20..26).contains(&t)).collect();
        let truth: Vec<f64> = arc.iter().map(|s| 3e-3 * (s / 70.0).sin()).collect();
        let mut state = 3u64;
        let mut noise = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((state >> 11) as f64 / (1u64 << 53) as f64 - 0.5) * 1e-4
        };
        let y: Vec<f64> = truth.iter().map(|f| f + noise()).collect();
        let (got, variances) = smooth_posterior(&arc, &shape, &ticks, &white, &missing, &y, true);
        // The variance pass leaves the published mean bit for bit unchanged.
        let (plain, none) = smooth_posterior(&arc, &shape, &ticks, &white, &missing, &y, false);
        assert_eq!(got, plain);
        assert!(none.is_empty());

        let observed: Vec<usize> = (0..n).filter(|t| !missing[*t]).collect();
        let floor = |i: usize, j: usize| {
            let coefs = |r: usize| [(r, 1.0), (r + 1, -2.0), (r + 2, 1.0)];
            let mut c = if i == j { white[i] } else { 0.0 };
            for (ti, ci) in coefs(i) {
                for (tj, cj) in coefs(j) {
                    if ti == tj {
                        c += ci * cj * ticks[ti];
                    }
                }
            }
            c
        };
        let m = observed.len();
        let k_yy = DMatrix::from_fn(m, m, |a, b| {
            let (i, j) = (observed[a], observed[b]);
            matern(arc[i] - arc[j], sd, length) + floor(i, j)
        });
        let k_fy = DMatrix::from_fn(n, m, |i, b| matern(arc[i] - arc[observed[b]], sd, length));
        let y_obs = DVector::from_iterator(m, observed.iter().map(|&t| y[t]));
        let k_yy = k_yy.cholesky().unwrap();
        let expected = &k_fy * k_yy.solve(&y_obs);
        // Posterior variance: diag(K_ff - K_fy K_yy^-1 K_yf).
        let explained = (&k_fy * k_yy.solve(&k_fy.transpose())).diagonal();
        for t in 0..n {
            assert!(
                (got[t] - expected[t]).abs() < 1e-6 * sd,
                "row {t}: {} vs {}",
                got[t],
                expected[t]
            );
            let dense = sd * sd - explained[t];
            assert!(
                (variances[t] - dense).abs() < 1e-6 * sd * sd,
                "row {t}: variance {} vs {dense}",
                variances[t]
            );
        }
        // Observed rows are known far better than the prior; the gap of missing rows less so.
        assert!(variances[10] < 0.05 * sd * sd);
        assert!(variances[23] > 2.0 * variances[10]);
        let worst = (0..n)
            .map(|t| (got[t] - truth[t]).abs())
            .fold(0.0, f64::max);
        assert!(worst < 0.1 * 3e-3, "worst error {worst}");
    }

    /// Only rows in cells no earlier path has a row in are smoothed, also when the paths come one
    /// by one.
    #[test]
    fn only_rows_on_new_ground_are_smoothed() {
        use super::super::tests::{shot_in, shot_with_contact};
        let flat = PlanetMap { planets: vec![] };
        // Along a line, the same line again, and a line across it.
        let shots: Vec<Shot> = [
            ((300.0, 500.0), 0.0),
            ((300.0, 500.0), 0.0),
            ((905.0, 800.0), 90.0),
        ]
        .map(|(start, angle)| shot_with_contact(&shot_in(&flat, start, angle, 10.0), &[]))
        .into();
        let rows = |k: usize| shots[k].path.as_ref().unwrap().row_count();
        let whole = NewGround::of(&shots);
        assert_eq!(whole.sections[0], (0, 0..rows(0)));
        let across: Vec<_> = whole.sections[1..].iter().collect();
        assert!(across.iter().all(|(shot, _)| *shot == 2));
        assert_eq!(across.len(), 2, "{across:?}");
        assert!(across[0].1.end < across[1].1.start);
        assert_eq!((across[0].1.start, across[1].1.end), (0, rows(2)));
        let mut grown = NewGround::new();
        for n in 1..=shots.len() {
            grown.cover(&shots[..n]);
        }
        assert_eq!(grown.sections, whole.sections);
    }

    fn rows_on_line(mean: [f64; 2]) -> Vec<Row> {
        (0..200)
            .map(|i| Row {
                center: [400.0 + 5.0 * i as f64, 500.0],
                mean,
                relative: [1.0; 2],
                length: 200.0,
            })
            .collect()
    }

    /// The correction equals the row values on the observed rows, decays with the Matern-3/2
    /// correlation of the distance at the process length, and is zero inside a planet disk.
    #[test]
    fn correction_is_strongest_on_observed_rows_and_decays_with_distance() {
        let model = ResidualModel {
            scale: 1.0,
            length: 600.0,
            white: 0.0,
            total_planets: Some(24),
        };
        let planet = Planet {
            x: 895.0,
            y: 805.0,
            radius: 30.0,
            mass: 1000.0,
        };
        let c = spread(
            &rows_on_line([1e-2, -5e-3]),
            200.0,
            &[planet.clone()],
            model,
        );
        let on = c.at(Vec2::new(700.0, 500.0));
        assert!(
            (on.x - 1e-2).abs() < 1e-4 && (on.y + 5e-3).abs() < 1e-4,
            "{on:?}"
        );
        let mut previous = on.x;
        for d in [50.0, 100.0, 200.0, 400.0] {
            let v = c.at(Vec2::new(700.0, 500.0 + d)).x;
            let z = 3f64.sqrt() * d / 200.0;
            let expected = 1e-2 * (1.0 + z) * (-z).exp();
            assert!(v < previous, "not decaying at {d}");
            assert!((v - expected).abs() < 0.15 * 1e-2, "{d}: {v} vs {expected}");
            previous = v;
        }
        assert!(c.at(Vec2::new(700.0, 1500.0)).x.abs() < 1e-2 * 0.01);
        let inside = c.at(Vec2::new(planet.x + 10.0, planet.y));
        assert_eq!((inside.x, inside.y), (0.0, 0.0));
        // Centre and padded radius are grid-aligned. Include both tangencies,
        // leave the bounding-box corner and the following scanline unmasked.
        let sample = |i: f64, j: f64| c.at(Vec2::new(planet.x + i * CELL, planet.y + j * CELL)).x;
        assert_eq!(sample(3.0, 0.0), 0.0);
        assert_eq!(sample(0.0, 3.0), 0.0);
        assert!(sample(3.0, 3.0) > 0.0);
        assert!(sample(0.0, 4.0) > 0.0);
    }

    /// A path past a planet the map lacks: the correction on the path points along the missing
    /// planet's field, and is skipped (no compute) under a negligible model-error scale.
    #[test]
    fn missing_planet_gives_a_correction_toward_it_and_a_small_scale_gates_it() {
        let truth = PlanetMap {
            planets: vec![Planet {
                x: 800.0,
                y: 650.0,
                radius: 25.0,
                mass: 0.1 * 25f64.powi(3),
            }],
        };
        let shot = ShotObservation {
            player_id: 1,
            angle_degrees: 0.0,
            velocity: 6.0,
            points: vec![Point { x: 300.0, y: 500.0 }],
        };
        let points = simulate_sampled_path(&truth, &shot, WorldParameters::default(), 150).unwrap();
        let observed = ShotObservation { points, ..shot };
        let empty = PlanetMap { planets: vec![] };
        let model = ResidualModel {
            scale: 0.5,
            length: 600.0,
            white: 1e-6,
            total_planets: Some(24),
        };
        let (_, built) =
            crate::estimator::residual_correction(&empty, &[observed.clone()], Some(model));
        let correction = built.unwrap();
        let p = Vec2::new(
            f64::from(observed.points[60].x),
            f64::from(observed.points[60].y),
        );
        let field = truth.acceleration(p).unwrap();
        let got = correction.at(p);
        let cosine =
            (got.x * field.x + got.y * field.y) / (got.x.hypot(got.y) * field.x.hypot(field.y));
        assert!(cosine > 0.9, "cosine {cosine}: {got:?} vs {field:?}");
        let small = ResidualModel {
            scale: 1e-6,
            ..model
        };
        // The targeting simulation on the empty map with the correction follows the observed
        // path much more closely than without it.
        let error = |correction: Option<&ResidualCorrection>| {
            let path = crate::simulation::simulate_corrected_targeting_shot(
                &empty,
                correction,
                &observed,
                WorldParameters::default(),
                120,
                &[],
                0.0,
            )
            .unwrap();
            let (a, b) = (&path.points[119], &observed.points[119]);
            f64::from(a.x - b.x).hypot(f64::from(a.y - b.y))
        };
        let (plain, corrected) = (error(None), error(Some(&correction)));
        assert!(corrected < 0.2 * plain, "{corrected} vs {plain}");
        let (_, built) = crate::estimator::residual_correction(&empty, &[observed], Some(small));
        assert_eq!(built.unwrap_err(), ResidualGate::ScaleBelowThreshold);
    }

    /// The posterior sd (P5b) is small on an observed path, grows with the distance from it and
    /// approaches the prior far away; building it leaves the correction unchanged.
    #[test]
    fn posterior_sd_shrinks_on_observed_rows_and_relaxes_to_the_prior() {
        let truth = PlanetMap {
            planets: vec![Planet {
                x: 800.0,
                y: 650.0,
                radius: 25.0,
                mass: 0.1 * 25f64.powi(3),
            }],
        };
        let shot = ShotObservation {
            player_id: 1,
            angle_degrees: 0.0,
            velocity: 6.0,
            points: vec![Point { x: 300.0, y: 500.0 }],
        };
        let points = simulate_sampled_path(&truth, &shot, WorldParameters::default(), 150).unwrap();
        let observed = ShotObservation { points, ..shot };
        let empty = PlanetMap { planets: vec![] };
        let model = ResidualModel {
            scale: 0.5,
            length: 600.0,
            white: 1e-6,
            total_planets: Some(24),
        };
        let observations = [observed.clone()];
        let (_, before) = crate::estimator::residual_correction(&empty, &observations, Some(model));
        let posterior = crate::estimator::residual_posterior(&empty, &observations, model);
        let (_, after) = crate::estimator::residual_correction(&empty, &observations, Some(model));
        let (before, after) = (before.unwrap(), after.unwrap());
        let on = Vec2::new(
            f64::from(observed.points[60].x),
            f64::from(observed.points[60].y),
        );
        assert_eq!(before.at(on), after.at(on));
        assert!(posterior.rows > 0);
        let relative = |p: Vec2| {
            let u = posterior.relative_at(p);
            u.x.max(u.y)
        };
        assert!(
            relative(on) < 0.1,
            "on the path: {:?}",
            posterior.relative_at(on)
        );
        let mut previous = relative(on);
        for d in [30.0, 100.0, 300.0, 1000.0] {
            let away = Vec2::new(on.x, on.y - d);
            let u = relative(away);
            assert!(u > previous, "not growing at {d}: {u} after {previous}");
            previous = u;
        }
        // Far away it follows the nearest-row conditioning at the process length.
        let far = Vec2::new(on.x, on.y - 1000.0);
        let z = 3f64.sqrt() * 1000.0 / posterior.length;
        let rho = (1.0 + z) * (-z).exp();
        assert!(
            (previous - (1.0 - rho * rho)).abs() < 0.1,
            "far away: {previous}, rho {rho}"
        );
        let sd = posterior.sd_at(far);
        let prior = posterior.prior_at(far).0;
        assert!(
            sd.x <= prior && sd.x >= 0.9 * prior * previous.sqrt(),
            "{sd:?} vs prior {prior}"
        );
        assert!(posterior.sd_at(on).x < 0.35 * posterior.prior_at(on).0);
    }

    /// The estimator publishes the correction with its belief: the model scalars always, and
    /// either the correction or the reason it is absent.
    #[test]
    fn the_estimator_publishes_the_correction_or_its_reason() {
        let truth = PlanetMap {
            planets: vec![Planet {
                x: 800.0,
                y: 650.0,
                radius: 25.0,
                mass: 0.1 * 25f64.powi(3),
            }],
        };
        let shot = ShotObservation {
            player_id: 1,
            angle_degrees: 0.0,
            velocity: 6.0,
            points: vec![Point { x: 300.0, y: 500.0 }],
        };
        let points = simulate_sampled_path(&truth, &shot, WorldParameters::default(), 150).unwrap();
        let mut estimator = crate::estimator::Estimator::default();
        let cancelled = std::sync::atomic::AtomicBool::new(false);
        let event = crate::protocol::ServerEvent::ShotFin {
            player_id: 1,
            angle: 0.0,
            velocity: 6.0,
            points,
        };
        let belief = estimator.observe(&event, &cancelled).unwrap();
        assert!(belief.residual_model.is_some());
        assert_eq!(
            belief.residual_correction.is_some(),
            belief.residual_correction_unavailable_reason.is_none()
        );
        assert_ne!(
            belief.residual_correction_unavailable_reason,
            Some(ResidualGate::NotComputed)
        );
    }

    /// An estimator-free belief records the correction as not computed, never as zero.
    #[test]
    fn a_belief_without_estimator_records_the_correction_as_not_computed() {
        let belief = crate::strategy::MapBelief::new(PlanetMap { planets: vec![] }, None);
        assert_eq!(belief.residual_correction_at(Vec2::new(1.0, 1.0)), None);
        let json = belief.diagnostic_json();
        assert_eq!(
            json["residual_correction_unavailable_reason"],
            "not_computed"
        );
        assert!(json["residual_correction"].is_null());
        assert!(json["residual_model"].is_null());
    }
}
