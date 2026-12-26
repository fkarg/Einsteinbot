//! The likelihood's noise model (P13): the exact measurement floor of each row (f32 rounding of
//! the ticks, whose rows share ticks, plus the white interpolation variance; `window.rs`) plus a
//! model-error process for the field of the planets not found yet.
//!
//! Model error: per path and axis a Matern-3/2 process in arc length along the row centres. Its
//! shape follows the field of unseen planets (Campbell's theorem: the variance of a Poisson field
//! of point masses grows as `1 / d^2`, `d` the distance to where they can be, and its correlation
//! length as `d`): at a row centre `c`, sd `scale * 100 / d_U(c)` and length
//! `length * d_U(c) / 100`, where `d_U` is the distance to the admissible region `U` of unseen
//! planet centres (`Admissible`), clamped below at `MIN_DISTANCE`. The two scalars are estimated
//! by type-II maximum a posteriori on prequential residuals (`Series`, `estimate`): each new
//! path's raw residuals against the maintained map before that path's refit, the last `WINDOW` of
//! them, with a weak log-normal hyperprior centred on `ModelError::PRIOR`. Validated by
//! `diagnose_matern_model_error` (`docs/estimator-experiments.md`, P13).
//!
//! The floor and the process are one linear-Gaussian state-space model per path and axis (state
//! `[f, f', n_r, n_r+1, n_r+2]`: the process, its slope and the rounding noise of the row's three
//! ticks), so the Kalman innovations whiten residuals and Jacobian columns exactly, with gains
//! that do not depend on the data (`Gains`). With the process off this is the exact Cholesky
//! whitening of the banded floor. A thinned path's floor is its rows' marginal (white) variance.
//!
//! The noise is frozen within an operation (`Noise`): a slice, a local refit, a polish or an audit
//! comparison computes it once from the maintained map and the paths, and every map it compares
//! uses the same noise, so evidence differences need no log-determinant.
use super::Shot;
use super::window::PathData;
use crate::protocol::Planet;
use crate::simulation::WorldParameters;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

/// Prior (and starting) model-error scalars; `diagnose_matern_model_error` estimated
/// `scale` 0.056-0.10 and `length` 500-900, and the Campbell prior for 4 unseen planets gives
/// `scale` about 0.064.
const PRIOR_SCALE: f64 = 0.07;
const PRIOR_LENGTH: f64 = 600.0;
/// Standard deviation of the log-normal hyperprior of each scalar (weak: a factor e).
const HYPERPRIOR_LOG_SD: f64 = 1.0;
/// Prior of the white excess sd: log-normal around 1e-6 (log-sd 2), far below the f32 floor of a
/// row (about 3e-5 at coordinates near 1000), so exact captures are unaffected.
const PRIOR_WHITE: f64 = 1e-6;
const WHITE_LOG_SD: f64 = 2.0;
/// Prequential series the estimate uses (the most recent paths).
pub(super) const WINDOW: usize = 8;
/// `d_U` below this is clamped (planet radii are at least 20).
const MIN_DISTANCE: f64 = 20.0;
/// Raster of candidate centres: spacing, first node, and the clearance from the battlefield edge,
/// from the surface of a found planet and from an observed tick.
const SPACING: f64 = 10.0;
const ORIGIN: f64 = 25.0;
const CLEARANCE: f64 = 20.0;

/// The model-error scalars: row sd `scale * 100 / d_U`, length `length * d_U / 100`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ModelError {
    pub scale: f64,
    pub length: f64,
    /// Sd of a white excess noise added to every row on both axes (for position noise beyond the
    /// f32 rounding, which exact captures do not have).
    pub white: f64,
}

impl ModelError {
    pub const PRIOR: ModelError = ModelError {
        scale: PRIOR_SCALE,
        length: PRIOR_LENGTH,
        white: PRIOR_WHITE,
    };
    /// The `Settings::correlated_errors = false` ablation: the same process with a length
    /// far below the row spacing, so its errors are independent from row to row.
    pub const INDEPENDENT: ModelError = ModelError {
        length: 0.01,
        ..Self::PRIOR
    };
    /// (sd, length) of the process at distance `d` from `U` (infinite without a `U`: no process).
    fn shape(&self, d: f64) -> (f64, f64) {
        let d = d.max(MIN_DISTANCE);
        (self.scale * 100.0 / d, self.length * d / 100.0)
    }
}

/// The raster of candidate centres with the battlefield inside `CLEARANCE` free and every
/// observed tick's `CLEARANCE` disk stamped out. Ticks only accumulate within a map epoch, so the
/// estimator extends one mask path by path (`cover`) instead of stamping every tick of every path
/// for each operation; stamping is order-independent, so the result is the same.
#[derive(Clone, Debug)]
pub(super) struct TickMask {
    nx: usize,
    ny: usize,
    /// Raster nodes before the first battlefield node, per axis.
    offset: [usize; 2],
    free: Vec<bool>,
    /// Paths whose ticks are stamped (the first ones of the slice given to `cover`).
    paths: usize,
}

impl TickMask {
    pub fn new(world: WorldParameters) -> Self {
        // Battlefield nodes `ORIGIN + SPACING * k` below `extent - CLEARANCE`, plus the margin.
        let count =
            |extent: f64| ((extent - CLEARANCE - ORIGIN) / SPACING).ceil().max(0.0) as usize;
        let inside = [
            count(world.battlefield_width),
            count(world.battlefield_height),
        ];
        let pad = ((world.margin + ORIGIN) / SPACING).ceil() as usize;
        let (nx, ny) = (inside[0] + 2 * pad, inside[1] + 2 * pad);
        let mut free = vec![false; nx * ny];
        for j in pad..pad + inside[1] {
            free[j * nx + pad..j * nx + pad + inside[0]].fill(true);
        }
        Self {
            nx,
            ny,
            offset: [pad, pad],
            free,
            paths: 0,
        }
    }

    /// The mask of the ticks of the paths `shots`.
    pub fn of(shots: &[Shot]) -> Self {
        let mut mask = Self::new(WorldParameters::default());
        mask.cover(shots);
        mask
    }

    /// Make the mask that of the paths `shots`: stamp the ticks of the paths not stamped yet (a
    /// mask that already covers more paths than `shots` is rebuilt).
    pub fn cover(&mut self, shots: &[Shot]) {
        if self.paths > shots.len() {
            *self = Self::of(shots);
            return;
        }
        for path in shots[self.paths..]
            .iter()
            .filter_map(|shot| shot.path.as_ref())
        {
            for t in &path.ticks {
                stamp(
                    &mut self.free,
                    self.nx,
                    self.ny,
                    self.offset,
                    t[0],
                    t[1],
                    CLEARANCE,
                );
            }
        }
        self.paths = shots.len();
    }

    /// Number of paths stamped into this mask.
    pub fn paths(&self) -> usize {
        self.paths
    }

    #[cfg(test)]
    fn stamp_ticks<'a>(&mut self, ticks: impl Iterator<Item = &'a [f64; 2]>) {
        for t in ticks {
            stamp(
                &mut self.free,
                self.nx,
                self.ny,
                self.offset,
                t[0],
                t[1],
                CLEARANCE,
            );
        }
    }
}

/// Mark the raster nodes within `radius` of `(x, y)` as not free.
fn stamp(free: &mut [bool], nx: usize, ny: usize, offset: [usize; 2], x: f64, y: f64, radius: f64) {
    let position = |k: usize, axis: usize| ORIGIN + SPACING * (k as f64 - offset[axis] as f64);
    let range = |c: f64, axis: usize, n: usize| {
        let node = |v: f64| (v - ORIGIN) / SPACING + offset[axis] as f64;
        let lo = node(c - radius).ceil().clamp(0.0, n as f64) as usize;
        let hi = (node(c + radius).floor() + 1.0).clamp(0.0, n as f64) as usize;
        (lo, hi)
    };
    let ((i0, i1), (j0, j1)) = (range(x, 0, nx), range(y, 1, ny));
    let r2 = radius * radius;
    for j in j0..j1 {
        let dy = position(j, 1) - y;
        let dy2 = dy * dy;
        for i in i0..i1 {
            let dx = position(i, 0) - x;
            if dx * dx + dy2 <= r2 {
                free[j * nx + i] = false;
            }
        }
    }
}

/// The admissible region `U` of unseen planet centres on a `SPACING` raster: inside the
/// battlefield by `CLEARANCE`, farther than `radius + CLEARANCE` from every found planet and
/// farther than `CLEARANCE` from every observed tick (`TickMask`). Distances come from an exact
/// Euclidean distance transform with nearest-node tracking.
#[derive(Clone, Debug)]
pub(super) struct Admissible {
    nx: usize,
    ny: usize,
    /// Raster nodes before the first battlefield node, per axis.
    offset: [usize; 2],
    /// Per raster node, the nearest admissible node (`u32::MAX`: none at all).
    nearest: Vec<u32>,
    /// Area of the admissible region (admissible nodes times the node area).
    pub area: f64,
}

impl Admissible {
    pub fn new(planets: &[Planet], mask: &TickMask) -> Self {
        let (nx, ny, offset) = (mask.nx, mask.ny, mask.offset);
        let mut free = mask.free.clone();
        for p in planets {
            stamp(&mut free, nx, ny, offset, p.x, p.y, p.radius + CLEARANCE);
        }
        Self {
            nx,
            ny,
            offset,
            nearest: nearest_free(&free, nx, ny),
            area: free.iter().filter(|f| **f).count() as f64 * SPACING * SPACING,
        }
    }

    fn node(&self, index: u32) -> [f64; 2] {
        let index = index as usize;
        [
            ORIGIN + SPACING * ((index % self.nx) as f64 - self.offset[0] as f64),
            ORIGIN + SPACING * ((index / self.nx) as f64 - self.offset[1] as f64),
        ]
    }

    /// Distance from `p` to the nearest admissible node (infinite when `U` is empty): the nearest
    /// of the nearest nodes of the raster nodes around `p`.
    pub fn distance(&self, p: [f64; 2]) -> f64 {
        let index = |c: f64, axis: usize, n: usize| {
            ((c - ORIGIN) / SPACING + self.offset[axis] as f64)
                .round()
                .clamp(0.0, (n - 1) as f64) as usize
        };
        let (i, j) = (index(p[0], 0, self.nx), index(p[1], 1, self.ny));
        let mut best_sq = f64::INFINITY;
        let mut last = u32::MAX;
        for jj in j.saturating_sub(1)..(j + 2).min(self.ny) {
            let row = &self.nearest[jj * self.nx..];
            for ii in i.saturating_sub(1)..(i + 2).min(self.nx) {
                let nearest = row[ii];
                if nearest != u32::MAX && nearest != last {
                    last = nearest;
                    let q = self.node(nearest);
                    let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
                    best_sq = best_sq.min(dx * dx + dy * dy);
                }
            }
        }
        best_sq.sqrt()
    }
}

/// Exact Euclidean nearest-`true` transform of a raster (Felzenszwalb and Huttenlocher's two
/// passes, with the nearest node tracked): the index of the nearest free node per node.
pub(super) fn nearest_free(free: &[bool], nx: usize, ny: usize) -> Vec<u32> {
    let (free_rows, col_t) = nearest_free_pass1_transposed(free, nx, ny);
    let mut nearest = vec![u32::MAX; nx * ny];
    if free_rows.is_empty() {
        return nearest;
    }
    let n_free = free_rows.len();
    let mut hull_q: Vec<usize> = Vec::with_capacity(n_free);
    let mut hull_val: Vec<f64> = Vec::with_capacity(n_free);
    let mut hull_col: Vec<u16> = Vec::with_capacity(n_free);
    let mut start: Vec<f64> = Vec::with_capacity(n_free + 1);
    for i in 0..nx {
        build_envelope(
            i,
            &free_rows,
            &col_t[i * n_free..(i + 1) * n_free],
            &mut hull_q,
            &mut hull_val,
            &mut hull_col,
            &mut start,
        );
        let mut k = 0;
        let len = hull_q.len();
        for j in 0..ny {
            let fj = j as f64;
            while k + 1 < len && start[k + 1] < fj {
                k += 1;
            }
            nearest[j * nx + i] = (hull_q[k] * nx + hull_col[k] as usize) as u32;
        }
    }
    nearest
}

/// Exact Euclidean nearest-`true` transform returning `(nearest_i, nearest_j)` coordinates
/// (`(u16::MAX, u16::MAX)` when none exist) over the sub-rectangle `i0..i1`, `j0..j1` (row-major).
pub(super) fn nearest_free_rect_xy(
    free: &[bool],
    nx: usize,
    ny: usize,
    i0: usize,
    i1: usize,
    j0: usize,
    j1: usize,
) -> Vec<(u16, u16)> {
    let w = i1 - i0;
    let h = j1 - j0;
    let (free_rows, col_t) = nearest_free_pass1_transposed_range(free, nx, ny, i0, i1);
    let mut nearest = vec![(u16::MAX, u16::MAX); w * h];
    if free_rows.is_empty() {
        return nearest;
    }
    let n_free = free_rows.len();
    let mut hull_q: Vec<usize> = Vec::with_capacity(n_free);
    let mut hull_val: Vec<f64> = Vec::with_capacity(n_free);
    let mut hull_col: Vec<u16> = Vec::with_capacity(n_free);
    let mut start: Vec<f64> = Vec::with_capacity(n_free + 1);
    for local_i in 0..w {
        let i = i0 + local_i;
        build_envelope(
            i,
            &free_rows,
            &col_t[local_i * n_free..(local_i + 1) * n_free],
            &mut hull_q,
            &mut hull_val,
            &mut hull_col,
            &mut start,
        );
        let mut k = 0;
        let len = hull_q.len();
        for local_j in 0..h {
            let fj = (j0 + local_j) as f64;
            while k + 1 < len && start[k + 1] < fj {
                k += 1;
            }
            nearest[local_j * w + local_i] = (hull_col[k], hull_q[k] as u16);
        }
    }
    nearest
}

fn nearest_free_pass1_transposed(free: &[bool], nx: usize, ny: usize) -> (Vec<usize>, Vec<u16>) {
    nearest_free_pass1_transposed_range(free, nx, ny, 0, nx)
}

fn nearest_free_pass1_transposed_range(
    free: &[bool],
    nx: usize,
    ny: usize,
    i0: usize,
    i1: usize,
) -> (Vec<usize>, Vec<u16>) {
    debug_assert!(nx < u16::MAX as usize && ny < u16::MAX as usize);
    const NONE: u16 = u16::MAX;
    let mut free_rows: Vec<usize> = Vec::with_capacity(ny);
    let mut column: Vec<u16> = Vec::with_capacity(ny * (i1 - i0));
    let mut row_buf = vec![NONE; nx];
    for j in 0..ny {
        let cells = &free[j * nx..(j + 1) * nx];
        if !cells.contains(&true) {
            continue;
        }
        free_rows.push(j);
        let mut last = NONE;
        for i in 0..nx {
            if cells[i] {
                last = i as u16;
            }
            row_buf[i] = last;
        }
        let mut next = NONE;
        for i in (0..nx).rev() {
            if cells[i] {
                next = i as u16;
            }
            if next != NONE
                && (row_buf[i] == NONE || (next as usize) - i < i - (row_buf[i] as usize))
            {
                row_buf[i] = next;
            }
        }
        column.extend_from_slice(&row_buf[i0..i1]);
    }
    // Transpose (n_free x w) -> (w x n_free) so Pass 2 reads sequentially in L1 cache.
    let n_free = free_rows.len();
    let w = i1 - i0;
    let mut col_t = vec![NONE; w * n_free];
    for r in 0..n_free {
        let src = &column[r * w..(r + 1) * w];
        for c in 0..w {
            col_t[c * n_free + r] = src[c];
        }
    }
    (free_rows, col_t)
}

#[inline]
fn build_envelope(
    i: usize,
    free_rows: &[usize],
    cols: &[u16],
    hull_q: &mut Vec<usize>,
    hull_val: &mut Vec<f64>,
    hull_col: &mut Vec<u16>,
    start: &mut Vec<f64>,
) {
    let fi = i as f64;
    hull_q.clear();
    hull_val.clear();
    hull_col.clear();
    start.clear();
    for (&q, &col) in free_rows.iter().zip(cols) {
        let dx = col as f64 - fi;
        let vq = dx * dx + (q * q) as f64;
        loop {
            let Some(&r) = hull_q.last() else {
                hull_q.push(q);
                hull_val.push(vq);
                hull_col.push(col);
                start.push(f64::NEG_INFINITY);
                break;
            };
            let vr = *hull_val.last().expect("one per hull entry");
            let s = (vq - vr) / (2.0 * (q - r) as f64);
            if s <= *start.last().expect("one per hull entry") {
                hull_q.pop();
                hull_val.pop();
                hull_col.pop();
                start.pop();
            } else {
                hull_q.push(q);
                hull_val.push(vq);
                hull_col.push(col);
                start.push(s);
                break;
            }
        }
    }
}

/// Prior on the total planet count when it is not known: a discrete Gaussian on
/// `1..=PRIOR_PLANETS_MAX` (the server's range) centred on the server default 24 with sd 4. A
/// broad choice, not calibrated: live servers may be configured with any count.
const PRIOR_PLANETS_CENTRE: f64 = 24.0;
const PRIOR_PLANETS_SD: f64 = 4.0;
const PRIOR_PLANETS_MAX: usize = 64;
/// Unseen planets are never fewer than this (a complete map keeps a small allowance for wrong or
/// missing planets).
const MIN_UNSEEN: f64 = 0.5;

/// The most probable total planet count with `found` planets: the known `total`, else the mode
/// of the prior given `N >= found`.
pub(super) fn likely_total(found: usize, total: Option<usize>) -> usize {
    total.unwrap_or_else(|| {
        found
            .max(PRIOR_PLANETS_CENTRE as usize)
            .min(PRIOR_PLANETS_MAX)
    })
}

/// Expected number of unseen planets of a map with `found` planets. With a known `total`,
/// `total - found`; otherwise the prior mean of `N - found` given `N >= found` (the map's planets
/// are a lower bound on the count). Never below `MIN_UNSEEN`.
pub(super) fn unseen(found: usize, total: Option<usize>) -> f64 {
    let expected = match total {
        Some(total) => total.saturating_sub(found) as f64,
        None => {
            let (mut weight, mut excess) = (0.0, 0.0);
            for n in found.max(1)..=PRIOR_PLANETS_MAX {
                let w =
                    (-0.5 * ((n as f64 - PRIOR_PLANETS_CENTRE) / PRIOR_PLANETS_SD).powi(2)).exp();
                weight += w;
                excess += w * (n - found) as f64;
            }
            if weight > 0.0 { excess / weight } else { 0.0 }
        }
    };
    expected.max(MIN_UNSEEN)
}

/// The noise of one operation: the model-error scalars, the admissible region they are shaped by,
/// and the near cutoff `rho0`.
///
/// The process stands for the distant unseen planets only: with `N_u` unseen planets spread over
/// the admissible area `|U|`, the nearest one is typically `rho0 = sqrt(|U| / (pi N_u))` away, and
/// a single planet nearer than that is a localized signature for a birth to explain, not
/// background. So the distance in both the scale (`1 / d`) and the length (`d`) is
/// `max(d_U, rho0)`. Computed from the maintained map and frozen per operation.
#[derive(Clone, Debug)]
pub(super) struct Noise {
    pub model: ModelError,
    pub admissible: Arc<Admissible>,
    /// The known total planet count (`None`: the prior).
    pub total: Option<usize>,
    pub rho0: f64,
}

impl Noise {
    /// The noise for the map `planets` (the maintained one) and the paths `shots`; `total` is the
    /// known planet count (`None`: the prior).
    pub fn new(
        model: ModelError,
        planets: &[Planet],
        shots: &[Shot],
        total: Option<usize>,
    ) -> Self {
        Self::with_mask(model, planets, &TickMask::of(shots), total)
    }

    /// As `new`, with the paths' ticks already stamped in `mask`.
    pub fn with_mask(
        model: ModelError,
        planets: &[Planet],
        mask: &TickMask,
        total: Option<usize>,
    ) -> Self {
        let admissible = Arc::new(Admissible::new(planets, mask));
        Self::with_admissible(model, admissible, planets.len(), total)
    }

    /// As `with_mask`, reusing a cached `Admissible` region.
    pub fn with_admissible(
        model: ModelError,
        admissible: Arc<Admissible>,
        found: usize,
        total: Option<usize>,
    ) -> Self {
        let unseen = unseen(found, total);
        // An empty `U` (every candidate centre excluded) gives `rho0 = 0` and an infinite distance
        // everywhere: no process (sd 0, infinite length), so the gains carry the floor alone.
        let rho0 = (admissible.area / (std::f64::consts::PI * unseen)).sqrt();
        Self {
            model,
            admissible,
            total,
            rho0,
        }
    }

    /// Distance used for the process at `p`: to `U`, but at least `rho0`.
    pub fn distance(&self, p: [f64; 2]) -> f64 {
        self.admissible.distance(p).max(self.rho0)
    }

    /// (sd, length) of the process at `p`.
    pub fn shape(&self, p: [f64; 2]) -> (f64, f64) {
        self.model.shape(self.distance(p))
    }
}

/// `shots` with `noise` applied to every path.
pub(super) fn with_noise(shots: &[Shot], noise: &Noise) -> Vec<Shot> {
    let mut out = shots.to_vec();
    apply(&mut out, noise);
    out
}

pub(super) fn apply(shots: &mut [Shot], noise: &Noise) {
    for path in shots.iter_mut().filter_map(|shot| shot.path.as_mut()) {
        path.set_noise(noise);
    }
}

/// The measurement floor of a path's rows on both axes.
#[derive(Clone, Debug)]
pub(super) struct Floor {
    /// Rounding variance of every tick per axis; `None` for a thinned path, whose rows are
    /// treated as independent.
    pub ticks: Option<[Vec<f64>; 2]>,
    /// White variance per row and axis: the interpolation variance (full path) or the whole
    /// marginal floor variance (thinned path).
    pub white: [Vec<f64>; 2],
    /// Arc length along the path at each row centre.
    pub arc: Vec<f64>,
}

impl Floor {
    /// Marginal floor variance of row `r` on `axis`.
    pub fn marginal(&self, axis: usize, r: usize) -> f64 {
        self.white[axis][r]
            + self.ticks.as_ref().map_or(0.0, |v| {
                let v = &v[axis];
                v[r] + 4.0 * v[r + 1] + v[r + 2]
            })
    }
}

/// Per-row gains: 5-state `[f, f', n_r, n_r+1, n_r+2]` for full paths (correlated tick rounding),
/// or 2-state `[f, f']` for thinned paths (`floor.ticks.is_none()`, states 2..5 identically 0).
#[derive(Clone, Debug)]
enum GainRows {
    Full(Vec<[f64; 5]>),
    Thinned(Vec<[f64; 2]>),
}

impl Default for GainRows {
    fn default() -> Self {
        Self::Thinned(Vec::new())
    }
}

/// Kalman whitening of one axis of one path under a fixed noise: per row the transition of the
/// process state `(f, f')` from the previous row, the gain and the innovation's inverse sd.
#[derive(Clone, Debug, Default)]
pub(super) struct Gains {
    transition: Vec<[f64; 4]>,
    gain: GainRows,
    inverse_sd: Vec<f64>,
    /// `sum ln S_t` of the innovation variances.
    #[cfg_attr(not(test), allow(dead_code))]
    pub log_det: f64,
}

/// Axis-independent process step for row `t`: stationary variance `[var_f, var_f']`, transition
/// matrix `F * ratio` (row-major 2x2), and symmetric process noise `[q00, q01, q11]`.
struct ProcessStep {
    stationary: [f64; 2],
    transition: [f64; 4],
    q: [f64; 3],
}

#[inline]
fn process_step(t: usize, arc: &[f64], shape_t: (f64, f64), previous_sd: f64) -> ProcessStep {
    let (sd, length) = shape_t;
    if sd == 0.0 {
        return ProcessStep {
            stationary: [0.0, 0.0],
            transition: [0.0; 4],
            q: [0.0; 3],
        };
    }
    let lambda = 3f64.sqrt() / length;
    let stationary = [sd * sd, lambda * lambda * sd * sd];
    if t == 0 {
        return ProcessStep {
            stationary,
            transition: [0.0; 4],
            q: [0.0; 3],
        };
    }
    let ratio = if previous_sd > 0.0 {
        sd / previous_sd
    } else {
        0.0
    };
    let d = arc[t] - arc[t - 1];
    let e = (-lambda * d).exp();
    let f = [
        e * (1.0 + lambda * d),
        e * d,
        -e * lambda * lambda * d,
        e * (1.0 - lambda * d),
    ];
    let transition = f.map(|v| v * ratio);
    let q00 = stationary[0] - (f[0] * f[0] * stationary[0] + f[1] * f[1] * stationary[1]);
    let q01 = -(f[0] * f[2] * stationary[0] + f[1] * f[3] * stationary[1]);
    let q11 = stationary[1] - (f[2] * f[2] * stationary[0] + f[3] * f[3] * stationary[1]);
    ProcessStep {
        stationary,
        transition,
        q: [q00, q01, q11],
    }
}

/// One 5-state Kalman covariance step (full path with correlated tick rounding).
/// Only the upper triangle of `p` (`p[i][j]` for `i <= j`) is maintained and read.
#[inline]
fn step_full(
    t: usize,
    step: &ProcessStep,
    ticks: &[f64],
    white: f64,
    excess: f64,
    is_missing: bool,
    p: &mut [[f64; 5]; 5],
) -> ([f64; 5], f64, f64) {
    if t == 0 {
        p[0][0] = step.stationary[0];
        p[1][1] = step.stationary[1];
        p[2][2] = ticks[0];
        p[3][3] = ticks[1];
        p[4][4] = ticks[2];
    } else {
        // P <- F P F' for the sparse transition: (f, f') by `transition`, the tick noises shift by
        // one (n_r drops out) and a fresh one enters (its variance is added below).
        let [a0, a1, a2, a3] = step.transition;
        let p00 = p[0][0];
        let p01 = p[0][1];
        let p11 = p[1][1];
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
        let q44 = ticks[t + 2];
        p[0] = [q00, q01, q02, q03, 0.0];
        p[1] = [0.0, q11, q12, q13, 0.0];
        p[2] = [0.0, 0.0, q22, q23, 0.0];
        p[3] = [0.0, 0.0, 0.0, q33, 0.0];
        p[4] = [0.0, 0.0, 0.0, 0.0, q44];
    }
    if is_missing {
        return ([0.0; 5], 0.0, 0.0);
    }
    // H = [1, 0, 1, -2, 1]; p[i][4] == 0 for i < 4 before the measurement update.
    let ph = [
        p[0][0] + p[0][2] - 2.0 * p[0][3],
        p[0][1] + p[1][2] - 2.0 * p[1][3],
        p[0][2] + p[2][2] - 2.0 * p[2][3],
        p[0][3] + p[2][3] - 2.0 * p[3][3],
        p[4][4],
    ];
    let s = ph[0] + ph[2] - 2.0 * ph[3] + ph[4] + white + excess;
    let inv_s = s.recip();
    let gain = ph.map(|v| v * inv_s);
    for i in 0..5 {
        let gi = gain[i];
        for j in i..5 {
            p[i][j] -= gi * ph[j];
        }
    }
    (gain, s.sqrt().recip(), s.ln())
}

/// One 2-state Kalman covariance step (thinned path: states 2..5 are identically 0).
/// `p` holds symmetric `[p00, p01, p11]`.
#[inline]
fn step_thinned(
    t: usize,
    step: &ProcessStep,
    white: f64,
    excess: f64,
    is_missing: bool,
    p: &mut [f64; 3],
) -> ([f64; 2], f64, f64) {
    if t == 0 {
        *p = [step.stationary[0], 0.0, step.stationary[1]];
    } else {
        let [a0, a1, a2, a3] = step.transition;
        let [p00, p01, p11] = *p;
        let t00 = a0 * p00 + a1 * p01;
        let t01 = a0 * p01 + a1 * p11;
        let t10 = a2 * p00 + a3 * p01;
        let t11 = a2 * p01 + a3 * p11;
        *p = [
            a0 * t00 + a1 * t01 + step.q[0],
            a0 * t10 + a1 * t11 + step.q[1],
            a2 * t10 + a3 * t11 + step.q[2],
        ];
    }
    if is_missing {
        return ([0.0; 2], 0.0, 0.0);
    }
    let [p00, p01, p11] = *p;
    let s = p00 + white + excess;
    let inv_s = s.recip();
    let g0 = p00 * inv_s;
    let g1 = p01 * inv_s;
    *p = [p00 - g0 * p00, p01 - g0 * p01, p11 - g1 * p01];
    ([g0, g1], s.sqrt().recip(), s.ln())
}

impl Gains {
    /// Gains for both axes of `floor`, sharing `exp(-lambda * d)`, `transition`, and `q`.
    pub fn pair(floor: &Floor, shape: &[(f64, f64)], excess: f64) -> [Self; 2] {
        Self::pair_with_missing(floor, shape, excess, &[])
    }

    fn pair_with_missing(
        floor: &Floor,
        shape: &[(f64, f64)],
        excess: f64,
        missing: &[bool],
    ) -> [Self; 2] {
        let n = floor.arc.len();
        let mut transition = Vec::with_capacity(n);
        let mut inverse_sd = [Vec::with_capacity(n), Vec::with_capacity(n)];
        let mut log_det = [0.0; 2];
        let mut prev_sd = 0.0;
        let gains = if let Some(ticks) = &floor.ticks {
            let mut g = [Vec::with_capacity(n), Vec::with_capacity(n)];
            let mut p = [[[0.0; 5]; 5]; 2];
            for t in 0..n {
                let step = process_step(t, &floor.arc, shape[t], prev_sd);
                prev_sd = shape[t].0;
                transition.push(step.transition);
                let is_missing = missing.get(t).copied().unwrap_or(false);
                for axis in 0..2 {
                    let (gain, inv_sd, ld) = step_full(
                        t,
                        &step,
                        &ticks[axis],
                        floor.white[axis][t],
                        excess,
                        is_missing,
                        &mut p[axis],
                    );
                    g[axis].push(gain);
                    inverse_sd[axis].push(inv_sd);
                    log_det[axis] += ld;
                }
            }
            let [g0, g1] = g;
            [GainRows::Full(g0), GainRows::Full(g1)]
        } else {
            let mut g = [Vec::with_capacity(n), Vec::with_capacity(n)];
            let mut p = [[0.0; 3]; 2];
            for t in 0..n {
                let step = process_step(t, &floor.arc, shape[t], prev_sd);
                prev_sd = shape[t].0;
                transition.push(step.transition);
                let is_missing = missing.get(t).copied().unwrap_or(false);
                for axis in 0..2 {
                    let (gain, inv_sd, ld) = step_thinned(
                        t,
                        &step,
                        floor.white[axis][t],
                        excess,
                        is_missing,
                        &mut p[axis],
                    );
                    g[axis].push(gain);
                    inverse_sd[axis].push(inv_sd);
                    log_det[axis] += ld;
                }
            }
            let [g0, g1] = g;
            [GainRows::Thinned(g0), GainRows::Thinned(g1)]
        };
        let [gain0, gain1] = gains;
        let [inv0, inv1] = inverse_sd;
        let transition1 = transition.clone();
        [
            Gains {
                transition,
                gain: gain0,
                inverse_sd: inv0,
                log_det: log_det[0],
            },
            Gains {
                transition: transition1,
                gain: gain1,
                inverse_sd: inv1,
                log_det: log_det[1],
            },
        ]
    }

    /// Gains of `axis` of `floor` with the process `(sd, length)` per row.
    #[cfg(test)]
    pub fn new(floor: &Floor, axis: usize, shape: &[(f64, f64)], excess: f64) -> Self {
        Self::with_missing(floor, axis, shape, excess, &[])
    }

    /// As `new`, where the rows with `missing[t]` true are not observed (predicted only: their
    /// whitened value is 0 and they add nothing to the log-determinant).
    /// `excess` is a white variance added to every row.
    #[cfg(test)]
    fn with_missing(
        floor: &Floor,
        axis: usize,
        shape: &[(f64, f64)],
        excess: f64,
        missing: &[bool],
    ) -> Self {
        let [g0, g1] = Self::pair_with_missing(floor, shape, excess, missing);
        if axis == 0 { g0 } else { g1 }
    }

    /// Replace `v` (one value per row) by its normalized innovations.
    pub fn whiten(&self, v: &mut [f64]) {
        self.whiten_columns([v]);
    }

    /// Independent columns share the same gains. Advance them together so the CPU
    /// can overlap the otherwise serial filter updates.
    pub fn whiten_columns<const N: usize>(&self, mut columns: [&mut [f64]; N]) {
        let len = columns[0].len();
        if len == 0 {
            return;
        }
        match &self.gain {
            GainRows::Full(gains) => {
                let mut states = [[0.0; 5]; N];
                {
                    let g = &gains[0];
                    let inv_sd = self.inverse_sd[0];
                    for (m, column) in states.iter_mut().zip(&mut columns) {
                        column[0] = whiten_first_full(m, g, inv_sd, column[0]);
                    }
                }
                for t in 1..len {
                    let a = &self.transition[t];
                    let g = &gains[t];
                    let inv_sd = self.inverse_sd[t];
                    for (m, column) in states.iter_mut().zip(&mut columns) {
                        column[t] = whiten_step_full(m, a, g, inv_sd, column[t]);
                    }
                }
            }
            GainRows::Thinned(gains) => {
                let mut states = [[0.0; 2]; N];
                {
                    let g = &gains[0];
                    let inv_sd = self.inverse_sd[0];
                    for (m, column) in states.iter_mut().zip(&mut columns) {
                        column[0] = whiten_first_thinned(m, g, inv_sd, column[0]);
                    }
                }
                for t in 1..len {
                    let a = &self.transition[t];
                    let g = &gains[t];
                    let inv_sd = self.inverse_sd[t];
                    for (m, column) in states.iter_mut().zip(&mut columns) {
                        column[t] = whiten_step_thinned(m, a, g, inv_sd, column[t]);
                    }
                }
            }
        }
    }
}

#[inline]
fn whiten_first_full(m: &mut [f64; 5], gain: &[f64; 5], inverse_sd: f64, raw: f64) -> f64 {
    for i in 0..5 {
        m[i] = gain[i] * raw;
    }
    raw * inverse_sd
}

#[inline]
fn whiten_step_full(
    m: &mut [f64; 5],
    a: &[f64; 4],
    gain: &[f64; 5],
    inverse_sd: f64,
    raw: f64,
) -> f64 {
    let m0 = a[0] * m[0] + a[1] * m[1];
    let m1 = a[2] * m[0] + a[3] * m[1];
    let m2 = m[3];
    let m3 = m[4];
    let innovation = raw - (m0 + m2 - 2.0 * m3);
    m[0] = m0 + gain[0] * innovation;
    m[1] = m1 + gain[1] * innovation;
    m[2] = m2 + gain[2] * innovation;
    m[3] = m3 + gain[3] * innovation;
    m[4] = gain[4] * innovation;
    innovation * inverse_sd
}

#[inline]
fn whiten_first_thinned(m: &mut [f64; 2], gain: &[f64; 2], inverse_sd: f64, raw: f64) -> f64 {
    m[0] = gain[0] * raw;
    m[1] = gain[1] * raw;
    raw * inverse_sd
}

#[inline]
fn whiten_step_thinned(
    m: &mut [f64; 2],
    a: &[f64; 4],
    gain: &[f64; 2],
    inverse_sd: f64,
    raw: f64,
) -> f64 {
    let m0 = a[0] * m[0] + a[1] * m[1];
    let m1 = a[2] * m[0] + a[3] * m[1];
    let innovation = raw - m0;
    m[0] = m0 + gain[0] * innovation;
    m[1] = m1 + gain[1] * innovation;
    innovation * inverse_sd
}

/// One path's prequential residuals: its raw residuals against the maintained map before the
/// path was fitted, with its floor and the distance of each row centre to `U` at that moment.
#[derive(Clone, Debug)]
pub(super) struct Series {
    floor: Floor,
    distance: Vec<f64>,
    raw: [Vec<f64>; 2],
    /// Rows within `CLEARANCE` of a map planet's surface: their residual is dominated by
    /// that planet's parameter error (or by a wrong planet), not by the field of unseen planets,
    /// so the estimate treats them as missing.
    missing: Vec<bool>,
    /// `log_likelihood` by the bits of the model it was evaluated at. A series stays in the
    /// window for several paths, and every estimate's pattern search starts from the prior with
    /// the same steps, so it revisits many models; the cached value is the same computation.
    cache: RefCell<HashMap<[u64; 3], f64>>,
}

impl Series {
    pub fn new(path: &PathData, planets: &[Planet], noise: &Noise) -> Self {
        let rows = path.row_count();
        let mut prediction = [vec![0.0; rows], vec![0.0; rows]];
        for p in planets {
            path.add_planet(p.x, p.y, p.mass, &mut prediction);
        }
        let raw = [0, 1].map(|axis| {
            let mut out = vec![0.0; rows];
            path.raw_residual(axis, 0, &prediction[axis], &mut out);
            out
        });
        let missing = (0..rows)
            .map(|r| {
                let c = path.center(r);
                planets
                    .iter()
                    .any(|p| (p.x - c[0]).hypot(p.y - c[1]) <= p.radius + CLEARANCE)
            })
            .collect();
        Self {
            floor: path.floor().clone(),
            distance: (0..rows).map(|r| noise.distance(path.center(r))).collect(),
            raw,
            missing,
            cache: Default::default(),
        }
    }

    /// Gaussian log-likelihood of the residuals under `model` (without the `2 pi` constant).
    pub fn log_likelihood(&self, model: ModelError) -> f64 {
        let key = [model.scale, model.length, model.white].map(f64::to_bits);
        if let Some(value) = self.cache.borrow().get(&key) {
            return *value;
        }
        let value = self.evaluate_log_likelihood(model);
        self.cache.borrow_mut().insert(key, value);
        value
    }

    /// Accumulate the likelihood as each gain is computed, sharing `exp(-lambda * d)`,
    /// `transition`, and `q` across both axes without allocating temporary vectors.
    fn evaluate_log_likelihood(&self, model: ModelError) -> f64 {
        let n = self.floor.arc.len();
        let excess = model.white * model.white;
        // Match the identity used by the stored innovations' f64 sum.
        let mut sum = [-0.0_f64; 2];
        let mut log_det = [0.0_f64; 2];
        let mut prev_sd = 0.0;
        if let Some(ticks) = &self.floor.ticks {
            let mut p = [[[0.0; 5]; 5]; 2];
            let mut m = [[0.0; 5]; 2];
            for t in 0..n {
                let shape_t = model.shape(self.distance[t]);
                let step = process_step(t, &self.floor.arc, shape_t, prev_sd);
                prev_sd = shape_t.0;
                let is_missing = self.missing.get(t).copied().unwrap_or(false);
                for axis in 0..2 {
                    let (gain, inv_sd, ld) = step_full(
                        t,
                        &step,
                        &ticks[axis],
                        self.floor.white[axis][t],
                        excess,
                        is_missing,
                        &mut p[axis],
                    );
                    log_det[axis] += ld;
                    let v = if t == 0 {
                        whiten_first_full(&mut m[axis], &gain, inv_sd, self.raw[axis][t])
                    } else {
                        whiten_step_full(
                            &mut m[axis],
                            &step.transition,
                            &gain,
                            inv_sd,
                            self.raw[axis][t],
                        )
                    };
                    sum[axis] += v * v;
                }
            }
        } else {
            let mut p = [[0.0; 3]; 2];
            let mut m = [[0.0; 2]; 2];
            for t in 0..n {
                let shape_t = model.shape(self.distance[t]);
                let step = process_step(t, &self.floor.arc, shape_t, prev_sd);
                prev_sd = shape_t.0;
                let is_missing = self.missing.get(t).copied().unwrap_or(false);
                for axis in 0..2 {
                    let (gain, inv_sd, ld) = step_thinned(
                        t,
                        &step,
                        self.floor.white[axis][t],
                        excess,
                        is_missing,
                        &mut p[axis],
                    );
                    log_det[axis] += ld;
                    let v = if t == 0 {
                        whiten_first_thinned(&mut m[axis], &gain, inv_sd, self.raw[axis][t])
                    } else {
                        whiten_step_thinned(
                            &mut m[axis],
                            &step.transition,
                            &gain,
                            inv_sd,
                            self.raw[axis][t],
                        )
                    };
                    sum[axis] += v * v;
                }
            }
        }
        -0.5 * (sum[0] + log_det[0]) + -0.5 * (sum[1] + log_det[1])
    }

    /// Normalized innovations of each axis under `model` (0 at missing rows) and their
    /// log-determinant.
    #[cfg(test)]
    pub fn innovations(&self, model: ModelError) -> [(Vec<f64>, f64); 2] {
        let shape: Vec<(f64, f64)> = self.distance.iter().map(|d| model.shape(*d)).collect();
        [0, 1].map(|axis| {
            let gains = Gains::with_missing(
                &self.floor,
                axis,
                &shape,
                model.white * model.white,
                &self.missing,
            );
            let mut v = self.raw[axis].clone();
            gains.whiten(&mut v);
            (v, gains.log_det)
        })
    }

    /// Also treat the rows with `missing[r]` true as missing.
    #[cfg(test)]
    pub fn drop_rows(&mut self, missing: &[bool]) {
        for (m, extra) in self.missing.iter_mut().zip(missing) {
            *m |= *extra;
        }
        self.cache.borrow_mut().clear();
    }

    #[cfg(test)]
    pub fn missing(&self) -> &[bool] {
        &self.missing
    }
}

/// The type-II MAP scalars (the prior without any series). The background's `scale` and
/// `length` come from the `earlier` paths' series only, so a path is never fitted under a
/// background widened by its own signature; the white excess comes from a joint estimate on those
/// and the `current` path's series (the background free there too, so a smooth planet signature
/// is taken by it, not by the white term): white position noise is a property of the
/// observations, not of the map. Pattern searches
/// in log space from the prior, so the estimate is a function of the series alone.
pub(super) fn estimate(earlier: &[Series], current: Option<&Series>) -> ModelError {
    estimate_as(earlier, current, true)
}

/// `estimate`, or without `correlated` the same estimate with the length held at
/// `ModelError::INDEPENDENT`: the errors keep an estimated size but share nothing between rows.
pub(super) fn estimate_as(
    earlier: &[Series],
    current: Option<&Series>,
    correlated: bool,
) -> ModelError {
    let (start, free): (_, &[usize]) = if correlated {
        (ModelError::PRIOR, &[0, 1, 2])
    } else {
        (ModelError::INDEPENDENT, &[0, 2])
    };
    let centre = [start.scale.ln(), start.length.ln(), start.white.ln()];
    let sd = [HYPERPRIOR_LOG_SD, HYPERPRIOR_LOG_SD, WHITE_LOG_SD];
    // The scale stays below about six times the Campbell value for all 24 planets unseen.
    let bounds = [
        (1e-6f64.ln(), 1f64.ln()),
        (20f64.ln(), 1e5f64.ln()),
        (1e-9f64.ln(), 1f64.ln()),
    ];
    let model_of = |u: [f64; 3]| ModelError {
        scale: u[0].exp(),
        length: u[1].exp(),
        white: u[2].exp(),
    };
    let search = |series: &[&Series], free: &[usize], start: [f64; 3]| -> [f64; 3] {
        let objective = |u: [f64; 3]| -> f64 {
            let prior: f64 = (0..3)
                .map(|i| -0.5 * ((u[i] - centre[i]) / sd[i]).powi(2))
                .sum();
            series
                .iter()
                .map(|s| s.log_likelihood(model_of(u)))
                .sum::<f64>()
                + prior
        };
        let mut u = start;
        let mut best = objective(u);
        // The likelihood is flat in the white sd far below the floor, so a local search from
        // the prior would never leave it: scan it by decades first.
        if free.contains(&2) {
            for k in 0..9 {
                let next = (1e-9f64 * 10f64.powi(k)).ln();
                if next == u[2] {
                    continue;
                }
                let mut trial = u;
                trial[2] = next;
                let value = objective(trial);
                if value > best {
                    (u, best) = (trial, value);
                }
            }
        }
        let mut step = 1.0;
        while step > 0.02 {
            let max_sweeps = if step >= 1.0 { 12 } else { 3 };
            let mut sweeps = 0usize;
            loop {
                let mut moved = false;
                for &axis in free {
                    for sign in [1.0, -1.0] {
                        let next = (u[axis] + sign * step).clamp(bounds[axis].0, bounds[axis].1);
                        if next == u[axis] {
                            continue;
                        }
                        let mut trial = u;
                        trial[axis] = next;
                        let value = objective(trial);
                        if value > best {
                            (u, best, moved) = (trial, value, true);
                            break;
                        }
                    }
                }
                sweeps += 1;
                if !moved || sweeps >= max_sweeps {
                    break;
                }
            }
            step /= 2.0;
        }
        u
    };
    let earlier: Vec<&Series> = earlier.iter().collect();
    let mut u = if earlier.is_empty() {
        centre
    } else {
        search(&earlier, free, centre)
    };
    if let Some(current) = current {
        // Fast check: when the earlier white term is already below the measurement floor and no
        // above-floor white decade improves the joint objective on `all` at `(u[0], u[1])`,
        // freeing `(scale, length)` could only absorb more residual and pull `white` further down.
        let all: Vec<&Series> = earlier.iter().copied().chain([current]).collect();
        let need_white_search = if u[2] > 1e-5f64.ln() {
            true
        } else {
            let eval_all = |v: [f64; 3]| -> f64 {
                let prior: f64 = (0..3)
                    .map(|i| -0.5 * ((v[i] - centre[i]) / sd[i]).powi(2))
                    .sum();
                all.iter()
                    .map(|s| s.log_likelihood(model_of(v)))
                    .sum::<f64>()
                    + prior
            };
            let base = eval_all(u);
            (4..9).any(|k| {
                let mut trial = u;
                trial[2] = (1e-9f64 * 10f64.powi(k)).ln();
                eval_all(trial) > base
            })
        };
        if need_white_search {
            // The background is free here, so a smooth signature on the current path goes to the background
            // in this estimate and only what is not smooth to the white term; only the latter is kept.
            u[2] = search(&all, free, u)[2];
        }
    }
    model_of(u)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::estimator::fit::planet_at;
    use crate::protocol::Point;
    use nalgebra::DMatrix;

    fn path() -> PathData {
        let points: Vec<Point> = (0..40)
            .map(|i| Point {
                x: 1000.0 + 3.0 * i as f32 + 0.01 * (i * i) as f32,
                y: 20.0 + 5.0 * i as f32 + 0.002 * (i * i * i) as f32,
            })
            .collect();
        PathData::new(&points, 0.0, 3.0, WorldParameters::default()).unwrap()
    }

    #[test]
    fn streaming_likelihood_matches_stored_gains_bit_for_bit() {
        let path = path();
        let world = WorldParameters::default();
        let mut series = Series::new(
            &path,
            &[],
            &Noise::with_mask(ModelError::PRIOR, &[], &TickMask::new(world), None),
        );
        let skip = (0..series.missing().len())
            .map(|i| i % 7 == 1)
            .collect::<Vec<_>>();
        series.drop_rows(&skip);
        for scale in [0.0, 0.0001, 0.04, 0.7] {
            for length in [20.0, 900.0, 1e5] {
                for white in [1e-9, 0.002] {
                    let model = ModelError {
                        scale,
                        length,
                        white,
                    };
                    assert_eq!(
                        series
                            .innovations(model)
                            .into_iter()
                            .map(|(v, log_det)| -0.5
                                * (v.iter().map(|x| x * x).sum::<f64>() + log_det))
                            .sum::<f64>()
                            .to_bits(),
                        series.log_likelihood(model).to_bits()
                    );
                }
            }
        }
    }

    /// The banded floor covariance of one axis plus `diagonal` on the diagonal.
    fn floor_covariance(floor: &Floor, axis: usize, diagonal: f64) -> DMatrix<f64> {
        let n = floor.arc.len();
        let ticks = &floor.ticks.as_ref().unwrap()[axis];
        DMatrix::from_fn(n, n, |i, j| {
            let coefs = |r: usize| [(r, 1.0), (r + 1, -2.0), (r + 2, 1.0)];
            let mut c = if i == j {
                floor.white[axis][i] + diagonal
            } else {
                0.0
            };
            for (ti, ci) in coefs(i) {
                for (tj, cj) in coefs(j) {
                    if ti == tj {
                        c += ci * cj * ticks[ti];
                    }
                }
            }
            c
        })
    }

    /// With a varying process shape, missing rows and a white excess, the innovations at the
    /// observed rows are the dense Cholesky whitening of the observed rows' joint covariance (the
    /// process covariance built here by propagating the state covariance and transitions, not by
    /// filtering), missing rows give 0, and the log-determinant is that covariance's.
    #[test]
    fn whitening_matches_the_dense_covariance_with_varying_shape_missing_rows_and_excess() {
        let path = path();
        let floor = path.floor();
        let n = floor.arc.len();
        let axis = 0;
        let shape: Vec<(f64, f64)> = (0..n)
            .map(|t| {
                let t = t as f64;
                (1e-3 * (1.0 + 0.5 * (0.3 * t).sin()), 30.0 + 2.0 * t)
            })
            .collect();
        let excess = 4e-8;
        let missing: Vec<bool> = (0..n).map(|t| t % 7 == 3).collect();
        // Process: x_t = A_t x_(t-1) + w_t, the transitions and stationary variances of `Gains`.
        type M2 = [[f64; 2]; 2];
        let mul = |a: M2, b: M2| -> M2 {
            let mut c = [[0.0; 2]; 2];
            for i in 0..2 {
                for j in 0..2 {
                    c[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j];
                }
            }
            c
        };
        let transpose = |a: M2| -> M2 { [[a[0][0], a[1][0]], [a[0][1], a[1][1]]] };
        let mut step: Vec<M2> = vec![[[0.0; 2]; 2]; n];
        let mut var: Vec<M2> = vec![[[0.0; 2]; 2]; n];
        for t in 0..n {
            let (sd, length) = shape[t];
            let lambda = 3f64.sqrt() / length;
            let stationary = [[sd * sd, 0.0], [0.0, lambda * lambda * sd * sd]];
            if t == 0 {
                var[0] = stationary;
                continue;
            }
            let d = floor.arc[t] - floor.arc[t - 1];
            let e = (-lambda * d).exp();
            let f = [
                [e * (1.0 + lambda * d), e * d],
                [-e * lambda * lambda * d, e * (1.0 - lambda * d)],
            ];
            let ratio = sd / shape[t - 1].0;
            step[t] = [
                [f[0][0] * ratio, f[0][1] * ratio],
                [f[1][0] * ratio, f[1][1] * ratio],
            ];
            let carried = mul(mul(step[t], var[t - 1]), transpose(step[t]));
            let fsf = mul(mul(f, stationary), transpose(f));
            for i in 0..2 {
                for j in 0..2 {
                    var[t][i][j] = carried[i][j] + stationary[i][j] - fsf[i][j];
                }
            }
        }
        let mut covariance = floor_covariance(floor, axis, excess);
        for j in 0..n {
            let mut propagated = var[j];
            for i in j..n {
                if i > j {
                    propagated = mul(step[i], propagated);
                }
                covariance[(i, j)] += propagated[0][0];
                if i != j {
                    covariance[(j, i)] += propagated[0][0];
                }
            }
        }
        let observed: Vec<usize> = (0..n).filter(|t| !missing[*t]).collect();
        let sub = DMatrix::from_fn(observed.len(), observed.len(), |i, j| {
            covariance[(observed[i], observed[j])]
        });
        let cholesky = sub.cholesky().unwrap();
        let v: Vec<f64> = (0..n)
            .map(|i| ((i * 37) % 11) as f64 * 1e-4 - 5e-4)
            .collect();
        let v_observed: Vec<f64> = observed.iter().map(|&t| v[t]).collect();
        let expected = cholesky
            .l()
            .solve_lower_triangular(&DMatrix::from_column_slice(observed.len(), 1, &v_observed))
            .unwrap();
        let gains = Gains::with_missing(floor, axis, &shape, excess, &missing);
        let mut got = v.clone();
        gains.whiten(&mut got);
        let mut k = 0;
        for t in 0..n {
            if missing[t] {
                assert_eq!(got[t], 0.0, "row {t}");
                continue;
            }
            assert!(
                (got[t] - expected[k]).abs() <= 1e-6 * expected[k].abs().max(1.0),
                "row {t}: {} vs {}",
                got[t],
                expected[k]
            );
            k += 1;
        }
        let log_det: f64 = 2.0
            * (0..observed.len())
                .map(|i| cholesky.l()[(i, i)].ln())
                .sum::<f64>();
        assert!(
            (gains.log_det - log_det).abs() < 1e-6 * log_det.abs(),
            "{} vs {log_det}",
            gains.log_det
        );
    }

    /// The estimate recovers an injected white position noise and keeps the white sd far below
    /// the floor on exact residuals.
    #[test]
    fn estimate_recovers_white_noise_and_ignores_it_on_exact_rows() {
        let path = path();
        let floor = path.floor().clone();
        let n = floor.arc.len();
        let mut state = 11u64;
        let mut gaussian = || {
            (0..12)
                .map(|_| {
                    state = state
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    (state >> 11) as f64 / (1u64 << 53) as f64
                })
                .sum::<f64>()
                - 6.0
        };
        let series = |raw: [Vec<f64>; 2]| Series {
            floor: floor.clone(),
            // No admissible region: no background process.
            distance: vec![f64::INFINITY; n],
            raw,
            missing: vec![false; n],
            cache: Default::default(),
        };
        let injected = 2e-3;
        let noisy = series([0, 1].map(|_| (0..n).map(|_| injected * gaussian()).collect()));
        let white = estimate(&[], Some(&noisy)).white;
        assert!(
            (white / injected - 1.0).abs() < 0.3,
            "injected {injected}, estimated {white}"
        );
        // Exact rows: the floor's own noise (rounding of every tick, second-differenced).
        let ticks = floor.ticks.clone().unwrap();
        let exact = series([0, 1].map(|axis| {
            let rounding: Vec<f64> = ticks[axis].iter().map(|v| v.sqrt() * gaussian()).collect();
            (0..n)
                .map(|r| rounding[r] - 2.0 * rounding[r + 1] + rounding[r + 2])
                .collect()
        }));
        let white = estimate(&[], Some(&exact)).white;
        let floor_sd = floor.marginal(0, 0).sqrt();
        assert!(white < 0.3 * floor_sd, "white {white} floor {floor_sd}");
    }

    /// The `correlated_errors = false` ablation still estimates how large the errors are, but a
    /// smooth error along the path stays correlated after whitening, as only the default model
    /// explains one row by its neighbours.
    #[test]
    fn independent_errors_keep_their_size_and_leave_smooth_errors_correlated() {
        let path = path();
        let floor = path.floor().clone();
        let n = floor.arc.len();
        let smooth: Vec<f64> = (0..n)
            .map(|r| 0.02 * (6.0 * r as f64 / n as f64).sin())
            .collect();
        let series = Series {
            floor,
            distance: vec![100.0; n],
            raw: [smooth.clone(), smooth],
            missing: vec![false; n],
            cache: Default::default(),
        };
        let lag_one = |model: ModelError| {
            let [(v, _), _] = series.innovations(model);
            // The first rows start the filter.
            let v = &v[3..];
            v.windows(2).map(|w| w[0] * w[1]).sum::<f64>() / v.iter().map(|x| x * x).sum::<f64>()
        };
        let correlated = estimate(std::slice::from_ref(&series), None);
        let independent = estimate_as(std::slice::from_ref(&series), None, false);
        assert!((independent.length / ModelError::INDEPENDENT.length - 1.0).abs() < 1e-9);
        let (sd, _) = independent.shape(100.0);
        assert!(
            (0.005..0.05).contains(&sd.hypot(independent.white)),
            "sd {sd}"
        );
        assert!(lag_one(independent) > 0.9, "{}", lag_one(independent));
        assert!(
            series.log_likelihood(correlated) > series.log_likelihood(independent) + 10.0,
            "{} {}",
            series.log_likelihood(correlated),
            series.log_likelihood(independent)
        );
    }

    /// Without the process the innovations are the exact Cholesky whitening of the banded floor
    /// covariance (rounding noise shared by neighbouring rows plus white interpolation variance),
    /// and the log-determinant is that of the covariance.
    #[test]
    fn floor_alone_is_the_exact_banded_whitening() {
        let path = path();
        let floor = path.floor();
        let n = floor.arc.len();
        let shape = vec![(0.0, f64::INFINITY); n];
        for axis in 0..2 {
            let ticks = &floor.ticks.as_ref().unwrap()[axis];
            let covariance = DMatrix::from_fn(n, n, |i, j| {
                let coefs = |r: usize| [(r, 1.0), (r + 1, -2.0), (r + 2, 1.0)];
                let mut c = if i == j { floor.white[axis][i] } else { 0.0 };
                for (ti, ci) in coefs(i) {
                    for (tj, cj) in coefs(j) {
                        if ti == tj {
                            c += ci * cj * ticks[ti];
                        }
                    }
                }
                c
            });
            let cholesky = covariance.clone().cholesky().unwrap();
            let v: Vec<f64> = (0..n).map(|i| ((i * 7919) % 13) as f64 * 1e-5).collect();
            let expected = cholesky
                .l()
                .solve_lower_triangular(&DMatrix::from_column_slice(n, 1, &v))
                .unwrap();
            let gains = Gains::new(floor, axis, &shape, 0.0);
            let mut got = v.clone();
            gains.whiten(&mut got);
            for i in 0..n {
                assert!(
                    (got[i] - expected[i]).abs() <= 1e-9 * expected[i].abs().max(1.0),
                    "axis {axis} row {i}: {} vs {}",
                    got[i],
                    expected[i]
                );
            }
            let log_det = 2.0 * (0..n).map(|i| cholesky.l()[(i, i)].ln()).sum::<f64>();
            assert!((gains.log_det - log_det).abs() < 1e-8 * log_det.abs());
        }
    }

    /// With the process on, the innovations whiten the sum of the floor and the Matern-3/2
    /// covariance (`s^2 (1 + sqrt3 d / l) exp(-sqrt3 d / l)` for a stationary shape).
    #[test]
    fn process_and_floor_whiten_their_joint_covariance() {
        let path = path();
        let floor = path.floor();
        let n = floor.arc.len();
        let (sd, length) = (1e-3, 40.0);
        let shape = vec![(sd, length); n];
        let axis = 1;
        let ticks = &floor.ticks.as_ref().unwrap()[axis];
        let covariance = DMatrix::from_fn(n, n, |i, j| {
            let coefs = |r: usize| [(r, 1.0), (r + 1, -2.0), (r + 2, 1.0)];
            let mut c = if i == j { floor.white[axis][i] } else { 0.0 };
            for (ti, ci) in coefs(i) {
                for (tj, cj) in coefs(j) {
                    if ti == tj {
                        c += ci * cj * ticks[ti];
                    }
                }
            }
            let x = 3f64.sqrt() * (floor.arc[i] - floor.arc[j]).abs() / length;
            c + sd * sd * (1.0 + x) * (-x).exp()
        });
        let cholesky = covariance.cholesky().unwrap();
        let v: Vec<f64> = (0..n).map(|i| ((i * 31) % 7) as f64 * 1e-4).collect();
        let expected = cholesky
            .l()
            .solve_lower_triangular(&DMatrix::from_column_slice(n, 1, &v))
            .unwrap();
        let gains = Gains::new(floor, axis, &shape, 0.0);
        let mut got = v.clone();
        gains.whiten(&mut got);
        for i in 0..n {
            assert!(
                (got[i] - expected[i]).abs() <= 1e-6 * expected[i].abs().max(1.0),
                "row {i}: {} vs {}",
                got[i],
                expected[i]
            );
        }
    }

    /// Extending the tick mask path by path gives the mask of all the paths at once, and a mask
    /// that covers more paths than asked for is rebuilt.
    /// A known count fixes the unseen planets; the prior gives the mean excess over the planets
    /// found, about 24 for an empty map and a few planets once 24 are found.
    #[test]
    fn unseen_planets_from_a_known_count_or_the_prior() {
        assert_eq!(unseen(20, Some(26)), 6.0);
        assert_eq!(unseen(26, Some(26)), MIN_UNSEEN);
        assert!((unseen(0, None) - 24.0).abs() < 0.01);
        let complete = unseen(24, None);
        assert!((2.5..3.5).contains(&complete), "{complete}");
        assert!(unseen(30, None) < complete);
        assert_eq!((likely_total(10, None), likely_total(27, None)), (24, 27));
        assert_eq!(likely_total(10, Some(22)), 22);
    }

    #[test]
    fn tick_mask_extended_path_by_path_equals_the_mask_of_all_paths() {
        let shot = |dx: f32, dy: f32| {
            let points: Vec<Point> = (0..60)
                .map(|i| Point {
                    x: 300.0 + dx * i as f32,
                    y: 400.0 + dy * i as f32 + 0.01 * (i * i) as f32,
                })
                .collect();
            let obs = crate::simulation::ShotObservation {
                player_id: 1,
                angle_degrees: 0.0,
                velocity: 3.0,
                points,
            };
            Shot::new(obs, None, WorldParameters::default())
        };
        let shots = [shot(4.0, 1.0), shot(-2.0, 5.0), shot(6.0, -3.0)];
        let mut mask = TickMask::new(WorldParameters::default());
        for n in 1..=shots.len() {
            mask.cover(&shots[..n]);
        }
        assert_eq!(mask.free, TickMask::of(&shots).free);
        assert!(mask.free != TickMask::of(&shots[..1]).free);
        mask.cover(&shots[..1]);
        assert_eq!(mask.free, TickMask::of(&shots[..1]).free);
    }

    #[test]
    fn nearest_free_preserves_coordinates_and_ties_across_empty_rows() {
        let mut cells = [false; 15];
        assert_eq!(nearest_free(&cells, 3, 5), [u32::MAX; 15]);
        cells[3] = true;
        cells[11] = true;
        // The middle cell is tied. The earlier row wins, even across a gap.
        assert_eq!(
            nearest_free(&cells, 3, 5),
            [3, 3, 3, 3, 3, 3, 3, 3, 11, 3, 11, 11, 11, 11, 11]
        );
    }

    /// The distance transform gives the brute-force distance to the nearest admissible node.
    #[test]
    fn admissible_distance_matches_brute_force() {
        let world = WorldParameters::default();
        let planets = vec![
            planet_at([400.0, 300.0, 35.0]),
            planet_at([1200.0, 700.0, 25.0]),
        ];
        let ticks: Vec<[f64; 2]> = (0..600)
            .map(|i| {
                [
                    100.0 + 4.0 * i as f64,
                    500.0 + 120.0 * (i as f64 / 40.0).sin(),
                ]
            })
            .chain((0..300).map(|i| [-200.0 + 3.0 * i as f64, 1300.0 - 2.5 * i as f64]))
            .collect();
        let mut mask = TickMask::new(world);
        mask.stamp_ticks(ticks.iter());
        let admissible = Admissible::new(&planets, &mask);
        let mut nodes = Vec::new();
        let mut y = ORIGIN;
        while y < world.battlefield_height - CLEARANCE {
            let mut x = ORIGIN;
            while x < world.battlefield_width - CLEARANCE {
                if planets
                    .iter()
                    .all(|p| (p.x - x).hypot(p.y - y) > p.radius + CLEARANCE)
                    && ticks.iter().all(|t| (t[0] - x).hypot(t[1] - y) > CLEARANCE)
                {
                    nodes.push([x, y]);
                }
                x += SPACING;
            }
            y += SPACING;
        }
        let mut state = 5u64;
        let mut worst: f64 = 0.0;
        for _ in 0..2000 {
            let mut uniform = || {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (state >> 11) as f64 / (1u64 << 53) as f64
            };
            // The battlefield and the margin that paths cross.
            let p = [
                (uniform() * 1.4 - 0.2) * world.battlefield_width,
                (uniform() * 1.6 - 0.3) * world.battlefield_height,
            ];
            let brute = nodes
                .iter()
                .map(|n| (n[0] - p[0]).hypot(n[1] - p[1]))
                .fold(f64::INFINITY, f64::min);
            worst = worst.max((admissible.distance(p) - brute).abs());
        }
        // Ticks themselves (row centres lie on the path).
        for t in &ticks {
            let brute = nodes
                .iter()
                .map(|n| (n[0] - t[0]).hypot(n[1] - t[1]))
                .fold(f64::INFINITY, f64::min);
            worst = worst.max((admissible.distance(*t) - brute).abs());
        }
        assert!(worst < 1e-9, "worst difference {worst}");
        let empty = Admissible::new(
            &[],
            &TickMask::new(WorldParameters {
                battlefield_width: 30.0,
                battlefield_height: 30.0,
                ..world
            }),
        );
        assert_eq!(empty.distance([10.0, 10.0]), f64::INFINITY);
    }
}
