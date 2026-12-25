//! Joint fit of K planets `(x, y, radius)` to the windowed field comparison of every path
//! (`window`), and its approximate evidence.
//!
//! Mass is tied to the radius (`MASS_PER_RADIUS_CUBED`, as the local NewtonWars generator does).
//! The residual vector is: the whitened window residuals of every path, one interior-sample
//! penalty per (path, planet) (an observed regular tick inside a disk is impossible), one gated
//! surface-contact term per contact, and one overlap penalty per pair of planets (free-free and
//! free-fixed; the generator never lets two planets overlap or even touch). Jacobians are analytic. The fit is a continuous
//! Levenberg-Marquardt refinement in logistic coordinates; no grid is searched.
//!
//! Evidence is `-chi2/2 - Occam(Laplace) - K ln 20`, under the noise the shots carry
//! (`noise.rs`; the same for every map compared, so the log-determinant is left out). The
//! weights built from it are heuristic rankings, not calibrated probabilities.
use super::Identifiability;
use super::Shot;
use super::contacts::Contact;
use super::lm::{self, Folder, Reduced, Triangle};
use super::window::PathData;
use super::work::{Part, Stats, par_map};
use crate::protocol::{Planet, Point};
use crate::simulation::WorldParameters;
use nalgebra::{DMatrix, DMatrixView, DVector};
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// Scale of the interior-sample penalty residual, in world units.
const PENALTY_SIGMA: f64 = 0.5;
/// Hard rule for maps and birth seeds: two planets whose disks overlap by at least this much
/// (`distance <= r_i + r_j - OVERLAP_TOLERANCE`) are rejected. The local generator redraws a
/// planet until `distance > r_i + r_j` for every earlier one (`initPlanets` in NewtonWars
/// `simulation.c`), so any overlap is estimation error; positions and radii of found planets are
/// typically within a unit or two (one-path position sd about 5), so 5 units leaves room for that
/// error while excluding concentric or deeply nested splits. The fit's overlap penalty starts at
/// touching (the generator's rule itself), so fits are pushed apart well before this bound.
const OVERLAP_TOLERANCE: f64 = 5.0;
/// Slack of a contact's signed surface distance beyond its penetration allowance (f32 positions,
/// substep geometry), as a Gaussian sd in world units.
const CONTACT_SIGMA: f64 = 0.25;
/// Density of a contact that comes from a source the map does not hold (a planet not found yet,
/// anywhere in the arena) relative to one on a found planet's surface. Order of magnitude only:
/// the surface band of a planet (circumference about 190 times a band of about 0.5) against the
/// arena (about 1.6e6 square units), times the odds that the hit planet is not in the map
/// (assumed about 1). A contact that no surface explains costs `2 ln(1 + 1 / CONTACT_BACKGROUND)`
/// (about 23) whatever the map, so it neither drags nor repels planets.
const CONTACT_BACKGROUND: f64 = 1e-5;
/// Contacts farther than this from the surface of every planet are reported as unmatched (a
/// coarse "no found planet near it" count for the belief, not part of the likelihood).
pub(super) const CONTACT_MATCH: f64 = 15.0;
/// Radius range of the local generator (an assumption about the server, not protocol fact).
pub(super) const RADIUS_RANGE: (f64, f64) = (20.0, 40.0);
/// Mass is tied to the radius cubed, as the local generator does: `mass = 0.1 * radius^3`.
const MASS_PER_RADIUS_CUBED: f64 = 0.1;
/// Planets closer than this to a bound (in the units of the bound) are saturated: their Gaussian
/// approximation does not hold (`Identifiability::AtBound`).
const BOUND_MARGIN: f64 = 0.5;
/// A planet is identified by the data when every posterior sd of its `[x, y, radius]` is at most
/// this fraction of the prior sd (the data, not the prior, carry at least 75% of the precision).
const IDENTIFIED_SD_FRACTION: f64 = 0.5;
const LM_PATIENCE: usize = 40;
/// An evaluation with fewer planet-times-node terms than this is not split over threads.
const PARALLEL_MIN_PLANET_NODES: usize = 40_000;
/// More threads than this per evaluation do not help (measured: 8 and 16 threads are alike).
const MAX_EVALUATION_THREADS: usize = 8;
/// A Jacobian is reduced in about this many groups of consecutive paths (the parallel work units).
const REDUCTION_GROUPS: usize = 16;
/// Prior odds against each additional planet. Not a count prior: a Poisson(24) count prior with
/// the `K!` label factor adds `+ln 24` per planet, which makes a planet the data do not constrain
/// (Occam term near 0) free, and the flat-world test grows five such planets in a corner
/// (P13, `docs/estimator-experiments.md`); a planet must be born from trajectory evidence.
const PLANET_PRIOR_ODDS: f64 = 20.0;

/// Diagnosis switch: fits leave the contact rows out (measures the contact term's effect).
#[cfg(test)]
pub(super) static CONTACTS_OFF: AtomicBool = AtomicBool::new(false);

pub(super) fn planet_at(theta: [f64; 3]) -> Planet {
    Planet {
        x: theta[0],
        y: theta[1],
        radius: theta[2],
        mass: MASS_PER_RADIUS_CUBED * theta[2].powi(3),
    }
}

pub(super) fn theta_of(planet: &Planet) -> [f64; 3] {
    [planet.x, planet.y, planet.radius]
}

/// Covariance of `[x, y, radius]` per planet expressed for `[x, y, mass]` (first-order, from the
/// mass tie).
pub(super) fn covariance_xym(covariance: &DMatrix<f64>, planets: &[Planet]) -> DMatrix<f64> {
    let mut transform = DMatrix::identity(covariance.nrows(), covariance.ncols());
    for (i, planet) in planets.iter().enumerate() {
        transform[(3 * i + 2, 3 * i + 2)] = 3.0 * MASS_PER_RADIUS_CUBED * planet.radius.powi(2);
    }
    &transform * covariance * transform.transpose()
}

/// Whether planets `a` and `b` (`[x, y, radius]`) overlap by at least `OVERLAP_TOLERANCE`.
pub(super) fn overlapping(a: &[f64; 3], b: &[f64; 3]) -> bool {
    (a[0] - b[0]).hypot(a[1] - b[1]) <= a[2] + b[2] - OVERLAP_TOLERANCE
}

/// Whether any two planets of `theta` overlap by at least `OVERLAP_TOLERANCE`.
pub(super) fn any_overlap(theta: &[[f64; 3]]) -> bool {
    theta
        .iter()
        .enumerate()
        .any(|(i, a)| theta[i + 1..].iter().any(|b| overlapping(a, b)))
}

fn surface_error(theta: &[f64; 3], point: &Point) -> f64 {
    (f64::from(point.x) - theta[0]).hypot(f64::from(point.y) - theta[1]) - theta[2]
}

/// Complementary error function (Numerical Recipes `erfcc`, relative error below 1.2e-7).
fn erfc(x: f64) -> f64 {
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.5 * z);
    let poly = -z * z - 1.26551223
        + t * (1.00002368
            + t * (0.37409196
                + t * (0.09678418
                    + t * (-0.18628806
                        + t * (0.27886807
                            + t * (-1.13520398
                                + t * (1.48851587 + t * (-0.82215223 + t * 0.17087277))))))));
    let value = t * poly.exp();
    if x >= 0.0 { value } else { 2.0 - value }
}

/// Signed residual of a terminal contact whose signed distance outside the nearest planet surface
/// is `signed`, from its log-likelihood. The projectile stops at the first substep inside the
/// disk, so on the surface of the planet it hit the distance is uniform in `[-allowance, 0]`, plus
/// a Gaussian slack `CONTACT_SIGMA` (one-sided: penetration, never a gap). The contact may also
/// come from a planet the map does not hold (`CONTACT_BACKGROUND`). The residual is
/// `sqrt(-2 ln)` of that mixture relative to its best value: zero on the allowance, growing with
/// the distance from it, and flat at `unexplained_contact()` once the background dominates (a
/// proper robust likelihood: monotone, bounded, no pull from far contacts).
pub(super) fn contact_residual(signed: f64, allowance: f64) -> f64 {
    let normal_cdf = |z: f64| 0.5 * erfc(-z / std::f64::consts::SQRT_2);
    let on_surface =
        |s: f64| normal_cdf((s + allowance) / CONTACT_SIGMA) - normal_cdf(s / CONTACT_SIGMA);
    let relative = (on_surface(signed) / on_surface(-allowance / 2.0)).clamp(0.0, 1.0);
    let cost = 2.0 * ((1.0 / CONTACT_BACKGROUND).ln_1p() - (relative / CONTACT_BACKGROUND).ln_1p());
    cost.max(0.0).sqrt().copysign(signed + allowance / 2.0)
}

/// The residual of a contact that no planet of the map explains (also every contact of the flat
/// map, so that maps with and without planets are compared on the same contacts).
pub(super) fn unexplained_contact() -> f64 {
    (2.0 * (1.0 / CONTACT_BACKGROUND).ln_1p()).sqrt()
}

/// Acceleration at one observed tick that the model leaves unexplained.
pub(super) struct Unexplained {
    pub shot: usize,
    pub position: [f64; 2],
    pub acceleration: [f64; 2],
    /// Whitened residual (innovation) magnitude (about 1.25 on average, 1.4 rms, for a correct
    /// model and noise).
    pub significance: f64,
}

pub(super) struct Evidence {
    pub log_evidence: f64,
    /// Posterior `[x, y, radius]` covariance of all planets under the Gaussian prior (`None`
    /// only without planets).
    pub covariance: Option<DMatrix<f64>>,
    /// Per planet: whether the data identify it (`covariance` is always defined).
    pub identifiability: Vec<Identifiability>,
}

/// Limits of one `refine`: a deterministic evaluation count and an optional wall-clock instant
/// (in addition to the `Fit`'s own deadline).
#[derive(Clone, Copy, Debug)]
pub(super) struct Budget {
    pub evaluations: u64,
    pub deadline: Option<Instant>,
    /// Threads one evaluation may use (1: none are spawned).
    pub threads: usize,
}

impl Budget {
    #[cfg(test)]
    pub const UNLIMITED: Budget = Budget {
        evaluations: u64::MAX,
        deadline: None,
        threads: 1,
    };
}

pub(super) struct Fit<'a> {
    shots: &'a [Shot],
    world: WorldParameters,
    cancelled: &'a AtomicBool,
    /// `refine` stops improving (keeping its best point so far) at this instant, or once this
    /// flag is set (pre-emption: new work is waiting).
    deadline: Option<Instant>,
    preempt: Option<&'a AtomicBool>,
    /// Each `advance` makes one evaluation before the deadlines apply (`with_progress`).
    progress: bool,
    contacts: Cow<'a, [Contact]>,
    /// Planets held fixed; the fitted planets add to their field. Evidence needs this empty.
    fixed: Vec<Planet>,
    /// Field of the fixed planets at each shot's nodes (empty arrays without a path or planets).
    base: Vec<[Vec<f64>; 2]>,
    stats: Option<&'a Stats>,
}

impl<'a> Fit<'a> {
    pub fn new(
        shots: &'a [Shot],
        world: WorldParameters,
        cancelled: &'a AtomicBool,
        use_contacts: bool,
        fixed: Vec<Planet>,
    ) -> Self {
        let base = shots
            .iter()
            .map(|shot| {
                let mut field = [Vec::new(), Vec::new()];
                if let (Some(path), false) = (&shot.path, fixed.is_empty()) {
                    field = [vec![0.0; path.row_count()], vec![0.0; path.row_count()]];
                    for planet in &fixed {
                        path.add_planet(planet.x, planet.y, planet.mass, &mut field);
                    }
                }
                field
            })
            .collect();
        Self {
            shots,
            world,
            cancelled,
            deadline: None,
            preempt: None,
            progress: false,
            contacts: if use_contacts {
                Cow::Owned(
                    shots
                        .iter()
                        .filter_map(|shot| shot.contact.clone())
                        .collect(),
                )
            } else {
                Cow::Borrowed(&[])
            },
            fixed,
            base,
            stats: None,
        }
    }

    /// The compact live selection holds only nonempty paths. Every contact still contributes
    /// one term in arrival order, including those whose paths supplied no selected rows.
    pub fn with_contacts(mut self, contacts: &'a [Contact]) -> Self {
        self.contacts = Cow::Borrowed(contacts);
        self
    }

    pub fn with_stats(mut self, stats: &'a Stats) -> Self {
        self.stats = Some(stats);
        self
    }

    #[cfg(test)]
    pub fn with_deadline(mut self, deadline: Instant) -> Self {
        self.deadline = Some(deadline);
        self
    }

    /// `refine` stops (keeping its best point) at `deadline` or once `preempt` is set.
    pub fn with_cut(mut self, deadline: Instant, preempt: &'a AtomicBool) -> Self {
        self.deadline = Some(deadline);
        self.preempt = Some(preempt);
        self
    }

    /// Every `advance` makes at least one evaluation before a deadline cuts it (a pre-emption
    /// still cuts at once), so a refinement continued call after call always ends.
    pub fn with_progress(mut self) -> Self {
        self.progress = true;
        self
    }

    /// Whether `preempt` (see `with_cut`) is set.
    pub fn preempted(&self) -> bool {
        self.preempt.is_some_and(|p| p.load(Ordering::Relaxed))
    }

    /// Predicted second difference of every row of one path (per axis): the fixed planets'
    /// plus `theta`'s kernel-weighted field.
    pub(super) fn field(&self, index: usize, path: &PathData, theta: &[[f64; 3]]) -> [Vec<f64>; 2] {
        let mut field = if self.base[index][0].is_empty() {
            [vec![0.0; path.row_count()], vec![0.0; path.row_count()]]
        } else {
            self.base[index].clone()
        };
        for th in theta {
            let planet = planet_at(*th);
            path.add_planet(planet.x, planet.y, planet.mass, &mut field);
        }
        field
    }

    fn data_rows(&self) -> usize {
        self.shots
            .iter()
            .filter_map(|shot| shot.path.as_ref())
            .map(|path| 2 * path.row_count())
            .sum()
    }

    /// Residual vector (and its Jacobian with respect to `theta`) of the free planets.
    #[cfg(test)]
    pub(super) fn evaluate(
        &self,
        theta: &[[f64; 3]],
        want_jacobian: bool,
        threads: usize,
    ) -> Option<(DVector<f64>, Option<DMatrix<f64>>)> {
        let started = Instant::now();
        let out = self.compute(theta, want_jacobian, threads);
        if let Some(stats) = self.stats {
            let part = if want_jacobian {
                Part::JacobianEval
            } else {
                Part::ResidualEval
            };
            stats.add(part, started.elapsed());
        }
        out
    }

    /// The rows of one path: its whitened window residuals, axis by axis, then one interior-sample
    /// penalty per planet; with their Jacobian with respect to `theta` (column-major) if wanted.
    #[cfg(test)]
    fn path_block(
        &self,
        index: usize,
        theta: &[[f64; 3]],
        want_jacobian: bool,
    ) -> (Vec<f64>, Option<Vec<f64>>) {
        let path = self.shots[index].path.as_ref().expect("a path");
        let (r, k) = (path.row_count(), theta.len());
        let rows = 2 * r + k;
        let mut res = vec![0.0; rows];
        let mut jacobian = want_jacobian.then(|| vec![0.0; rows * 3 * k]);
        let field = if let Some(block) = jacobian.as_mut() {
            let mut field = if self.base[index][0].is_empty() {
                [vec![0.0; r], vec![0.0; r]]
            } else {
                self.base[index].clone()
            };
            for (j, th) in theta.iter().enumerate() {
                let mass = MASS_PER_RADIUS_CUBED * th[2].powi(3);
                let (cx, rest) = block[3 * j * rows..].split_at_mut(rows);
                let (cy, rest) = rest.split_at_mut(rows);
                let cr = &mut rest[..rows];
                let (xx, xy_tail) = cx.split_at_mut(r);
                let (yx, yy_tail) = cy.split_at_mut(r);
                let (rx, ry_tail) = cr.split_at_mut(r);
                path.add_planet_and_whitened_jacobian(
                    *th,
                    mass,
                    3.0 / th[2],
                    &mut field,
                    [
                        xx,
                        &mut xy_tail[..r],
                        yx,
                        &mut yy_tail[..r],
                        rx,
                        &mut ry_tail[..r],
                    ],
                );
            }
            field
        } else {
            self.field(index, path, theta)
        };
        for axis in 0..2 {
            path.residual(axis, &field[axis], &mut res[axis * r..(axis + 1) * r]);
        }
        for (j, th) in theta.iter().enumerate() {
            if !path.may_cross_planet(*th) {
                continue;
            }
            // Closest point of the path (the chords between ticks: at high speed a planet can sit
            // between two ticks).
            let (_, px, py) = path
                .ticks
                .windows(2)
                .map(|w| {
                    let (a, b) = (w[0], w[1]);
                    let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
                    let t = (((th[0] - a[0]) * ex + (th[1] - a[1]) * ey)
                        / (ex * ex + ey * ey).max(1e-18))
                    .clamp(0.0, 1.0);
                    let (px, py) = (a[0] + t * ex, a[1] + t * ey);
                    ((th[0] - px).powi(2) + (th[1] - py).powi(2), px, py)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .expect("paths have ticks");
            let distance = (th[0] - px).hypot(th[1] - py);
            let row = 2 * r + j;
            let value = (th[2] - distance).max(0.0) / PENALTY_SIGMA;
            res[row] = value;
            if let (Some(block), true) = (jacobian.as_mut(), value > 0.0) {
                block[3 * j * rows + row] = -(th[0] - px) / distance.max(1e-9) / PENALTY_SIGMA;
                block[(3 * j + 1) * rows + row] =
                    -(th[1] - py) / distance.max(1e-9) / PENALTY_SIGMA;
                block[(3 * j + 2) * rows + row] = 1.0 / PENALTY_SIGMA;
            }
        }
        (res, jacobian)
    }

    /// One surface-likelihood term per contact (none with contacts off; the flat map's are all
    /// `unexplained_contact()`), with their Jacobian (column-major) if wanted.
    #[cfg(test)]
    fn contact_rows(
        &self,
        theta: &[[f64; 3]],
        want_jacobian: bool,
    ) -> (Vec<f64>, Option<Vec<f64>>) {
        let contacts: &[Contact] = &self.contacts;
        #[cfg(test)]
        let contacts = if CONTACTS_OFF.load(Ordering::Relaxed) {
            &[]
        } else {
            contacts
        };
        let rows = contacts.len();
        let mut res = vec![0.0; rows];
        let mut jacobian = want_jacobian.then(|| vec![0.0; rows * 3 * theta.len()]);
        if theta.is_empty() {
            res.fill(unexplained_contact());
            return (res, jacobian);
        }
        for (row, contact) in contacts.iter().enumerate() {
            // Each contact is explained by at most the planet whose surface it is closest to
            // (the mixture's dominant term; planets never overlap), so none is double counted.
            let (j, signed) = theta
                .iter()
                .enumerate()
                .map(|(j, th)| (j, surface_error(th, &contact.point)))
                .min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
                .expect("planets");
            res[row] = contact_residual(signed, contact.allowance);
            if let Some(block) = jacobian.as_mut() {
                let h = 1e-4;
                let slope = (contact_residual(signed + h, contact.allowance)
                    - contact_residual(signed - h, contact.allowance))
                    / (2.0 * h);
                let th = &theta[j];
                let distance = (signed + th[2]).max(1e-9);
                block[3 * j * rows + row] = slope * (th[0] - f64::from(contact.point.x)) / distance;
                block[(3 * j + 1) * rows + row] =
                    slope * (th[1] - f64::from(contact.point.y)) / distance;
                block[(3 * j + 2) * rows + row] = -slope;
            }
        }
        (res, jacobian)
    }

    /// One overlap penalty per pair of free planets and per (free, fixed) pair: the depth by which
    /// the disks overlap (`max(0, r_i + r_j - distance)`) over `PENALTY_SIGMA`, with its Jacobian
    /// with respect to the free planets (column-major) if wanted.
    #[cfg(test)]
    fn overlap_rows(
        &self,
        theta: &[[f64; 3]],
        want_jacobian: bool,
    ) -> (Vec<f64>, Option<Vec<f64>>) {
        let k = theta.len();
        let fixed: Vec<[f64; 3]> = self.fixed.iter().map(theta_of).collect();
        let pairs: Vec<(usize, Option<usize>, [f64; 3])> = (0..k)
            .flat_map(|i| {
                let free = (i + 1..k).map(move |j| (i, Some(j), theta[j]));
                free.chain(fixed.iter().map(move |f| (i, None, *f)))
            })
            .collect();
        let rows = pairs.len();
        let mut res = vec![0.0; rows];
        let mut jacobian = want_jacobian.then(|| vec![0.0; rows * 3 * k]);
        for (row, &(i, j, other)) in pairs.iter().enumerate() {
            let a = &theta[i];
            let (dx, dy) = (a[0] - other[0], a[1] - other[1]);
            let distance = dx.hypot(dy);
            let depth = a[2] + other[2] - distance;
            if depth <= 0.0 {
                continue;
            }
            res[row] = depth / PENALTY_SIGMA;
            if let Some(block) = jacobian.as_mut() {
                let (ux, uy) = (dx / distance.max(1e-9), dy / distance.max(1e-9));
                let mut set = |planet: usize, sign: f64| {
                    block[3 * planet * rows + row] = -sign * ux / PENALTY_SIGMA;
                    block[(3 * planet + 1) * rows + row] = -sign * uy / PENALTY_SIGMA;
                    block[(3 * planet + 2) * rows + row] = 1.0 / PENALTY_SIGMA;
                };
                set(i, 1.0);
                if let Some(j) = j {
                    set(j, -1.0);
                }
            }
        }
        (res, jacobian)
    }

    /// The rows not tied to a path, contacts then overlaps, as one column-major block.
    #[cfg(test)]
    fn global_rows(&self, theta: &[[f64; 3]], want_jacobian: bool) -> (Vec<f64>, Option<Vec<f64>>) {
        let (mut res, contacts) = self.contact_rows(theta, want_jacobian);
        let (overlaps, overlap_block) = self.overlap_rows(theta, want_jacobian);
        let (a, b) = (res.len(), overlaps.len());
        res.extend(overlaps);
        let jacobian = contacts.zip(overlap_block).map(|(first, second)| {
            (0..3 * theta.len())
                .flat_map(|c| {
                    first[c * a..(c + 1) * a]
                        .iter()
                        .chain(&second[c * b..(c + 1) * b])
                        .copied()
                })
                .collect()
        });
        (res, jacobian)
    }

    /// Threads one evaluation uses: they only pay off when there is enough work to share
    /// (measured in `diagnose.rs`).
    fn evaluation_threads(&self, k: usize, threads: usize) -> usize {
        let planet_nodes: usize = k * self
            .shots
            .iter()
            .filter_map(|shot| shot.path.as_ref())
            .map(|path| path.nodes.len())
            .sum::<usize>();
        if planet_nodes >= PARALLEL_MIN_PLANET_NODES {
            threads.min(MAX_EVALUATION_THREADS)
        } else {
            1
        }
    }

    fn path_indices(&self) -> Vec<usize> {
        (0..self.shots.len())
            .filter(|&index| self.shots[index].path.is_some())
            .collect()
    }

    #[cfg(test)]
    fn compute(
        &self,
        theta: &[[f64; 3]],
        want_jacobian: bool,
        threads: usize,
    ) -> Option<(DVector<f64>, Option<DMatrix<f64>>)> {
        if self.cancelled.load(Ordering::Relaxed) {
            return None;
        }
        let k = theta.len();
        let threads = self.evaluation_threads(k, threads);
        let workers = if want_jacobian {
            threads
        } else {
            threads.min(k.max(1))
        };
        let mut blocks = par_map(&self.path_indices(), workers, |&index| {
            self.path_block(index, theta, want_jacobian)
        });
        blocks.push(self.global_rows(theta, want_jacobian));
        let total: usize = blocks.iter().map(|(res, _)| res.len()).sum();
        let mut res = Vec::with_capacity(total);
        let mut jacobian = want_jacobian.then(|| DMatrix::zeros(total, 3 * k));
        for (part, block) in blocks {
            if let (Some(jacobian), Some(block)) = (jacobian.as_mut(), block) {
                let rows = part.len();
                for c in 0..3 * k {
                    jacobian
                        .view_mut((res.len(), c), (rows, 1))
                        .copy_from_slice(&block[c * rows..(c + 1) * rows]);
                }
            }
            res.extend(part);
        }
        res.iter()
            .all(|v| v.is_finite())
            .then(|| (DVector::from_vec(res), jacobian))
    }

    /// Rows of every path block with `k` planets.
    fn path_rows(&self, k: usize) -> usize {
        self.path_indices()
            .iter()
            .map(|&index| 2 * self.shots[index].path.as_ref().expect("a path").row_count() + k)
            .sum()
    }

    /// Squared norm of one path's residuals (window residuals + interior penalties), reusing
    /// `field` scratch buffers. `None` if any residual is not finite.
    fn path_residual_norm_squared(
        &self,
        index: usize,
        theta: &[[f64; 3]],
        field: &mut [Vec<f64>; 2],
    ) -> Option<f64> {
        let path = self.shots[index].path.as_ref().expect("a path");
        let r = path.row_count();
        if self.base[index][0].is_empty() {
            for axis in 0..2 {
                field[axis].clear();
                field[axis].resize(r, 0.0);
            }
        } else {
            for axis in 0..2 {
                field[axis].clear();
                field[axis].extend_from_slice(&self.base[index][axis]);
            }
        }
        for th in theta {
            let mass = MASS_PER_RADIUS_CUBED * th[2].powi(3);
            path.add_planet(th[0], th[1], mass, field);
        }
        let mut sum = 0.0;
        for axis in 0..2 {
            path.residual_in_place(axis, &mut field[axis]);
            for &v in &field[axis] {
                if !v.is_finite() {
                    return None;
                }
                sum += v * v;
            }
        }
        for th in theta {
            if !path.may_cross_planet(*th) {
                continue;
            }
            let (_, px, py) = path
                .ticks
                .windows(2)
                .map(|w| {
                    let (a, b) = (w[0], w[1]);
                    let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
                    let t = (((th[0] - a[0]) * ex + (th[1] - a[1]) * ey)
                        / (ex * ex + ey * ey).max(1e-18))
                    .clamp(0.0, 1.0);
                    let (px, py) = (a[0] + t * ex, a[1] + t * ey);
                    ((th[0] - px).powi(2) + (th[1] - py).powi(2), px, py)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .expect("paths have ticks");
            let distance = (th[0] - px).hypot(th[1] - py);
            let value = (th[2] - distance).max(0.0) / PENALTY_SIGMA;
            if !value.is_finite() {
                return None;
            }
            sum += value * value;
        }
        Some(sum)
    }

    /// Squared norm of the global residuals (contacts + overlaps) without allocating.
    fn global_residual_norm_squared(&self, theta: &[[f64; 3]]) -> Option<f64> {
        let contacts: &[Contact] = &self.contacts;
        #[cfg(test)]
        let contacts = if CONTACTS_OFF.load(Ordering::Relaxed) {
            &[]
        } else {
            contacts
        };
        let mut sum = 0.0;
        if theta.is_empty() {
            let v = unexplained_contact();
            sum += contacts.len() as f64 * (v * v);
        } else {
            for contact in contacts {
                let (_, signed) = theta
                    .iter()
                    .enumerate()
                    .map(|(j, th)| (j, surface_error(th, &contact.point)))
                    .min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
                    .expect("planets");
                let v = contact_residual(signed, contact.allowance);
                if !v.is_finite() {
                    return None;
                }
                sum += v * v;
            }
        }
        let k = theta.len();
        for i in 0..k {
            let a = &theta[i];
            for other in &theta[i + 1..] {
                let distance = (a[0] - other[0]).hypot(a[1] - other[1]);
                let depth = a[2] + other[2] - distance;
                if depth > 0.0 {
                    let v = depth / PENALTY_SIGMA;
                    sum += v * v;
                }
            }
            for f in &self.fixed {
                let distance = (a[0] - f.x).hypot(a[1] - f.y);
                let depth = a[2] + f.radius - distance;
                if depth > 0.0 {
                    let v = depth / PENALTY_SIGMA;
                    sum += v * v;
                }
            }
        }
        sum.is_finite().then_some(sum)
    }

    /// Squared norm of the full residual vector without allocating the residual vector.
    pub(super) fn residual_norm_squared(&self, theta: &[[f64; 3]], threads: usize) -> Option<f64> {
        let started = Instant::now();
        let out = self.compute_residual_norm_squared(theta, threads);
        if let Some(stats) = self.stats {
            stats.add(Part::ResidualEval, started.elapsed());
        }
        out
    }

    fn compute_residual_norm_squared(&self, theta: &[[f64; 3]], threads: usize) -> Option<f64> {
        if self.cancelled.load(Ordering::Relaxed) {
            return None;
        }
        let k = theta.len();
        let workers = self.evaluation_threads(k, threads).min(k.max(1));
        let paths = self.path_indices();
        let mut total = 0.0;
        if workers <= 1 {
            let mut field = [Vec::new(), Vec::new()];
            for index in paths {
                total += self.path_residual_norm_squared(index, theta, &mut field)?;
            }
        } else {
            let parts = par_map(&paths, workers, |&index| {
                let mut field = [Vec::new(), Vec::new()];
                self.path_residual_norm_squared(index, theta, &mut field)
            });
            for part in parts {
                total += part?;
            }
        }
        total += self.global_residual_norm_squared(theta)?;
        total.is_finite().then_some(total)
    }

    /// Compact global rows for QR reduction / information: emits only nonzero-Jacobian contact
    /// rows (`slope != 0`) and active overlap rows (`depth > 0`), while summing `chi2` over ALL
    /// contacts and active overlaps. Returns `(active_res, active_block, total_global_chi2)`.
    fn global_rows_compact(&self, theta: &[[f64; 3]]) -> Option<(Vec<f64>, Vec<f64>, f64)> {
        let contacts: &[Contact] = &self.contacts;
        #[cfg(test)]
        let contacts = if CONTACTS_OFF.load(Ordering::Relaxed) {
            &[]
        } else {
            contacts
        };
        let k = theta.len();
        let n = 3 * k;
        let mut total_chi2 = 0.0;
        if k == 0 {
            let v = unexplained_contact();
            total_chi2 += contacts.len() as f64 * (v * v);
            return Some((Vec::new(), Vec::new(), total_chi2));
        }
        // Each active row is either a contact (3 entries for planet j) or an overlap (3 or 6 entries).
        enum ActiveRow {
            Contact {
                res: f64,
                j: usize,
                gx: f64,
                gy: f64,
                gr: f64,
            },
            Overlap {
                res: f64,
                i: usize,
                j: Option<usize>,
                ux: f64,
                uy: f64,
            },
        }
        let mut active: Vec<ActiveRow> = Vec::new();
        for contact in contacts {
            let (j, signed) = theta
                .iter()
                .enumerate()
                .map(|(j, th)| (j, surface_error(th, &contact.point)))
                .min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
                .expect("planets");
            let val = contact_residual(signed, contact.allowance);
            if !val.is_finite() {
                return None;
            }
            total_chi2 += val * val;
            let h = 1e-4;
            let slope = (contact_residual(signed + h, contact.allowance)
                - contact_residual(signed - h, contact.allowance))
                / (2.0 * h);
            if slope != 0.0 {
                let th = &theta[j];
                let distance = (signed + th[2]).max(1e-9);
                active.push(ActiveRow::Contact {
                    res: val,
                    j,
                    gx: slope * (th[0] - f64::from(contact.point.x)) / distance,
                    gy: slope * (th[1] - f64::from(contact.point.y)) / distance,
                    gr: -slope,
                });
            }
        }
        for i in 0..k {
            let a = &theta[i];
            for (offset, other) in theta[i + 1..].iter().enumerate() {
                let (dx, dy) = (a[0] - other[0], a[1] - other[1]);
                let distance = dx.hypot(dy);
                let depth = a[2] + other[2] - distance;
                if depth > 0.0 {
                    let val = depth / PENALTY_SIGMA;
                    total_chi2 += val * val;
                    let d = distance.max(1e-9);
                    active.push(ActiveRow::Overlap {
                        res: val,
                        i,
                        j: Some(i + 1 + offset),
                        ux: dx / d,
                        uy: dy / d,
                    });
                }
            }
            for f in &self.fixed {
                let (dx, dy) = (a[0] - f.x, a[1] - f.y);
                let distance = dx.hypot(dy);
                let depth = a[2] + f.radius - distance;
                if depth > 0.0 {
                    let val = depth / PENALTY_SIGMA;
                    total_chi2 += val * val;
                    let d = distance.max(1e-9);
                    active.push(ActiveRow::Overlap {
                        res: val,
                        i,
                        j: None,
                        ux: dx / d,
                        uy: dy / d,
                    });
                }
            }
        }
        let rows = active.len();
        if rows == 0 {
            return Some((Vec::new(), Vec::new(), total_chi2));
        }
        let mut res = Vec::with_capacity(rows);
        let mut block = vec![0.0; rows * n];
        for (row, item) in active.into_iter().enumerate() {
            match item {
                ActiveRow::Contact {
                    res: v,
                    j,
                    gx,
                    gy,
                    gr,
                } => {
                    res.push(v);
                    block[3 * j * rows + row] = gx;
                    block[(3 * j + 1) * rows + row] = gy;
                    block[(3 * j + 2) * rows + row] = gr;
                }
                ActiveRow::Overlap {
                    res: v,
                    i,
                    j,
                    ux,
                    uy,
                } => {
                    res.push(v);
                    block[3 * i * rows + row] = -ux / PENALTY_SIGMA;
                    block[(3 * i + 1) * rows + row] = -uy / PENALTY_SIGMA;
                    block[(3 * i + 2) * rows + row] = 1.0 / PENALTY_SIGMA;
                    if let Some(j) = j {
                        block[3 * j * rows + row] = ux / PENALTY_SIGMA;
                        block[(3 * j + 1) * rows + row] = uy / PENALTY_SIGMA;
                        block[(3 * j + 2) * rows + row] = 1.0 / PENALTY_SIGMA;
                    }
                }
            }
        }
        Some((res, block, total_chi2))
    }

    /// Compact path block for QR reduction / information: emits the `2 * r` window rows and only
    /// active (`depth > 0`) interior-sample penalty rows, reusing scratch buffers.
    fn path_block_compact(
        &self,
        index: usize,
        theta: &[[f64; 3]],
        field: &mut [Vec<f64>; 2],
        res: &mut Vec<f64>,
        block: &mut Vec<f64>,
        penalties: &mut Vec<(usize, f64, f64, f64)>,
    ) -> Option<f64> {
        let path = self.shots[index].path.as_ref().expect("a path");
        let (r, k) = (path.row_count(), theta.len());
        penalties.clear();
        for (j, th) in theta.iter().enumerate() {
            if !path.may_cross_planet(*th) {
                continue;
            }
            let (_, px, py) = path
                .ticks
                .windows(2)
                .map(|w| {
                    let (a, b) = (w[0], w[1]);
                    let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
                    let t = (((th[0] - a[0]) * ex + (th[1] - a[1]) * ey)
                        / (ex * ex + ey * ey).max(1e-18))
                    .clamp(0.0, 1.0);
                    let (px, py) = (a[0] + t * ex, a[1] + t * ey);
                    ((th[0] - px).powi(2) + (th[1] - py).powi(2), px, py)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .expect("paths have ticks");
            let distance = (th[0] - px).hypot(th[1] - py);
            let depth = th[2] - distance;
            if depth > 0.0 {
                let d = distance.max(1e-9);
                penalties.push((
                    j,
                    depth / PENALTY_SIGMA,
                    -(th[0] - px) / d / PENALTY_SIGMA,
                    -(th[1] - py) / d / PENALTY_SIGMA,
                ));
            }
        }
        let rows = 2 * r + penalties.len();
        if self.base[index][0].is_empty() {
            for axis in 0..2 {
                field[axis].clear();
                field[axis].resize(r, 0.0);
            }
        } else {
            for axis in 0..2 {
                field[axis].clear();
                field[axis].extend_from_slice(&self.base[index][axis]);
            }
        }
        res.resize(rows, 0.0);
        block.resize(rows * 3 * k, 0.0);
        if !penalties.is_empty() {
            for c in 0..3 * k {
                block[c * rows + 2 * r..(c + 1) * rows].fill(0.0);
            }
        }
        for (j, th) in theta.iter().enumerate() {
            let mass = MASS_PER_RADIUS_CUBED * th[2].powi(3);
            let (cx, rest) = block[3 * j * rows..].split_at_mut(rows);
            let (cy, rest) = rest.split_at_mut(rows);
            let cr = &mut rest[..rows];
            let (xx, xy_tail) = cx.split_at_mut(r);
            let (yx, yy_tail) = cy.split_at_mut(r);
            let (rx, ry_tail) = cr.split_at_mut(r);
            path.add_planet_and_whitened_jacobian(
                *th,
                mass,
                3.0 / th[2],
                field,
                [
                    xx,
                    &mut xy_tail[..r],
                    yx,
                    &mut yy_tail[..r],
                    rx,
                    &mut ry_tail[..r],
                ],
            );
        }
        for axis in 0..2 {
            path.residual(axis, &field[axis], &mut res[axis * r..(axis + 1) * r]);
        }
        for (idx, &(j, value, gx, gy)) in penalties.iter().enumerate() {
            let row = 2 * r + idx;
            res[row] = value;
            block[3 * j * rows + row] = gx;
            block[(3 * j + 1) * rows + row] = gy;
            block[(3 * j + 2) * rows + row] = 1.0 / PENALTY_SIGMA;
        }
        let mut path_chi2 = 0.0;
        for &v in res.iter() {
            if !v.is_finite() {
                return None;
            }
            path_chi2 += v * v;
        }
        Some(path_chi2)
    }

    /// Deterministic path groups partitioned by row count (independent of `threads`).
    fn path_groups(&self, k: usize) -> Vec<Vec<usize>> {
        let paths = self.path_indices();
        let rows_of =
            |index: usize| 2 * self.shots[index].path.as_ref().expect("a path").row_count() + k;
        let total: usize = paths.iter().map(|&index| rows_of(index)).sum();
        let target = total.div_ceil(REDUCTION_GROUPS).max(1);
        let mut groups: Vec<Vec<usize>> = Vec::new();
        let mut rows = target;
        for &index in &paths {
            if rows >= target {
                groups.push(Vec::new());
                rows = 0;
            }
            groups.last_mut().expect("pushed").push(index);
            rows += rows_of(index);
        }
        groups
    }

    /// The path blocks' Jacobians (chained to `u` when given, else with respect to `theta`) folded
    /// into triangles: consecutive paths grouped by rows (from the data alone, so the result does
    /// not depend on `threads`), each group on its own thread. Also returns the deterministic sum
    /// of squared path residuals. `None` if a residual is not finite.
    fn triangles(
        &self,
        theta: &[[f64; 3]],
        u: Option<&DVector<f64>>,
        threads: usize,
    ) -> Option<(Vec<Triangle>, f64)> {
        let (k, n) = (theta.len(), 3 * theta.len());
        let threads = self.evaluation_threads(k, threads);
        let groups = self.path_groups(k);
        let group_results = par_map(&groups, threads, |group| {
            let mut folder = Folder::new(n);
            let mut field = [Vec::new(), Vec::new()];
            let mut res = Vec::new();
            let mut block = Vec::new();
            let mut penalties = Vec::new();
            let mut group_chi2 = 0.0;
            for &index in group {
                let path_chi2 = self.path_block_compact(
                    index,
                    theta,
                    &mut field,
                    &mut res,
                    &mut block,
                    &mut penalties,
                )?;
                group_chi2 += path_chi2;
                if let Some(u) = u {
                    self.chain(theta, u, &mut block, res.len());
                }
                folder.add_dense(&block, &res);
            }
            Some((folder.finish(), group_chi2))
        });
        let mut triangles = Vec::new();
        let mut chi2 = 0.0;
        for item in group_results {
            let (tri, group_chi2) = item?;
            if let Some(tri) = tri {
                triangles.push(tri);
            }
            chi2 += group_chi2;
        }
        Some((triangles, chi2))
    }

    /// `J^T J` with respect to `theta` and `chi2` in a single pass via direct blocked GEMM
    /// (`J_block^T * J_block`) per deterministic path group, avoiding Householder QR and `R^T R`.
    fn information_and_chi2(
        &self,
        theta: &[[f64; 3]],
        threads: usize,
    ) -> Option<(DMatrix<f64>, f64)> {
        let (k, n) = (theta.len(), 3 * theta.len());
        let threads = self.evaluation_threads(k, threads);
        let groups = self.path_groups(k);
        let flush_rows = (4 * n).max(256);
        let group_results = par_map(&groups, threads, |group| {
            let mut group_info = DMatrix::zeros(n, n);
            let mut field = [Vec::new(), Vec::new()];
            let mut res = Vec::new();
            let mut block = Vec::new();
            let mut penalties = Vec::new();
            let mut cols: Vec<Vec<f64>> = vec![Vec::new(); n];
            let mut flat = Vec::new();
            let mut buf_rows = 0usize;
            let mut group_chi2 = 0.0;
            let flush = |cols: &mut [Vec<f64>],
                         flat: &mut Vec<f64>,
                         buf_rows: &mut usize,
                         info: &mut DMatrix<f64>| {
                if *buf_rows == 0 {
                    return;
                }
                let m = *buf_rows;
                flat.clear();
                flat.reserve(m * n);
                for col in cols.iter_mut() {
                    flat.extend_from_slice(col);
                    col.clear();
                }
                let view = DMatrixView::from_slice(flat, m, n);
                info.gemm_tr(1.0, &view, &view, 1.0);
                *buf_rows = 0;
            };
            for &index in group {
                let path_chi2 = self.path_block_compact(
                    index,
                    theta,
                    &mut field,
                    &mut res,
                    &mut block,
                    &mut penalties,
                )?;
                group_chi2 += path_chi2;
                let rows = res.len();
                if rows == 0 {
                    continue;
                }
                if rows >= 128 {
                    let view = DMatrixView::from_slice(&block[..rows * n], rows, n);
                    group_info.gemm_tr(1.0, &view, &view, 1.0);
                } else {
                    for (c, col) in cols.iter_mut().enumerate() {
                        col.extend_from_slice(&block[c * rows..(c + 1) * rows]);
                    }
                    buf_rows += rows;
                    if buf_rows >= flush_rows {
                        flush(&mut cols, &mut flat, &mut buf_rows, &mut group_info);
                    }
                }
            }
            flush(&mut cols, &mut flat, &mut buf_rows, &mut group_info);
            Some((group_info, group_chi2))
        });
        let mut information = DMatrix::zeros(n, n);
        let mut chi2 = 0.0;
        for item in group_results {
            let (group_info, group_chi2) = item?;
            information += group_info;
            chi2 += group_chi2;
        }
        let (res, block, global_chi2) = self.global_rows_compact(theta)?;
        chi2 += global_chi2;
        if !res.is_empty() {
            let global = DMatrixView::from_slice(&block, res.len(), n);
            information.gemm_tr(1.0, &global, &global, 1.0);
        }
        Some((information, chi2))
    }

    /// `J^T J` with respect to `theta`, from the folded path triangles (`R^T R` each) and the
    /// global rows, without forming `J`.
    #[cfg(test)]
    fn information(&self, theta: &[[f64; 3]], threads: usize) -> Option<DMatrix<f64>> {
        self.information_and_chi2(theta, threads)
            .map(|(info, _)| info)
    }

    /// The pivoted QR of the Jacobian with respect to the logistic coordinates `u` (of `theta`)
    /// and `Q^T` of the residuals, without forming the full Jacobian: the path blocks folded into
    /// triangles (`triangles`), then the triangles and the contact and overlap rows reduced last.
    /// `None` if cancelled or a residual is not finite.
    #[cfg(test)]
    fn reduce(&self, theta: &[[f64; 3]], u: &DVector<f64>, threads: usize) -> Option<Reduced> {
        self.reduce_inner(theta, u, threads, false).map(|(r, _)| r)
    }

    fn reduce_inner(
        &self,
        theta: &[[f64; 3]],
        u: &DVector<f64>,
        threads: usize,
        want_cache: bool,
    ) -> Option<(Reduced, Option<CachedReduce>)> {
        if self.cancelled.load(Ordering::Relaxed) {
            return None;
        }
        let k = theta.len();
        let (n, total) = (3 * k, self.path_rows(k));
        let (triangles, _) = self.triangles(theta, Some(u), threads)?;
        let (res, mut block, _) = self.global_rows_compact(theta)?;
        if !res.is_empty() {
            self.chain(theta, u, &mut block, res.len());
        }
        let cached = if want_cache && self.fixed.is_empty() && k > 0 && Self::all_interior(u) {
            Some(CachedReduce {
                theta: theta.to_vec(),
                u: u.clone(),
                triangles: triangles.clone(),
                global_block: block.clone(),
                global_rows: res.len(),
            })
        } else {
            None
        };
        let global_total = self.contacts.len() + k * k.saturating_sub(1) / 2 + k * self.fixed.len();
        Some((
            Reduced::new(triangles, &block, &res, n, total + global_total),
            cached,
        ))
    }

    /// Whether every logistic coordinate is far enough inside `(0, 1)` that `D(u)^{-1}` is
    /// well-conditioned (`sigmoid(v) * (1 - sigmoid(v)) >= 1e-3`).
    fn all_interior(u: &DVector<f64>) -> bool {
        u.iter().all(|&v| {
            let s = 1.0 / (1.0 + (-v).exp());
            s * (1.0 - s) >= 1e-3
        })
    }

    /// Reconstruct `J_theta^T J_theta = D(u)^{-T} (sum R_t^T R_t + J_global_u^T J_global_u) D(u)^{-1}`
    /// from the last `reduce_inner` call when `theta` is within `1e-3` of the cached point.
    fn information_from_cached(
        &self,
        theta: &[[f64; 3]],
        cached: &CachedReduce,
    ) -> Option<DMatrix<f64>> {
        let k = theta.len();
        if k == 0 || k != cached.theta.len() {
            return None;
        }
        let max_dtheta = theta
            .iter()
            .zip(&cached.theta)
            .flat_map(|(a, b)| (0..3).map(move |i| (a[i] - b[i]).abs()))
            .fold(0.0, f64::max);
        if max_dtheta > 1e-3 {
            return None;
        }
        let n = 3 * k;
        let mut h = DMatrix::zeros(n, n);
        for tri in &cached.triangles {
            let view = DMatrixView::from_slice(&tri.r, n, n);
            h.gemm_tr(1.0, &view, &view, 1.0);
        }
        if cached.global_rows > 0 {
            let g = DMatrixView::from_slice(&cached.global_block, cached.global_rows, n);
            h.gemm_tr(1.0, &g, &g, 1.0);
        }
        let sigmoid = |v: f64| 1.0 / (1.0 + (-v).exp());
        for (j, th) in cached.theta.iter().enumerate() {
            let (ux, uy, ur) = (cached.u[3 * j], cached.u[3 * j + 1], cached.u[3 * j + 2]);
            let (sx, sy, sr) = (sigmoid(ux), sigmoid(uy), sigmoid(ur));
            let e = (RADIUS_RANGE.1 - RADIUS_RANGE.0) * sr * (1.0 - sr);
            let a = (self.world.battlefield_width - 2.0 * th[2]) * sx * (1.0 - sx);
            let b = (self.world.battlefield_height - 2.0 * th[2]) * sy * (1.0 - sy);
            let c = (1.0 - 2.0 * sx) * e;
            let d = (1.0 - 2.0 * sy) * e;
            let (inv_a, inv_b, inv_e) = (1.0 / a, 1.0 / b, 1.0 / e);
            let (kx, ky) = (-c * inv_a * inv_e, -d * inv_b * inv_e);
            let base = 3 * j;
            for col in 0..n {
                let (hx, hy, hr) = (h[(base, col)], h[(base + 1, col)], h[(base + 2, col)]);
                h[(base, col)] = hx * inv_a;
                h[(base + 1, col)] = hy * inv_b;
                h[(base + 2, col)] = kx * hx + ky * hy + inv_e * hr;
            }
            for row in 0..n {
                let (hx, hy, hr) = (h[(row, base)], h[(row, base + 1)], h[(row, base + 2)]);
                h[(row, base)] = hx * inv_a;
                h[(row, base + 1)] = hy * inv_b;
                h[(row, base + 2)] = kx * hx + ky * hy + inv_e * hr;
            }
        }
        for j in 0..n {
            for i in 0..j {
                let sym = 0.5 * (h[(i, j)] + h[(j, i)]);
                h[(i, j)] = sym;
                h[(j, i)] = sym;
            }
        }
        Some(h)
    }

    /// Chains a column-major Jacobian block (`rows` rows) with respect to `theta` to the logistic
    /// coordinates `u`: x and y depend on their own coordinate and, through the bounds, on the
    /// radius coordinate.
    fn chain(&self, theta: &[[f64; 3]], u: &DVector<f64>, block: &mut [f64], rows: usize) {
        let sigmoid = |v: f64| 1.0 / (1.0 + (-v).exp());
        for (j, th) in theta.iter().enumerate() {
            let (ux, uy, ur) = (u[3 * j], u[3 * j + 1], u[3 * j + 2]);
            let radius_slope =
                (RADIUS_RANGE.1 - RADIUS_RANGE.0) * sigmoid(ur) * (1.0 - sigmoid(ur));
            let dx_dux =
                (self.world.battlefield_width - 2.0 * th[2]) * sigmoid(ux) * (1.0 - sigmoid(ux));
            let dy_duy =
                (self.world.battlefield_height - 2.0 * th[2]) * sigmoid(uy) * (1.0 - sigmoid(uy));
            let dx_dur = (1.0 - 2.0 * sigmoid(ux)) * radius_slope;
            let dy_dur = (1.0 - 2.0 * sigmoid(uy)) * radius_slope;
            let (jx, rest) = block[3 * j * rows..].split_at_mut(rows);
            let (jy, rest) = rest.split_at_mut(rows);
            let jr = &mut rest[..rows];
            for i in 0..rows {
                let (x, y, r) = (jx[i], jy[i], jr[i]);
                jx[i] = x * dx_dux;
                jy[i] = y * dy_duy;
                jr[i] = x * dx_dur + y * dy_dur + r * radius_slope;
            }
        }
    }

    /// Whether no two planets of `theta`, nor one of `theta` and a fixed planet, overlap by
    /// `OVERLAP_TOLERANCE` or more. `refine` only accepts steps to such points.
    pub fn feasible(&self, theta: &[[f64; 3]]) -> bool {
        !any_overlap(theta)
            && !theta
                .iter()
                .any(|a| self.fixed.iter().any(|f| overlapping(a, &theta_of(f))))
    }

    /// Chi-square.
    pub fn chi2(&self, theta: &[[f64; 3]]) -> Option<f64> {
        self.residual_norm_squared(theta, 1)
    }

    /// Exact leave-one-out chi-square increases `chi2(theta \ {i}) - chi2(theta)` for every planet
    /// `i` in `0..theta.len()` in `O(K)` planet-field passes (uses linearity of gravity and
    /// whitening plus exact updates for interior, contact and overlap penalties). Requires no
    /// fixed planets. Returns `None` if cancelled or if the full map has a non-finite residual.
    pub fn leave_one_out_chi2_deltas(&self, theta: &[[f64; 3]]) -> Option<Vec<Option<f64>>> {
        debug_assert!(self.fixed.is_empty());
        if self.cancelled.load(Ordering::Relaxed) {
            return None;
        }
        let k = theta.len();
        if k == 0 {
            return Some(Vec::new());
        }
        let started = Instant::now();
        let planets: Vec<Planet> = theta.iter().map(|t| planet_at(*t)).collect();
        let mut deltas = vec![0.0_f64; k];
        let mut valid = vec![true; k];
        for shot in self.shots {
            let Some(path) = &shot.path else { continue };
            let r = path.row_count();
            let mut fields: Vec<[Vec<f64>; 2]> = Vec::with_capacity(k);
            let mut total = [vec![0.0; r], vec![0.0; r]];
            for p in &planets {
                let mut f = [vec![0.0; r], vec![0.0; r]];
                path.add_planet(p.x, p.y, p.mass, &mut f);
                for axis in 0..2 {
                    for (t, &v) in total[axis].iter_mut().zip(&f[axis]) {
                        *t += v;
                    }
                }
                fields.push(f);
            }
            let mut res_full = [vec![0.0; r], vec![0.0; r]];
            for axis in 0..2 {
                path.residual(axis, &total[axis], &mut res_full[axis]);
                if !res_full[axis].iter().all(|v| v.is_finite()) {
                    return None;
                }
            }
            for (i, f) in fields.iter_mut().enumerate() {
                if !valid[i] {
                    continue;
                }
                for axis in 0..2 {
                    let wi = &mut f[axis];
                    path.whiten(axis, wi);
                    let mut d_axis = 0.0;
                    for (&rf, &w) in res_full[axis].iter().zip(wi.iter()) {
                        if !(rf + w).is_finite() {
                            valid[i] = false;
                            break;
                        }
                        d_axis += w * (2.0 * rf + w);
                    }
                    if !valid[i] {
                        break;
                    }
                    deltas[i] += d_axis;
                }
                if !valid[i] {
                    continue;
                }
                let th = &theta[i];
                if path.may_cross_planet(*th) {
                    let (_, px, py) = path
                        .ticks
                        .windows(2)
                        .map(|w| {
                            let (a, b) = (w[0], w[1]);
                            let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
                            let t = (((th[0] - a[0]) * ex + (th[1] - a[1]) * ey)
                                / (ex * ex + ey * ey).max(1e-18))
                            .clamp(0.0, 1.0);
                            let (px, py) = (a[0] + t * ex, a[1] + t * ey);
                            ((th[0] - px).powi(2) + (th[1] - py).powi(2), px, py)
                        })
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .expect("paths have ticks");
                    let distance = (th[0] - px).hypot(th[1] - py);
                    let value = (th[2] - distance).max(0.0) / PENALTY_SIGMA;
                    deltas[i] -= value * value;
                }
            }
        }
        let contacts: &[Contact] = &self.contacts;
        #[cfg(test)]
        let contacts = if CONTACTS_OFF.load(Ordering::Relaxed) {
            &[]
        } else {
            contacts
        };
        for contact in contacts {
            let mut best1: Option<(usize, f64)> = None;
            let mut best2: Option<f64> = None;
            for (j, th) in theta.iter().enumerate() {
                let signed = surface_error(th, &contact.point);
                let abs_s = signed.abs();
                if best1.is_none_or(|(_, s1)| abs_s.total_cmp(&s1.abs()).is_lt()) {
                    best2 = best1.map(|(_, s1)| s1);
                    best1 = Some((j, signed));
                } else if best2.is_none_or(|s2| abs_s.total_cmp(&s2.abs()).is_lt()) {
                    best2 = Some(signed);
                }
            }
            if let Some((j1, s1)) = best1 {
                let r1 = contact_residual(s1, contact.allowance);
                let r2 = match best2 {
                    Some(s2) => contact_residual(s2, contact.allowance),
                    None => unexplained_contact(),
                };
                if !r1.is_finite() {
                    return None;
                }
                if !r2.is_finite() {
                    valid[j1] = false;
                } else {
                    deltas[j1] += r2 * r2 - r1 * r1;
                }
            }
        }
        for a in 0..k {
            let pa = &theta[a];
            for b in a + 1..k {
                let pb = &theta[b];
                let depth = pa[2] + pb[2] - (pa[0] - pb[0]).hypot(pa[1] - pb[1]);
                if depth > 0.0 {
                    let pen = depth / PENALTY_SIGMA;
                    let pen2 = pen * pen;
                    deltas[a] -= pen2;
                    deltas[b] -= pen2;
                }
            }
        }
        if let Some(stats) = self.stats {
            stats.add(Part::ResidualEval, started.elapsed());
        }
        Some(
            deltas
                .into_iter()
                .zip(valid)
                .map(|(d, ok)| (ok && d.is_finite()).then_some(d))
                .collect(),
        )
    }

    /// Gravity fit alone, with the same rows and whitening as the joint fit.
    pub(super) fn trajectory_chi2(&self, theta: &[[f64; 3]]) -> f64 {
        let start = Instant::now();
        let mut chi2 = 0.0;
        for (index, shot) in self.shots.iter().enumerate() {
            let Some(path) = &shot.path else { continue };
            let field = self.field(index, path, theta);
            let mut residual = vec![0.0; path.row_count()];
            for (axis, values) in field.iter().enumerate() {
                path.residual(axis, values, &mut residual);
                chi2 += residual.iter().map(|r| r * r).sum::<f64>();
            }
        }
        if let Some(stats) = self.stats {
            stats.add(Part::ResidualEval, start.elapsed());
        }
        chi2
    }

    /// Whether every planet lies inside the radius range and the battlefield, shrunk by `margin`.
    pub fn in_bounds(&self, theta: &[[f64; 3]], margin: f64) -> bool {
        theta.iter().all(|th| {
            let r = th[2];
            (RADIUS_RANGE.0 + margin..=RADIUS_RANGE.1 - margin).contains(&r)
                && th[0] >= r + margin
                && th[0] <= self.world.battlefield_width - r - margin
                && th[1] >= r + margin
                && th[1] <= self.world.battlefield_height - r - margin
        })
    }

    /// Logistic coordinates keep each centre in the battlefield and each radius in range.
    fn decode(&self, u: &DVector<f64>) -> Vec<[f64; 3]> {
        let sigmoid = |v: f64| 1.0 / (1.0 + (-v).exp());
        u.as_slice()
            .chunks(3)
            .map(|c| {
                let radius = RADIUS_RANGE.0 + (RADIUS_RANGE.1 - RADIUS_RANGE.0) * sigmoid(c[2]);
                [
                    radius + (self.world.battlefield_width - 2.0 * radius) * sigmoid(c[0]),
                    radius + (self.world.battlefield_height - 2.0 * radius) * sigmoid(c[1]),
                    radius,
                ]
            })
            .collect()
    }

    fn encode(&self, theta: &[[f64; 3]]) -> DVector<f64> {
        let logit = |v: f64| {
            let v = v.clamp(1e-6, 1.0 - 1e-6);
            (v / (1.0 - v)).ln()
        };
        DVector::from_iterator(
            3 * theta.len(),
            theta.iter().flat_map(|th| {
                let r = th[2];
                [
                    logit((th[0] - r) / (self.world.battlefield_width - 2.0 * r)),
                    logit((th[1] - r) / (self.world.battlefield_height - 2.0 * r)),
                    logit((r - RADIUS_RANGE.0) / (RADIUS_RANGE.1 - RADIUS_RANGE.0)),
                ]
            }),
        )
    }

    /// Local minimum from `start`, or the best point reached when the deadline passes (never worse
    /// than `start`: `Lm` remembers the lowest-norm point it evaluated, because the optimizer
    /// leaves its last, possibly worse, trial step as the parameters when it is interrupted).
    /// `None` if cancelled or the model cannot be evaluated at the result. Running out of patience
    /// is not a failure: the iterate is still a valid point and is scored by its evidence like any
    /// other.
    pub fn refine(&self, start: &[[f64; 3]], budget: &Budget) -> Option<(Vec<[f64; 3]>, f64)> {
        self.refine_once(start, budget)
            .map(|refined| (refined.theta, refined.chi2))
    }

    /// `refine` that also tells whether the refinement was cut (deadline, pre-emption or
    /// cancellation) rather than ended (converged, stuck, out of patience or of evaluations).
    pub fn refine_once(&self, start: &[[f64; 3]], budget: &Budget) -> Option<Refined> {
        let mut refinement = Refinement::new(self, start);
        self.advance(&mut refinement, budget);
        if self.cancelled.load(Ordering::Relaxed) {
            return None;
        }
        let (theta, chi2) = if let Some((norm, ref u)) = refinement.best {
            (self.decode(u), norm * norm)
        } else {
            let theta = refinement.theta(self, start);
            let chi2 = self.chi2(&theta)?;
            (theta, chi2)
        };
        Some(Refined {
            theta,
            chi2,
            cut: !refinement.finished(),
        })
    }

    /// Continues `refinement` (on this fit's rows) until it ends or is cut; `budget.evaluations`
    /// bounds its evaluations over every call. A cut one continues exactly where it stopped, so a
    /// refinement cut any number of times on the same rows ends at the point of an uncut one.
    pub fn advance(&self, refinement: &mut Refinement, budget: &Budget) {
        self.advance_inner(refinement, budget, false);
    }

    /// As `advance`, but hitting `budget.evaluations` interrupts the solver rather than marking it
    /// finished, so a multi-slice refinement resumes with its QR factor, scaling and trust region.
    pub fn advance_slice(&self, refinement: &mut Refinement, budget: &Budget) {
        self.advance_inner(refinement, budget, true);
    }

    fn advance_inner(&self, refinement: &mut Refinement, budget: &Budget, slice_bounded: bool) {
        let started = Instant::now();
        let mut problem = Lm {
            fit: self,
            best: refinement.best.take(),
            budget,
            used: refinement.used,
            first: refinement.used,
            cut: false,
            converged: false,
            slice_bounded,
            last_factor: refinement.last_factor.take(),
            last_norm: refinement.last_norm,
            trials_since_factor: refinement.trials_since_factor,
            small_steps: refinement.small_steps,
            cached_reduce: refinement.cached_reduce.take(),
        };
        lm::resume(&mut problem, &mut refinement.lm, LM_PATIENCE);
        refinement.best = problem.best;
        refinement.used = problem.used;
        refinement.last_factor = problem.last_factor;
        refinement.last_norm = problem.last_norm;
        refinement.trials_since_factor = problem.trials_since_factor;
        refinement.small_steps = problem.small_steps;
        refinement.cached_reduce = problem.cached_reduce;
        if let Some(stats) = self.stats {
            stats.add(Part::LmSolve, started.elapsed());
        }
    }

    /// Laplace evidence and covariance at `theta` (all planets free, none fixed); one evaluation
    /// may use `threads`.
    pub fn evidence(&self, theta: &[[f64; 3]], threads: usize) -> Option<Evidence> {
        let started = Instant::now();
        let out = self.laplace(theta, threads, true, None);
        if let Some(stats) = self.stats {
            stats.add(Part::Evidence, started.elapsed());
        }
        out
    }

    /// Laplace evidence and covariance at `theta` immediately after `refinement` finished on the
    /// same `Fit`, reusing the unchained QR triangles when `theta` is interior and within `1e-3`.
    pub fn evidence_after(
        &self,
        theta: &[[f64; 3]],
        refinement: &Refinement,
        threads: usize,
    ) -> Option<Evidence> {
        let started = Instant::now();
        let out = self.laplace(theta, threads, true, Some(refinement));
        if let Some(stats) = self.stats {
            stats.add(Part::Evidence, started.elapsed());
        }
        out
    }

    /// Laplace log-evidence only at `theta` (skips posterior covariance inversion and
    /// identifiability classification when only model comparison is needed).
    pub fn log_evidence(&self, theta: &[[f64; 3]], threads: usize) -> Option<f64> {
        let started = Instant::now();
        let out = self
            .laplace(theta, threads, false, None)
            .map(|e| e.log_evidence);
        if let Some(stats) = self.stats {
            stats.add(Part::Evidence, started.elapsed());
        }
        out
    }

    /// Laplace log-evidence at `theta` immediately after an optional `refinement` on the same
    /// `Fit`, reusing the unchained QR triangles when applicable.
    pub fn log_evidence_after(
        &self,
        theta: &[[f64; 3]],
        refinement: Option<&Refinement>,
        threads: usize,
    ) -> Option<f64> {
        let started = Instant::now();
        let out = self
            .laplace(theta, threads, false, refinement)
            .map(|e| e.log_evidence);
        if let Some(stats) = self.stats {
            stats.add(Part::Evidence, started.elapsed());
        }
        out
    }

    fn laplace(
        &self,
        theta: &[[f64; 3]],
        threads: usize,
        need_covariance: bool,
        refinement: Option<&Refinement>,
    ) -> Option<Evidence> {
        debug_assert!(self.fixed.is_empty());
        if self.cancelled.load(Ordering::Relaxed) {
            return None;
        }
        let k = theta.len();
        if k == 0 {
            let chi2 = self.residual_norm_squared(theta, threads)?;
            return Some(Evidence {
                log_evidence: -0.5 * chi2,
                covariance: None,
                identifiability: Vec::new(),
            });
        }
        let covariance_started = Instant::now();
        let reused = refinement.and_then(|r| {
            let (norm, u) = r.best.as_ref()?;
            let cached = r.cached_reduce.as_ref()?;
            if self.decode(u) != theta {
                return None;
            }
            let info = self.information_from_cached(theta, cached)?;
            Some((info, norm * norm))
        });
        let (information, chi2) = match reused {
            Some(pair) => pair,
            None => {
                let pair = self.information_and_chi2(theta, threads)?;
                if let Some(stats) = self.stats {
                    stats.add(Part::JacobianEval, covariance_started.elapsed());
                }
                pair
            }
        };
        // Gaussian prior as wide as a uniform one over the allowed ranges.
        let prior_sd = |i: usize| {
            [
                self.world.battlefield_width,
                self.world.battlefield_height,
                RADIUS_RANGE.1 - RADIUS_RANGE.0,
            ][i % 3]
                / 12f64.sqrt()
        };
        let scaled = DMatrix::from_fn(3 * k, 3 * k, |i, j| {
            information[(i, j)] * prior_sd(i) * prior_sd(j) + if i == j { 1.0 } else { 0.0 }
        });
        let occam: f64 = scaled
            .cholesky()
            .map(|c| (0..3 * k).map(|i| c.l()[(i, i)].ln()).sum())?;
        let log_evidence = -0.5 * chi2 - occam - k as f64 * PLANET_PRIOR_ODDS.ln();
        if !need_covariance {
            if let Some(stats) = self.stats {
                stats.add(Part::Covariance, covariance_started.elapsed());
            }
            return log_evidence.is_finite().then_some(Evidence {
                log_evidence,
                covariance: None,
                identifiability: Vec::new(),
            });
        }
        // The posterior covariance under the same Gaussian prior, `(H / c + S^-2)^-1` with the
        // likelihood inflated by `c` when the residuals exceed what the noise model expects: always
        // defined, and close to the prior where the data say little. Per planet, whether the data
        // or the prior determine it, and whether it sits at a bound (where the Gaussian
        // approximation does not hold).
        let dof = (self.data_rows() as f64 - 3.0 * k as f64).max(1.0);
        let inflation = (chi2 / dof).max(1.0);
        let posterior = DMatrix::from_fn(3 * k, 3 * k, |i, j| {
            information[(i, j)] * prior_sd(i) * prior_sd(j) / inflation
                + if i == j { 1.0 } else { 0.0 }
        });
        let covariance = posterior.cholesky().map(|c| c.inverse()).map(|scaled| {
            DMatrix::from_fn(3 * k, 3 * k, |i, j| {
                scaled[(i, j)] * prior_sd(i) * prior_sd(j)
            })
        });
        let identifiability = covariance.as_ref().map(|covariance| {
            (0..k)
                .map(|j| {
                    if !self.in_bounds(&theta[j..=j], BOUND_MARGIN) {
                        Identifiability::AtBound
                    } else if (0..3).all(|p| {
                        let i = 3 * j + p;
                        covariance[(i, i)].sqrt() <= IDENTIFIED_SD_FRACTION * prior_sd(i)
                    }) {
                        Identifiability::Identified
                    } else {
                        Identifiability::PriorDominated
                    }
                })
                .collect()
        });
        if let Some(stats) = self.stats {
            stats.add(Part::Covariance, covariance_started.elapsed());
        }
        log_evidence.is_finite().then_some(Evidence {
            log_evidence,
            covariance,
            identifiability: identifiability.unwrap_or_default(),
        })
    }

    /// Observed rows ordered by how far the model leaves them unexplained.
    pub fn unexplained(&self, theta: &[[f64; 3]]) -> Vec<Unexplained> {
        let mut out = Vec::new();
        for (index, shot) in self.shots.iter().enumerate() {
            let Some(path) = &shot.path else { continue };
            let r = path.row_count();
            let field = self.field(index, path, theta);
            let (mut raw, mut white) = ([vec![0.0; r], vec![0.0; r]], [vec![0.0; r], vec![0.0; r]]);
            for axis in 0..2 {
                path.raw_residual(axis, 0, &field[axis], &mut raw[axis]);
                white[axis].copy_from_slice(&raw[axis]);
                path.whiten(axis, &mut white[axis]);
            }
            for i in 0..r {
                out.push(Unexplained {
                    shot: index,
                    position: path.center(i),
                    acceleration: [raw[0][i], raw[1][i]],
                    significance: white[0][i].hypot(white[1][i]),
                });
            }
        }
        out.sort_by(|a, b| b.significance.total_cmp(&a.significance));
        out
    }
}

/// The result of `Fit::refine_once`.
pub(super) struct Refined {
    pub theta: Vec<[f64; 3]>,
    pub chi2: f64,
    /// Cut by the deadline, a pre-emption or cancellation before it ended.
    pub cut: bool,
}

struct CachedReduce {
    theta: Vec<[f64; 3]>,
    u: DVector<f64>,
    triangles: Vec<Triangle>,
    global_block: Vec<f64>,
    global_rows: usize,
}

/// A refinement that can be cut and continued later (`Fit::advance`): the solver's state, the
/// best point evaluated on the current rows and the evaluations spent.
pub(super) struct Refinement {
    lm: lm::State,
    /// Lowest residual norm evaluated on the current rows and its parameters.
    best: Option<(f64, DVector<f64>)>,
    /// Evaluations so far (`Budget::evaluations` bounds them).
    pub used: u64,
    /// `(chi2, theta)` at the last Jacobian factorization, for physical convergence stopping.
    last_factor: Option<(f64, Vec<[f64; 3]>)>,
    /// Residual norm of the most recently evaluated feasible point.
    last_norm: Option<f64>,
    /// Residual evaluations since the last Jacobian factorization (1 means the first step was accepted).
    trials_since_factor: u32,
    /// Consecutive accepted un-rejected steps below the physical convergence tolerance.
    small_steps: u8,
    /// Unchained QR triangles from the latest `reduce_inner` call on the current rows.
    cached_reduce: Option<CachedReduce>,
}

impl Refinement {
    pub fn new(fit: &Fit, start: &[[f64; 3]]) -> Self {
        Self {
            lm: lm::State::new(fit.encode(start)),
            best: None,
            used: 0,
            last_factor: None,
            last_norm: None,
            trials_since_factor: 0,
            small_steps: 0,
            cached_reduce: None,
        }
    }

    /// Whether the solver has ended (it is not merely cut).
    pub fn finished(&self) -> bool {
        self.lm.finished()
    }

    /// With no accepted evaluation, even roundoff can put the decoded
    /// start across the hard overlap limit. Keep the known feasible map.
    pub fn theta(&self, fit: &Fit, fallback: &[[f64; 3]]) -> Vec<[f64; 3]> {
        if let Some((_, u)) = &self.best {
            return fit.decode(u);
        }
        let theta = fit.decode(&self.lm.x);
        if fit.feasible(&theta) {
            theta
        } else {
            fallback.to_vec()
        }
    }

    /// The rows changed: the refinement continues from `start` (its planet `j` the old planet
    /// `order[j]`, possibly moved; every planet kept) on the new rows
    /// (`lm::State::problem_changed`), with its scaling and evaluation count.
    pub fn rows_changed(&mut self, fit: &Fit, start: &[[f64; 3]], order: &[usize]) {
        self.best = None;
        self.last_factor = None;
        self.last_norm = None;
        self.trials_since_factor = 0;
        self.small_steps = 0;
        self.cached_reduce = None;
        self.lm.problem_changed(order, 3);
        self.lm.x = fit.encode(start);
    }
}

/// Physical stopping tolerances for LM refinement: once an un-rejected Gauss-Newton step changes
/// every planet coordinate by less than `LM_XTOL` world units and reduces `chi2` by less than
/// `LM_FTOL_REL * max(chi2, 1)` (and `LM_FTOL_ABS`), further iterations only polish sub-pixel
/// noise toward machine epsilon (`30 * f64::EPSILON`).
const LM_XTOL: f64 = 5e-4;
const LM_FTOL_REL: f64 = 1e-6;
const LM_FTOL_ABS: f64 = 1e-3;

struct Lm<'a> {
    fit: &'a Fit<'a>,
    /// Lowest residual norm evaluated so far and its parameters.
    best: Option<(f64, DVector<f64>)>,
    budget: &'a Budget,
    /// Evaluations of this refinement so far, and before this call.
    used: u64,
    first: u64,
    /// The last refused evaluation was a cut (time, pre-emption or cancellation), not the end of
    /// the evaluation budget.
    cut: bool,
    /// Stopped early because the accepted step satisfied physical convergence tolerances.
    converged: bool,
    /// When true, reaching `budget.evaluations` counts as an interruption so the refinement can
    /// resume across slice boundaries.
    slice_bounded: bool,
    last_factor: Option<(f64, Vec<[f64; 3]>)>,
    last_norm: Option<f64>,
    trials_since_factor: u32,
    small_steps: u8,
    cached_reduce: Option<CachedReduce>,
}

impl Lm<'_> {
    /// Whether another evaluation is allowed; counts it when it is.
    fn spend(&mut self) -> bool {
        let out_of_time = (!self.fit.progress || self.used > self.first)
            && self
                .fit
                .deadline
                .into_iter()
                .chain(self.budget.deadline)
                .any(|d| Instant::now() >= d);
        self.cut =
            out_of_time || self.fit.preempted() || self.fit.cancelled.load(Ordering::Relaxed);
        if self.cut || self.used >= self.budget.evaluations {
            return false;
        }
        self.used += 1;
        true
    }
}

impl lm::Problem for Lm<'_> {
    fn residual_norm(&mut self, u: &DVector<f64>) -> Option<f64> {
        if !self.spend() {
            return None;
        }
        let theta = self.fit.decode(u);
        // An overlapping point counts as infinitely bad: the step is rejected and the trust
        // region shrinks, so iterates stay feasible (an infeasible start does not move).
        if !self.fit.feasible(&theta) {
            if self.last_factor.is_some() {
                self.trials_since_factor = self.trials_since_factor.saturating_add(1);
            }
            return Some(f64::INFINITY);
        }
        let chi2 = self
            .fit
            .residual_norm_squared(&theta, self.budget.threads)?;
        let norm = chi2.sqrt();
        self.last_norm = Some(norm);
        if self.last_factor.is_some() {
            self.trials_since_factor = self.trials_since_factor.saturating_add(1);
        }
        if self.best.as_ref().is_none_or(|(lowest, _)| norm < *lowest) {
            self.best = Some((norm, u.clone()));
        }
        Some(norm)
    }

    fn reduced(&mut self, u: &DVector<f64>) -> Option<Reduced> {
        let theta = self.fit.decode(u);
        let next_small_steps = if let (Some((prev_chi2, prev_theta)), Some(norm)) =
            (&self.last_factor, self.last_norm)
        {
            let cur_chi2 = norm * norm;
            let d_chi2 = (prev_chi2 - cur_chi2).max(0.0);
            let max_dtheta = theta
                .iter()
                .zip(prev_theta.iter())
                .flat_map(|(a, b)| (0..3).map(move |i| (a[i] - b[i]).abs()))
                .fold(0.0, f64::max);
            let warm_settled = self.used <= 3
                && self.trials_since_factor == 1
                && max_dtheta <= 1e-3
                && d_chi2 <= 1e-3;
            if warm_settled {
                self.converged = true;
                return None;
            }
            if self.trials_since_factor == 1
                && max_dtheta <= LM_XTOL
                && d_chi2 <= (LM_FTOL_REL * prev_chi2.max(1.0)).min(LM_FTOL_ABS)
            {
                let next = self.small_steps.saturating_add(1);
                if next >= 2 {
                    self.converged = true;
                    return None;
                }
                next
            } else {
                0
            }
        } else {
            self.small_steps
        };
        if !self.spend() {
            return None;
        }
        self.small_steps = next_small_steps;
        let started = Instant::now();
        let out = self.fit.reduce_inner(&theta, u, self.budget.threads, true);
        if let Some(stats) = self.fit.stats {
            stats.add(Part::JacobianEval, started.elapsed());
        }
        if let Some((reduced, cached)) = out {
            if let Some(norm) = self.last_norm {
                self.last_factor = Some((norm * norm, theta));
            }
            self.trials_since_factor = 0;
            self.cached_reduce = cached;
            Some(reduced)
        } else {
            None
        }
    }

    fn interrupted(&self) -> bool {
        if self.converged {
            return false;
        }
        // Cancellation can also come during an evaluation (which then returns `None`).
        self.cut
            || (self.slice_bounded && self.used >= self.budget.evaluations)
            || self.fit.cancelled.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{planet, shot_in, shot_with_contact, world_of};
    use super::*;
    use crate::simulation::WorldParameters;
    use levenberg_marquardt::{LeastSquaresProblem, LevenbergMarquardt};
    use nalgebra::{Dyn, U1, VecStorage};

    fn shots(planets: Vec<Planet>, starts: &[((f32, f32), f64)]) -> Vec<Shot> {
        let truth = world_of(planets);
        starts
            .iter()
            .map(|(start, angle)| {
                shot_with_contact(
                    &shot_in(&truth, *start, *angle, 6.0),
                    &[Point { x: 1.0, y: 1.0 }],
                )
            })
            .collect()
    }

    #[test]
    fn interior_penalty_is_zero_outside_and_at_tangency_but_detects_a_chord_crossing() {
        let cancelled = AtomicBool::new(false);
        let shots = shots(vec![], &[((350.0, 500.0), 0.0)]);
        let fit = Fit::new(&shots, WorldParameters::default(), &cancelled, true, vec![]);
        // The first chord goes from x=350 to 356. Neither endpoint enters the planet.
        for (y, depth, slope) in [(503.0, 0.0, 0.0), (502.0, 0.0, 0.0), (501.5, 0.5, 1.0)] {
            let (res, jac) = fit.path_block(0, &[[353.0, y, 2.0]], true);
            assert_eq!(res[res.len() - 1], depth / PENALTY_SIGMA);
            assert_eq!(*jac.unwrap().last().unwrap(), slope / PENALTY_SIGMA);
        }
    }

    fn three_planets() -> Vec<Shot> {
        shots(
            vec![
                planet(500.0, 500.0, 30.0),
                planet(1200.0, 700.0, 28.0),
                planet(900.0, 250.0, 25.0),
            ],
            &[
                ((350.0, 500.0), 0.0),
                ((1050.0, 700.0), 0.0),
                ((900.0, 450.0), 90.0),
                ((300.0, 900.0), 20.0),
                ((1500.0, 300.0), 170.0),
            ],
        )
    }

    /// The dense Jacobian in the logistic coordinates and the residuals at `u`.
    fn dense(fit: &Fit, u: &DVector<f64>) -> (DVector<f64>, DMatrix<f64>) {
        let theta = fit.decode(u);
        let (residuals, jacobian) = fit.evaluate(&theta, true, 1).unwrap();
        let mut jacobian = jacobian.unwrap();
        let rows = jacobian.nrows();
        fit.chain(&theta, u, jacobian.as_mut_slice(), rows);
        (residuals, jacobian)
    }

    // The reduction is the QR of the full Jacobian: `R^T R = J^T J` and `R^T Q^T f = J^T f`.
    #[test]
    fn the_reduced_factor_is_the_qr_of_the_full_jacobian() {
        let cancelled = AtomicBool::new(false);
        let shots = three_planets();
        let fit = Fit::new(&shots, WorldParameters::default(), &cancelled, true, vec![]);
        let theta = [
            [505.0, 497.0, 30.5],
            [1195.0, 703.0, 27.0],
            [905.0, 255.0, 25.5],
        ];
        let u = fit.encode(&theta);
        let (residuals, jacobian) = dense(&fit, &u);
        let reduced = fit.reduce(&theta, &u, 1).unwrap();
        let (r, qtb) = reduced.unpivoted();
        let information = jacobian.tr_mul(&jacobian);
        let scale = information.amax();
        assert!((r.tr_mul(&r) - &information).amax() < 1e-10 * scale);
        let gradient = jacobian.tr_mul(&residuals);
        assert!((r.tr_mul(&qtb) - &gradient).amax() < 1e-10 * gradient.amax());
        for threads in [2, 8] {
            let other = fit.reduce(&theta, &u, threads).unwrap().unpivoted();
            assert!(other.0 == r && other.1 == qtb, "{threads} threads");
        }
    }

    // The evidence's information is `J^T J` of the full Jacobian with respect to `theta`, folded
    // in parallel without forming `J`, and the thread count changes nothing.
    #[test]
    fn the_folded_information_is_that_of_the_full_jacobian() {
        let cancelled = AtomicBool::new(false);
        let shots = three_planets();
        let fit = Fit::new(&shots, WorldParameters::default(), &cancelled, true, vec![]);
        let theta = [
            [505.0, 497.0, 30.5],
            [1195.0, 703.0, 27.0],
            [905.0, 255.0, 25.5],
        ];
        let jacobian = fit.evaluate(&theta, true, 1).unwrap().1.unwrap();
        let dense = jacobian.tr_mul(&jacobian);
        let folded = fit.information(&theta, 1).unwrap();
        assert!((&folded - &dense).amax() < 1e-10 * dense.amax());
        let evidence = fit.evidence(&theta, 1).unwrap();
        for threads in [2, 8] {
            let other = fit.evidence(&theta, threads).unwrap();
            assert_eq!(
                other.log_evidence, evidence.log_evidence,
                "{threads} threads"
            );
            assert_eq!(other.covariance, evidence.covariance, "{threads} threads");
        }
        // Unchaining the logistic-coordinate QR triangles matches `information_and_chi2`.
        let u = fit.encode(&theta);
        let (_, cached) = fit.reduce_inner(&theta, &u, 1, true).unwrap();
        let unchained = fit
            .information_from_cached(&theta, cached.as_ref().unwrap())
            .unwrap();
        assert!(
            (&unchained - &dense).amax() < 1e-9 * dense.amax(),
            "unchained diff {}",
            (&unchained - &dense).amax()
        );
    }

    /// Shots around one planet of radius 36 at (800, 500), the planet P18 split into three.
    fn one_large_planet() -> Vec<Shot> {
        shots(
            vec![planet(800.0, 500.0, 36.0)],
            &[
                ((650.0, 500.0), 0.0),
                ((800.0, 650.0), 270.0),
                ((950.0, 520.0), 180.0),
                ((800.0, 350.0), 90.0),
                ((600.0, 700.0), 330.0),
            ],
        )
    }

    // The overlap rows' Jacobian is their derivative (free-free and free-fixed pairs), and the
    // reduction of an overlapping map is still the QR of its full Jacobian.
    #[test]
    fn overlap_rows_have_the_jacobian_of_their_residuals() {
        let cancelled = AtomicBool::new(false);
        let shots = three_planets();
        let fixed = vec![planet(540.0, 500.0, 30.0)];
        let fit = Fit::new(&shots, WorldParameters::default(), &cancelled, true, fixed);
        let theta = [
            [505.0, 497.0, 30.5],
            [520.0, 470.0, 27.0],
            [905.0, 255.0, 25.5],
        ];
        let (residuals, jacobian) = fit.overlap_rows(&theta, true);
        let jacobian = jacobian.unwrap();
        let rows = residuals.len();
        assert_eq!(rows, 3 + 3);
        assert!(residuals.iter().filter(|v| **v > 0.0).count() >= 3);
        for c in 0..9 {
            let h = 1e-6;
            let shifted = |delta: f64| {
                let mut t = theta;
                t[c / 3][c % 3] += delta;
                fit.overlap_rows(&t, false).0
            };
            let (plus, minus) = (shifted(h), shifted(-h));
            for row in 0..rows {
                let numeric = (plus[row] - minus[row]) / (2.0 * h);
                let analytic = jacobian[c * rows + row];
                assert!(
                    (numeric - analytic).abs() < 1e-5,
                    "column {c} row {row}: {numeric} vs {analytic}"
                );
            }
        }
        let u = fit.encode(&theta);
        let (residuals, jacobian) = dense(&fit, &u);
        let (r, qtb) = fit.reduce(&theta, &u, 1).unwrap().unpivoted();
        let information = jacobian.tr_mul(&jacobian);
        assert!((r.tr_mul(&r) - &information).amax() < 1e-10 * information.amax());
        let gradient = jacobian.tr_mul(&residuals);
        assert!((r.tr_mul(&qtb) - &gradient).amax() < 1e-10 * gradient.amax());
    }

    #[test]
    fn bounded_coordinates_cannot_turn_a_legal_start_into_an_overlap() {
        let cancelled = AtomicBool::new(false);
        let shots = one_large_planet();
        let start = [[800., 500., 20.], [835.000001, 500., 20.]];
        for free in [1, 2] {
            let fixed = start[free..].iter().copied().map(planet_at).collect();
            let fit = Fit::new(&shots, WorldParameters::default(), &cancelled, false, fixed);
            let input = &start[..free];
            assert!(fit.feasible(input));
            // The logistic clamp can expand a radius of 20 to 20.00002.
            // Neither a cut before evaluation nor a finished fit may publish
            // an illegal point, even when there was no feasible solver step.
            let initial = Refinement::new(&fit, input);
            assert!(fit.feasible(&initial.theta(&fit, input)));
            let (fitted, _) = fit.refine(input, &Budget::UNLIMITED).unwrap();
            assert!(fit.feasible(&fitted), "{fitted:?}");
        }
    }

    // One true planet and two estimated ones beside it: the data pull both to the true centre
    // (P18's concentric split, masses adding up to the true one), the fit stops short of
    // overlapping. Without the step barrier (overlap penalty alone) both end at the centre.
    #[test]
    fn a_fit_cannot_converge_into_overlap() {
        let cancelled = AtomicBool::new(false);
        let shots = one_large_planet();
        let fit = Fit::new(&shots, WorldParameters::default(), &cancelled, true, vec![]);
        let start = [[770.0, 500.0, 28.0], [830.0, 505.0, 26.0]];
        assert!(fit.feasible(&start));
        let (theta, _) = fit.refine(&start, &Budget::UNLIMITED).unwrap();
        assert!(!any_overlap(&theta), "{theta:?}");
        // A fixed planet (too small for the field) holds a free one off the same way.
        let fixed = planet(800.0, 500.0, 25.0);
        let alone = Fit::new(
            &shots,
            WorldParameters::default(),
            &cancelled,
            false,
            vec![fixed.clone()],
        );
        let (theta, _) = alone
            .refine(&[[870.0, 500.0, 30.0]], &Budget::UNLIMITED)
            .unwrap();
        assert!(!overlapping(&theta[0], &theta_of(&fixed)), "{theta:?}");
    }

    // A planet whose disk crosses the battlefield edge (which the generator never places) is
    // fitted inside it: the centre stays within `[r, W - r] x [r, H - r]`.
    #[test]
    fn fitted_planets_stay_inside_the_battlefield() {
        let cancelled = AtomicBool::new(false);
        let shots = shots(
            vec![planet(10.0, 500.0, 30.0)],
            &[
                ((150.0, 500.0), 170.0),
                ((150.0, 650.0), 200.0),
                ((120.0, 300.0), 120.0),
            ],
        );
        let fit = Fit::new(
            &shots,
            WorldParameters::default(),
            &cancelled,
            false,
            vec![],
        );
        let (theta, _) = fit
            .refine(&[[60.0, 500.0, 30.0]], &Budget::UNLIMITED)
            .unwrap();
        assert!(fit.in_bounds(&theta, 0.0), "{theta:?}");
        assert!(
            theta[0][0] - theta[0][2] < 1.0,
            "pressed against the edge: {theta:?}"
        );
    }

    /// `Lm` that refuses every `every`-th evaluation as an interruption (a deterministic
    /// stand-in for pre-emptions and ceiling cuts at arbitrary points of the solver).
    struct Interrupting<'a> {
        lm: Lm<'a>,
        every: usize,
        calls: usize,
        cuts: usize,
    }

    impl Interrupting<'_> {
        fn refused(&mut self) -> bool {
            self.calls += 1;
            let refused = self.calls % self.every == 0;
            self.cuts += usize::from(refused);
            self.lm.cut = refused;
            refused
        }
    }

    impl lm::Problem for Interrupting<'_> {
        fn residual_norm(&mut self, u: &DVector<f64>) -> Option<f64> {
            if self.refused() {
                return None;
            }
            self.lm.residual_norm(u)
        }
        fn reduced(&mut self, u: &DVector<f64>) -> Option<Reduced> {
            if self.refused() {
                return None;
            }
            self.lm.reduced(u)
        }
        fn interrupted(&self) -> bool {
            self.lm.interrupted()
        }
    }

    /// `refinement` advanced to its end on `fit`, interrupted at every `every`-th evaluation;
    /// returns the number of interruptions.
    fn advance_interrupted(fit: &Fit, refinement: &mut Refinement, every: usize) -> usize {
        let budget = Budget::UNLIMITED;
        let mut cuts = 0;
        while !refinement.finished() {
            let mut problem = Interrupting {
                lm: Lm {
                    fit,
                    best: refinement.best.take(),
                    budget: &budget,
                    used: refinement.used,
                    first: refinement.used,
                    cut: false,
                    converged: false,
                    slice_bounded: false,
                    last_factor: refinement.last_factor.take(),
                    last_norm: refinement.last_norm,
                    trials_since_factor: refinement.trials_since_factor,
                    small_steps: refinement.small_steps,
                    cached_reduce: refinement.cached_reduce.take(),
                },
                every,
                calls: 0,
                cuts: 0,
            };
            lm::resume(&mut problem, &mut refinement.lm, LM_PATIENCE);
            refinement.best = problem.lm.best;
            refinement.used = problem.lm.used;
            refinement.last_factor = problem.lm.last_factor;
            refinement.last_norm = problem.lm.last_norm;
            refinement.trials_since_factor = problem.lm.trials_since_factor;
            refinement.small_steps = problem.lm.small_steps;
            refinement.cached_reduce = problem.lm.cached_reduce;
            cuts += problem.cuts;
        }
        cuts
    }

    // A refinement interrupted at any point of the solver (between a factor and its trial step,
    // before a factor, before the first residual) continues exactly where it stopped: on the same
    // rows it ends at the point of one uninterrupted run, with the same evaluations.
    #[test]
    fn an_interrupted_refinement_ends_where_an_uninterrupted_one_does() {
        let cancelled = AtomicBool::new(false);
        let shots = three_planets();
        let fit = Fit::new(&shots, WorldParameters::default(), &cancelled, true, vec![]);
        let start = [
            [530.0, 470.0, 28.0],
            [1170.0, 730.0, 30.0],
            [930.0, 230.0, 25.0],
        ];
        let mut whole = Refinement::new(&fit, &start);
        fit.advance(&mut whole, &Budget::UNLIMITED);
        assert!(whole.finished());
        for every in [2, 3, 5, 7] {
            let mut cut = Refinement::new(&fit, &start);
            let cuts = advance_interrupted(&fit, &mut cut, every);
            assert!(cuts >= 2, "every {every}: {cuts} cuts");
            assert_eq!(
                cut.theta(&fit, &start),
                whole.theta(&fit, &start),
                "every {every}"
            );
            assert_eq!(cut.used, whole.used, "every {every}");
        }
    }

    // Cut on some rows and continued after more paths arrived (with the planets reordered), a
    // refinement reaches the minimum of an uninterrupted refinement on all rows, and costs fewer
    // evaluations there than starting over.
    #[test]
    fn a_refinement_cut_before_new_rows_continues_on_them() {
        let cancelled = AtomicBool::new(false);
        let shots = three_planets();
        let world = WorldParameters::default();
        let (early, all) = (
            Fit::new(&shots[..3], world, &cancelled, true, vec![]),
            Fit::new(&shots, world, &cancelled, true, vec![]),
        );
        let start = [
            [530.0, 470.0, 28.0],
            [1170.0, 730.0, 30.0],
            [930.0, 230.0, 25.0],
        ];
        let mut whole = Refinement::new(&all, &start);
        all.advance(&mut whole, &Budget::UNLIMITED);
        // Cut after 8 evaluations on the early rows.
        let mut cut = Refinement::new(&early, &start);
        let eight = Budget {
            evaluations: 8,
            ..Budget::UNLIMITED
        };
        let mut problem = Interrupting {
            lm: Lm {
                fit: &early,
                best: None,
                budget: &eight,
                used: 0,
                first: 0,
                cut: false,
                converged: false,
                slice_bounded: false,
                last_factor: None,
                last_norm: None,
                trials_since_factor: 0,
                small_steps: 0,
                cached_reduce: None,
            },
            every: 9,
            calls: 0,
            cuts: 0,
        };
        lm::resume(&mut problem, &mut cut.lm, LM_PATIENCE);
        cut.best = problem.lm.best;
        cut.used = problem.lm.used;
        cut.last_factor = problem.lm.last_factor;
        cut.last_norm = problem.lm.last_norm;
        cut.trials_since_factor = problem.lm.trials_since_factor;
        cut.small_steps = problem.lm.small_steps;
        cut.cached_reduce = problem.lm.cached_reduce;
        assert!(!cut.finished() && cut.used == 8);
        // Planet 0 of the new order is the old planet 2, and so on.
        let order = [2, 0, 1];
        let reordered: Vec<_> = order
            .iter()
            .map(|&i| cut.theta(&early, &start)[i])
            .collect();
        cut.rows_changed(&all, &reordered, &order);
        all.advance(&mut cut, &Budget::UNLIMITED);
        assert!(cut.finished());
        let (theta, expected) = (cut.theta(&all, &reordered), whole.theta(&all, &start));
        for (j, &i) in order.iter().enumerate() {
            let moved = (theta[j][0] - expected[i][0]).hypot(theta[j][1] - expected[i][1]);
            assert!(
                moved < 1e-3 && (theta[j][2] - expected[i][2]).abs() < 1e-3,
                "{theta:?}"
            );
        }
        assert!(cut.used - 8 < whole.used, "{} vs {}", cut.used, whole.used);
    }

    /// The crate's minimizer on the dense problem, as `refine` ran before.
    struct Dense<'a> {
        fit: &'a Fit<'a>,
        u: DVector<f64>,
    }

    impl LeastSquaresProblem<f64, Dyn, Dyn> for Dense<'_> {
        type ParameterStorage = VecStorage<f64, Dyn, U1>;
        type ResidualStorage = VecStorage<f64, Dyn, U1>;
        type JacobianStorage = VecStorage<f64, Dyn, Dyn>;
        fn set_params(&mut self, u: &DVector<f64>) {
            self.u.copy_from(u);
        }
        fn params(&self) -> DVector<f64> {
            self.u.clone()
        }
        fn residuals(&self) -> Option<DVector<f64>> {
            Some(dense(self.fit, &self.u).0)
        }
        fn jacobian(&self) -> Option<DMatrix<f64>> {
            Some(dense(self.fit, &self.u).1)
        }
    }

    // Unlimited refits from starts several units off reach the minimum the crate reaches.
    #[test]
    fn the_solver_reaches_the_minimum_of_the_crate() {
        let cancelled = AtomicBool::new(false);
        let two = shots(
            vec![planet(500.0, 500.0, 30.0), planet(1200.0, 700.0, 30.0)],
            &[
                ((350.0, 500.0), 0.0),
                ((1050.0, 700.0), 0.0),
                ((900.0, 600.0), 150.0),
                ((300.0, 900.0), 20.0),
            ],
        );
        let three = three_planets();
        let cases: [(&[Shot], Vec<[f64; 3]>); 3] = [
            (&two, vec![[520.0, 480.0, 35.0], [1180.0, 720.0, 26.0]]),
            (
                &three,
                vec![
                    [510.0, 490.0, 33.0],
                    [1190.0, 710.0, 25.0],
                    [915.0, 240.0, 22.0],
                ],
            ),
            (
                &three,
                vec![
                    [540.0, 470.0, 24.0],
                    [1230.0, 680.0, 34.0],
                    [880.0, 280.0, 30.0],
                ],
            ),
        ];
        for (shots, start) in cases {
            for contacts in [false, true] {
                let fit = Fit::new(
                    shots,
                    WorldParameters::default(),
                    &cancelled,
                    contacts,
                    vec![],
                );
                let (theta, chi2) = fit.refine(&start, &Budget::UNLIMITED).unwrap();
                let (crate_fit, _) = LevenbergMarquardt::new()
                    .with_patience(LM_PATIENCE)
                    .minimize(Dense {
                        fit: &fit,
                        u: fit.encode(&start),
                    });
                let reference = fit.decode(&crate_fit.u);
                let reference_chi2 = fit.chi2(&reference).unwrap();
                let moved = theta
                    .iter()
                    .zip(&reference)
                    .flat_map(|(a, b)| (0..3).map(move |i| (a[i] - b[i]).abs()))
                    .fold(0.0, f64::max);
                assert!(
                    (chi2 - reference_chi2).abs() <= 1e-6 * reference_chi2.max(1.0) && moved < 1e-3,
                    "chi2 {chi2} vs {reference_chi2}, max difference {moved}: {theta:?} vs {reference:?}"
                );
            }
        }
    }
}
