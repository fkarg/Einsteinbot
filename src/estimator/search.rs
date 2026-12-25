//! Search over the number of planets K.
//!
//! Two pieces share the birth machinery:
//! - `Search`, the live map. It keeps the current planets, the accumulated paths and the pending
//!   birth work (candidate planets and partial joint refits). A new path gets a cheap local refit
//!   (`Search::add_path`); `Search::step` does a bounded slice of birth work and can be called at
//!   any time. A path that arrives between slices does not restart the pending work. Both work on
//!   the thinned rows (`rows.rs`) under the noise frozen for the operation (`Slice::noise`).
//! - `grow` and `prune`, the greedy birth and death descents of the from-scratch cascade
//!   (`rebuild.rs`).
//!
//! Birth: seed one extra planet where the observed windows' unexplained mean acceleration is
//! most significant (the residual points toward the missing mass, whose distance follows from
//! `|a| = mass / d^2` for a few radii; several diverse seeds, no grid). Each seed is first fitted
//! alone against the field the current planets leave over (cheap), then the best few are refitted
//! jointly with every planet. Death: drop each of the weakest planets, refit the rest jointly and
//! compare evidence. The experimental contact seed constrains a residual-based proposal to an
//! unmatched surface contact. Its adoption still requires independent trajectory support.
mod rays;
use super::Shot;
use super::contacts::Contact;
use super::fit::{
    Budget, CONTACT_MATCH, Fit, Refinement, any_overlap, overlapping, planet_at, theta_of,
};
use super::noise::{Admissible, Noise, apply};
use super::rows::RowIndex;
use super::tuning::{ExtraRemoval, SearchTuning};
use super::work::{Part, PartCeilings, Stats, par_map};
use crate::protocol::Planet;
use crate::simulation::WorldParameters;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Windows less significant than this (whitened magnitude; about 1.25 on average for a correct
/// model) never seed a planet.
pub(super) const SEED_SIGNIFICANCE: f64 = 4.0;
/// Seeds are at least this far apart (world units).
const SEED_SEPARATION: f64 = 100.0;
pub(super) const MAX_SEEDS: usize = 8;
const SEED_RADII: [f64; 3] = [20.0, 30.0, 40.0];
/// The independent from-scratch audit keeps a wider shortlist.
const AUDIT_JOINT_REFITS: usize = 3;
/// During these opening paths, try the first birth start before backups and publish each birth.
const OPENING_BIRTH_PATHS: usize = 12;
/// Weakest planets tried as deaths per level of the offline audit cascade.
pub(super) const DEATH_TRIALS: usize = 2;
/// Live search skips non-cap death trials above this leave-one-out delta-chi2 unless near the
/// minimum radius, overlapping another planet, or crossing a surviving path.
pub(super) const DEATH_DELTA_CAP: f64 = 200.0;
/// Levels of the death descent of the cascade (planets removed one by one from the best mode).
pub(super) const DEATH_DEPTH: usize = 6;
/// Modes closer than this in centre and radius are the same planet.
const SAME_PLANET: (f64, f64) = (10.0, 3.0);

/// Rows kept by the live search (see `rows.rs`).
pub(super) const ROW_CAP: usize = 1000;
/// Per map. Smaller budgets can delete a planet before its centre has time to move.
pub(super) const REMOVAL_EVALUATIONS: u64 = 24;
/// A new path's local refit frees the planets within this distance of its rows.
pub(super) const LOCAL_RADIUS: f64 = 100.0;
/// Evaluations of a local refit.
pub(super) const LOCAL_EVALUATIONS: u64 = 300;
/// Whitened squares per row up to which a settled map counts as explaining a path (1 on average
/// for a correct map).
const EXPLAINED_CHI2_PER_ROW: f64 = 2.0;
/// Alone fits per batch (a batch is the unit between wall-clock checks).
const BATCH: usize = 8;
/// A joint partial that is still improving after this many slices of work counts as finished.
pub(super) const MAX_ROUNDS: usize = 6;
/// Candidates closer than this (xy) are one hypothesis; the list is bounded.
const DUPLICATE: f64 = 30.0;
pub(super) const MAX_CANDIDATES: usize = 24;

#[derive(Clone, Debug)]
pub(super) struct Mode {
    pub planets: Vec<Planet>,
    /// Approximate log evidence including the planet prior; the flat model's is `-0.5 * chi2`.
    pub log_evidence: f64,
}

/// Limits of a from-scratch run (the cascade).
pub(super) struct Limits<'a> {
    pub max_planets: usize,
    /// Deterministic bound on residual plus Jacobian evaluations. It is checked between search
    /// stages and shared out equally among the refits of a stage, so the result does not depend
    /// on timing or thread scheduling; a stage may overshoot it by the evidence evaluations.
    pub max_evaluations: Option<u64>,
    /// Threads of the run.
    pub threads: usize,
    pub ceilings: &'a PartCeilings,
}

/// The limits and the work done so far, for sizing the budget of each stage.
pub(super) struct Run<'a> {
    pub limits: &'a Limits<'a>,
    pub stats: &'a Stats,
    pub cancelled: &'a AtomicBool,
}

impl Run<'_> {
    pub(super) fn work_exhausted(&self) -> bool {
        self.limits
            .max_evaluations
            .is_some_and(|max| self.stats.evaluations() >= max)
    }

    /// Budget for each of `tasks` parallel refits of the phase `part`: an equal share of the
    /// evaluations left, and the rest of the part's wall-clock ceiling (so a runaway phase is cut
    /// and reported instead of running on).
    fn budget(&self, tasks: usize, part: Part) -> Budget {
        let left = self
            .limits
            .max_evaluations
            .map(|max| max.saturating_sub(self.stats.evaluations()));
        Budget {
            threads: (self.limits.threads / tasks.max(1)).max(1),
            evaluations: left.map_or(u64::MAX, |left| left.div_ceil(tasks.max(1) as u64)),
            deadline: self
                .limits
                .ceilings
                .0
                .get(&part)
                .map(|ceiling| Instant::now() + ceiling.saturating_sub(self.stats.total(part))),
        }
    }
}

pub(super) fn same_planet(a: &Planet, b: &Planet) -> bool {
    (a.x - b.x).hypot(a.y - b.y) < SAME_PLANET.0 && (a.radius - b.radius).abs() < SAME_PLANET.1
}

pub(super) fn distance(a: &[f64; 3], b: &[f64; 3]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

pub(super) fn mode_at(joint: &Fit, theta: &[[f64; 3]]) -> Option<Mode> {
    let log_evidence = joint.log_evidence(theta, 1)?;
    Some(Mode {
        planets: theta.iter().map(|th| planet_at(*th)).collect(),
        log_evidence,
    })
}

/// The refit of `start` as a mode; `None` when it cannot be evaluated or two of its planets
/// overlap (`fit::overlapping`: the generator never places such maps).
pub(super) fn refit(joint: &Fit, start: &[[f64; 3]], budget: &Budget) -> Option<Mode> {
    let (theta, _) = joint.refine(start, budget)?;
    if any_overlap(&theta) {
        return None;
    }
    mode_at(joint, &theta)
}

fn overlaps_any(planet: &[f64; 3], theta: &[[f64; 3]]) -> bool {
    theta.iter().any(|other| overlapping(planet, other))
}

/// Seed planets from the largest unexplained windows of the paths under `theta`; a seed that
/// overlaps a planet of `theta` is dropped.
fn seeds(
    windows: &[super::fit::Unexplained],
    theta: &[[f64; 3]],
    world: WorldParameters,
    tuning: &SearchTuning,
) -> Vec<[f64; 3]> {
    let mut chosen: Vec<[f64; 2]> = Vec::new();
    let mut seeds = Vec::new();
    for window in windows {
        let magnitude = window.acceleration[0].hypot(window.acceleration[1]);
        if window.significance < tuning.seed_significance
            || chosen.len() >= tuning.max_seeds
            || magnitude <= 0.0
            || chosen.iter().any(|p| {
                (p[0] - window.position[0]).hypot(p[1] - window.position[1]) < SEED_SEPARATION
            })
        {
            continue;
        }
        chosen.push(window.position);
        for radius in SEED_RADII {
            let distance = (0.1 * radius.powi(3) / magnitude).sqrt();
            let towards = |axis: usize| {
                window.position[axis] + window.acceleration[axis] / magnitude * distance
            };
            let seed = [
                towards(0).clamp(radius, world.battlefield_width - radius),
                towards(1).clamp(radius, world.battlefield_height - radius),
                radius,
            ];
            if !overlaps_any(&seed, theta) {
                seeds.push(seed);
            }
        }
    }
    seeds
}

fn unmatched_contact<'a>(shot: &'a Shot, theta: &[[f64; 3]]) -> Option<&'a Contact> {
    let contact = shot.contact.as_ref()?;
    let [x, y] = [f64::from(contact.point.x), f64::from(contact.point.y)];
    (!theta
        .iter()
        .any(|p| ((x - p[0]).hypot(y - p[1]) - p[2]).abs() <= CONTACT_MATCH))
    .then_some(contact)
}

/// Intersect the late residual's forward ray with a possible centre's distance from the impact.
fn contact_seed(shot: &Shot, theta: &[[f64; 3]], slice: &Slice) -> Option<[f64; 3]> {
    let contact = unmatched_contact(shot, theta)?;
    let [.., previous, _] = shot.obs.points.as_slice() else {
        return None;
    };
    let path = shot.path.as_ref()?;
    let rows = path.row_count();
    let tail: Vec<_> = (rows.saturating_sub(4)..rows).collect();
    let mut terminal = [Shot {
        obs: crate::simulation::ShotObservation {
            player_id: shot.obs.player_id,
            angle_degrees: shot.obs.angle_degrees,
            velocity: shot.obs.velocity,
            points: Vec::new(),
        },
        contact: None,
        path: path.thinned(&tail),
    }];
    apply(&mut terminal, slice.noise);
    let world = WorldParameters::default();
    let fit = Fit::new(&terminal, world, slice.cancelled, false, vec![]);
    let [x, y] = [f64::from(contact.point.x), f64::from(contact.point.y)];
    let window = fit
        .unexplained(theta)
        .into_iter()
        .filter(|window| window.significance >= slice.tuning.seed_significance)
        .min_by(|a, b| {
            let distance = |p: [f64; 2]| (p[0] - x).hypot(p[1] - y);
            distance(a.position).total_cmp(&distance(b.position))
        })?;
    let [ax, ay] = window.acceleration;
    let magnitude = ax.hypot(ay);
    if magnitude <= 0.0 || !magnitude.is_finite() {
        return None;
    }
    let [u, v] = [ax / magnitude, ay / magnitude];
    let [wx, wy] = window.position;
    let [dx, dy] = [x - wx, y - wy];
    let projection = dx * u + dy * v;
    let perpendicular = dx * v - dy * u;
    let mut best: Option<([f64; 3], f64)> = None;
    for radius in SEED_RADII {
        // The last sample may be inside the body by up to one integration substep.
        let surface_distance = (radius - contact.allowance / 2.0).max(0.0);
        let discriminant = surface_distance.powi(2) - perpendicular.powi(2);
        if discriminant < 0.0 {
            continue;
        }
        for distance in [
            projection - discriminant.sqrt(),
            projection + discriminant.sqrt(),
        ] {
            if distance <= 0.0 {
                continue;
            }
            let [cx, cy] = [wx + distance * u, wy + distance * v];
            let candidate = [cx, cy, radius];
            if (cx - x) * (x - f64::from(previous.x)) + (cy - y) * (y - f64::from(previous.y)) < 0.0
                || !fit.in_bounds(&[candidate], 0.0)
                || overlaps_any(&candidate, theta)
                || shot.obs.points[..shot.obs.points.len() - 1]
                    .iter()
                    .any(|point| (cx - f64::from(point.x)).hypot(cy - f64::from(point.y)) < radius)
            {
                continue;
            }
            let expected = 0.1 * radius.powi(3) / distance.powi(2);
            let discrepancy = (expected / magnitude).ln().abs();
            if best.is_none_or(|(_, score)| discrepancy < score) {
                best = Some((candidate, discrepancy));
            }
        }
    }
    best.map(|(candidate, _)| candidate)
}

/// Joint refits of `parent` plus one more planet, best evidence first.
fn births(
    shots: &[Shot],
    joint: &Fit,
    parent: &Mode,
    world: WorldParameters,
    run: &Run,
) -> Vec<Mode> {
    let stats = run.stats;
    let threads = run.limits.threads;
    let theta: Vec<[f64; 3]> = parent.planets.iter().map(theta_of).collect();
    let defaults = SearchTuning::default();
    let seeds = stats.time(Part::Seeding, || {
        seeds(&joint.unexplained(&theta), &theta, world, &defaults)
    });
    if seeds.is_empty() {
        return Vec::new();
    }
    // Stage 1: the new planet alone against the field the parent leaves over.
    let alone =
        Fit::new(shots, world, run.cancelled, false, parent.planets.clone()).with_stats(stats);
    let budget = run.budget(seeds.len(), Part::BirthAlone);
    let mut fitted: Vec<([f64; 3], f64)> = stats
        .time(Part::BirthAlone, || {
            par_map(&seeds, threads, |seed| alone.refine(&[*seed], &budget))
        })
        .into_iter()
        .flatten()
        .map(|(theta, chi2)| (theta[0], chi2))
        .collect();
    fitted.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut distinct: Vec<[f64; 3]> = Vec::new();
    for (planet, _) in fitted {
        if distinct.len() < AUDIT_JOINT_REFITS
            && !distinct
                .iter()
                .any(|other| same_planet(&planet_at(*other), &planet_at(planet)))
        {
            distinct.push(planet);
        }
    }
    // Stage 2: every planet on every path.
    let budget = run.budget(distinct.len(), Part::BirthJoint);
    let mut modes: Vec<Mode> = stats
        .time(Part::BirthJoint, || {
            par_map(&distinct, threads, |planet| {
                let mut start = theta.clone();
                start.push(*planet);
                refit(joint, &start, &budget)
            })
        })
        .into_iter()
        .flatten()
        .collect();
    modes.sort_by(|a, b| b.log_evidence.total_cmp(&a.log_evidence));
    modes
}

/// Joint refits of `parent` without each of its weakest planets, best evidence first.
fn deaths(joint: &Fit, parent: &Mode, run: &Run) -> Vec<Mode> {
    let theta: Vec<[f64; 3]> = parent.planets.iter().map(theta_of).collect();
    let Some(deltas) = joint.leave_one_out_chi2_deltas(&theta) else {
        return Vec::new();
    };
    let without = |i: usize| {
        let mut rest = theta.clone();
        rest.remove(i);
        rest
    };
    let mut weakest: Vec<(usize, f64)> = deltas
        .into_iter()
        .enumerate()
        .filter_map(|(i, delta)| Some((i, delta?)))
        .collect();
    weakest.sort_by(|a, b| a.1.total_cmp(&b.1));
    weakest.truncate(DEATH_TRIALS);
    let budget = run.budget(weakest.len(), Part::Deaths);
    let mut modes: Vec<Mode> = run
        .stats
        .time(Part::Deaths, || {
            par_map(&weakest, run.limits.threads, |(i, _)| {
                refit(joint, &without(*i), &budget)
            })
        })
        .into_iter()
        .flatten()
        .collect();
    modes.sort_by(|a, b| b.log_evidence.total_cmp(&a.log_evidence));
    modes
}

pub(super) fn best(modes: &[Mode]) -> &Mode {
    modes
        .iter()
        .max_by(|a, b| a.log_evidence.total_cmp(&b.log_evidence))
        .expect("the flat mode is always present")
}

/// Greedy births from the best mode until no birth improves the evidence, the planet cap or the
/// work limit is reached.
pub(super) fn grow(
    joint: &Fit,
    shots: &[Shot],
    modes: &mut Vec<Mode>,
    run: &Run,
    world: WorldParameters,
) {
    loop {
        let parent = best(modes).clone();
        if parent.planets.len() >= run.limits.max_planets
            || run.work_exhausted()
            || run.cancelled.load(Ordering::Relaxed)
        {
            break;
        }
        let children = births(shots, joint, &parent, world, run);
        let improved = children
            .first()
            .is_some_and(|child| child.log_evidence > parent.log_evidence);
        modes.extend(children);
        if !improved {
            break;
        }
    }
}

/// Death descent from the best mode: always continuing from the best child even when it is worse,
/// because planets that cancel each other (spurious leftovers of earlier, thinner data) only look
/// useful one at a time.
pub(super) fn prune(joint: &Fit, modes: &mut Vec<Mode>, run: &Run, depth: usize) {
    let mut parent = best(modes).clone();
    for _ in 0..depth {
        if parent.planets.is_empty()
            || run.work_exhausted()
            || run.cancelled.load(Ordering::Relaxed)
        {
            break;
        }
        let children = deaths(joint, &parent, run);
        let Some(next) = children.first().cloned() else {
            break;
        };
        modes.extend(children);
        parent = next;
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Ordinary,
    Contact,
    Rays,
}

pub(super) enum ProposalOutcome {
    Adopted(Vec<[f64; 3]>),
    Preempted(Vec<[f64; 3]>),
    Rejected,
}

#[derive(Clone, Copy, Default, serde::Serialize)]
pub struct RayWork {
    proposed: u64,
    shortlisted: u64,
    accepted: u64,
}

#[derive(Clone, Copy, Default, serde::Serialize)]
pub struct BreadthWork {
    deferred: u64,
    widened: u64,
    fallbacks: u64,
    backup_wins: u64,
}

struct Candidate {
    theta: [f64; 3],
    source: Source,
    /// Chi2 of the map plus this planet when last scored; `None`: never fitted.
    chi2: Option<f64>,
}

struct NoiseKey {
    admissible: Arc<Admissible>,
    model_bits: [u64; 3],
    rho0_bits: u64,
}

impl NoiseKey {
    fn of(noise: &Noise) -> Self {
        Self {
            admissible: Arc::clone(&noise.admissible),
            model_bits: [noise.model.scale, noise.model.length, noise.model.white]
                .map(f64::to_bits),
            rho0_bits: noise.rho0.to_bits(),
        }
    }

    fn matches(&self, noise: &Noise) -> bool {
        Arc::ptr_eq(&self.admissible, &noise.admissible)
            && self.rho0_bits == noise.rho0.to_bits()
            && self.model_bits
                == [noise.model.scale, noise.model.length, noise.model.white].map(f64::to_bits)
    }
}

struct ThinCache {
    paths: usize,
    row_cap: usize,
    noise: NoiseKey,
    shots: Arc<Vec<Shot>>,
}

struct PartialRefinement {
    refinement: Refinement,
    paths: usize,
    noise: NoiseKey,
}

struct Partial {
    /// The map plus the candidate planet (last), or the map minus a weak planet (deaths), refit
    /// jointly.
    theta: Vec<[f64; 3]>,
    source: Source,
    done: bool,
    rounds: usize,
    /// Persistent LM state across slice boundaries and pre-emptions.
    refinement: Option<PartialRefinement>,
}

fn birth_features(candidate: &Candidate, theta: &[[f64; 3]], best: f64, rank: usize) -> [f64; 5] {
    let clearance = theta.iter().fold(200.0_f64, |clearance, planet| {
        clearance.min(distance(&candidate.theta, planet) - candidate.theta[2] - planet[2])
    });
    [
        rank as f64,
        ((candidate.chi2.unwrap() - best) / best.max(1.0)).ln_1p(),
        candidate.theta[2],
        clearance,
        f64::from(u8::from(candidate.source == Source::Contact)),
    ]
}

/// Offline joint fit, including valid fits that lost to the parent map.
pub struct BirthTrial {
    pub gain: f64,
    pub planets: Vec<Planet>,
    pub ms: f64,
}

/// All starts from one search state. No truth or future observations enter these fits.
pub struct BirthMenu {
    pub paths: usize,
    pub parent: Vec<Planet>,
    pub gap: f64,
    pub trials: Vec<Option<BirthTrial>>,
}

fn birth_labels(
    teacher: &Fit,
    partials: &[Partial],
    base: &[[f64; 3]],
    threads: usize,
) -> Option<Vec<Option<BirthTrial>>> {
    let budget = Budget {
        evaluations: 90,
        deadline: None,
        threads: (threads / partials.len().max(1)).max(1),
    };
    let parent = mode_at(teacher, base)?.log_evidence;
    Some(par_map(partials, threads, |partial| {
        let started = Instant::now();
        let (theta, _) = teacher.refine(&partial.theta, &budget)?;
        if any_overlap(&theta)
            || (partial.source == Source::Contact
                && teacher.trajectory_chi2(&theta[..theta.len() - 1])
                    - teacher.trajectory_chi2(&theta)
                    < 1.0)
        {
            return None;
        }
        let gain = mode_at(teacher, &theta)?.log_evidence - parent;
        gain.is_finite().then(|| BirthTrial {
            gain,
            planets: theta.into_iter().map(planet_at).collect(),
            ms: started.elapsed().as_secs_f64() * 1000.,
        })
    }))
}

// Initial residual, Jacobian and one trial residual. refine_once then scores the best point.
const JOINT_PROBE_EVALUATIONS: u64 = 3;

fn joint_probe_width(joint_refits: usize, candidates: usize, remaining: u64) -> usize {
    let width = candidates.min(joint_refits.saturating_mul(2));
    if width > joint_refits && width as u64 <= remaining / (JOINT_PROBE_EVALUATIONS + 1) {
        width
    } else {
        0
    }
}

/// What a slice or a local refit may use.
pub(super) struct Slice<'a> {
    /// Evaluations (checked between batches, so a slice may exceed it by one batch).
    pub evaluations: u64,
    pub deadline: Instant,
    pub threads: usize,
    pub max_planets: usize,
    pub cancelled: &'a AtomicBool,
    /// Set when new work (a path) is waiting: the slice stops as at its deadline and keeps its
    /// state for the next one. Nothing sets it in deterministic replays.
    pub preempt: &'a AtomicBool,
    pub stats: &'a Stats,
    /// The noise of every fit of the slice.
    pub noise: &'a Noise,
    pub tuning: &'a SearchTuning,
    pub spawns: &'a [[f32; 2]],
}

impl Slice<'_> {
    /// Whether the slice must stop now (deadline passed or pre-empted), keeping its best points.
    fn cut(&self) -> bool {
        Instant::now() >= self.deadline || self.preempt.load(Ordering::Relaxed)
    }
}

/// The live map and its pending birth work.
#[derive(Default)]
pub(super) struct Search {
    pub ray_work: RayWork,
    pub birth_menus: Vec<BirthMenu>,
    /// Every path so far (full rows, floor noise).
    paths: Vec<Shot>,
    rows: RowIndex,
    /// Cached thinned+whitened shots reused across slices when paths and noise are unchanged.
    thin_cache: Option<ThinCache>,
    /// All surface likelihood terms in arrival order, independent of which rows are selected.
    contacts: Vec<Contact>,
    /// The latest unmatched contact awaiting a turn in an ordinary seeding round.
    contact_path: Option<usize>,
    /// The current best-estimate planets.
    pub theta: Vec<[f64; 3]>,
    /// Birth (or death) work is pending.
    pending: bool,
    seeded: bool,
    candidates: Vec<Candidate>,
    partials: Vec<Partial>,
    pub breadth: BreadthWork,
    /// The last path arrived while discovery was still pending.
    pressured: bool,
    /// The leading candidate failed or the next slice had spare capacity.
    comparing_backups: bool,
    /// Try the leading birth before spending work on the rest.
    first_only: bool,
    /// A death trial (the weakest planet whose removal costs least chi2, refit jointly, kept when
    /// the evidence rises) follows every birth when it passes the leave-one-out delta-chi2 gate.
    deaths_due: bool,
    death_from_cap: bool,
    /// The cap or offline extra removal has run since the last path or adoption.
    cap_trial_done: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SearchStep {
    Unchanged,
    Changed,
    YieldedBirth,
}

impl Search {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn idle(&self) -> bool {
        !self.pending
    }

    pub(super) fn pending_joint(&self) -> Option<usize> {
        (!self.partials.is_empty()).then(|| self.partials.iter().filter(|p| p.done).count())
    }

    /// The selected paths' thinned rows under `noise` (cached across unchanged slices).
    fn thin(&mut self, noise: &Noise, row_cap: usize) -> Arc<Vec<Shot>> {
        let paths = self.paths.len();
        if let Some(cache) = &mut self.thin_cache
            && cache.paths == paths
            && cache.row_cap == row_cap
        {
            if cache.noise.matches(noise) {
                return Arc::clone(&cache.shots);
            }
            let shots = Arc::make_mut(&mut cache.shots);
            apply(shots, noise);
            cache.noise = NoiseKey::of(noise);
            return Arc::clone(&cache.shots);
        }
        let mut shots = self.rows.compact(&self.paths, row_cap);
        apply(&mut shots, noise);
        let shots = Arc::new(shots);
        self.thin_cache = Some(ThinCache {
            paths,
            row_cap,
            noise: NoiseKey::of(noise),
            shots: Arc::clone(&shots),
        });
        shots
    }

    fn clear_pending(&mut self) {
        self.candidates.clear();
        self.partials.clear();
        self.first_only = false;
        self.comparing_backups = false;
        self.seeded = false;
        self.deaths_due = false;
        self.death_from_cap = false;
    }

    fn finish(&mut self) {
        self.pending = self.contact_path.is_some();
        self.clear_pending();
    }

    /// Replace the map by an audit's (refit on the paths of a few seconds ago): pending work is
    /// dropped and the search starts over.
    pub(super) fn adopt(&mut self, theta: Vec<[f64; 3]>) {
        self.theta = theta;
        self.clear_pending();
        self.pending = true;
        self.cap_trial_done = false;
    }

    /// Replace the map by its own full-row refit and drop the search pending on the old one.
    pub(super) fn replace(&mut self, theta: Vec<[f64; 3]>) {
        self.theta = theta;
        self.finish();
    }

    /// Adopt a proposal map and run a death check first to prune any unsupported planet.
    pub(super) fn adopt_with_deaths(&mut self, theta: Vec<[f64; 3]>) {
        let non_empty = !theta.is_empty();
        self.adopt(theta);
        self.deaths_due = non_empty;
    }

    /// Short joint polish of a whole-map sparse proposal on thinned rows: merges unmatched current
    /// planets, polishes, strips LOO-weak (<35 chi2) planets so real planets cannot subsidize
    /// spurious far-field sparse planets, and adopts only when Laplace log evidence rises by >1.
    pub(super) fn try_adopt_proposal(
        &mut self,
        proposal: &[[f64; 3]],
        slice: &Slice,
    ) -> ProposalOutcome {
        if proposal.is_empty() || proposal.len() > slice.max_planets {
            return ProposalOutcome::Rejected;
        }
        let mut start: Vec<[f64; 3]> = proposal.to_vec();
        for &existing in &self.theta {
            if start.len() >= slice.max_planets {
                break;
            }
            if !start.iter().any(|p| distance(p, &existing) <= 15.0)
                && !overlaps_any(&existing, &start)
            {
                start.push(existing);
            }
        }
        let shots = self.thin(slice.noise, slice.tuning.row_cap);
        let joint = Fit::new(
            &shots,
            WorldParameters::default(),
            slice.cancelled,
            false,
            vec![],
        )
        .with_contacts(&self.contacts)
        .with_cut(slice.deadline, slice.preempt)
        .with_stats(slice.stats);
        if !joint.feasible(&start) {
            return ProposalOutcome::Rejected;
        }
        let budget = Budget {
            evaluations: 60,
            deadline: Some(slice.deadline),
            threads: slice.threads,
        };
        let Some(refined) = slice
            .stats
            .time(Part::BirthJoint, || joint.refine_once(&start, &budget))
        else {
            return ProposalOutcome::Rejected;
        };
        if slice.cancelled.load(Ordering::Relaxed) {
            return ProposalOutcome::Rejected;
        }
        if refined.cut && slice.cut() {
            return ProposalOutcome::Preempted(refined.theta);
        }
        let mut cand_theta = refined.theta;
        const MIN_LOO_CHI2: f64 = 35.0;
        for pass in 0..2 {
            let mut dropped = false;
            while cand_theta.len() > 1 {
                let Some(deltas) = joint.leave_one_out_chi2_deltas(&cand_theta) else {
                    break;
                };
                let weakest = deltas.into_iter().enumerate().min_by(|a, b| {
                    a.1.unwrap_or(f64::NEG_INFINITY)
                        .total_cmp(&b.1.unwrap_or(f64::NEG_INFINITY))
                });
                match weakest {
                    Some((idx, d)) if d.is_none_or(|v| v < MIN_LOO_CHI2) => {
                        cand_theta.remove(idx);
                        dropped = true;
                    }
                    _ => break,
                }
            }
            if !dropped {
                break;
            }
            let repolish = Budget {
                evaluations: if pass == 0 { 40 } else { 20 },
                deadline: Some(slice.deadline),
                threads: slice.threads,
            };
            if let Some(r) = slice.stats.time(Part::BirthJoint, || {
                joint.refine_once(&cand_theta, &repolish)
            }) {
                cand_theta = r.theta;
                if slice.cancelled.load(Ordering::Relaxed) {
                    return ProposalOutcome::Rejected;
                }
                if r.cut && slice.cut() {
                    return ProposalOutcome::Preempted(cand_theta);
                }
            }
        }
        if cand_theta.is_empty() || !joint.feasible(&cand_theta) {
            return ProposalOutcome::Rejected;
        }
        let Some(parent) = mode_at(&joint, &self.theta) else {
            return ProposalOutcome::Rejected;
        };
        let Some(cand) = mode_at(&joint, &cand_theta) else {
            return ProposalOutcome::Rejected;
        };
        if cand.log_evidence.is_finite()
            && parent.log_evidence.is_finite()
            && cand.log_evidence > parent.log_evidence + 1.0
        {
            ProposalOutcome::Adopted(cand_theta)
        } else {
            ProposalOutcome::Rejected
        }
    }

    /// A new path: refit the planets within `LOCAL_RADIUS` of its rows (the others are fixed
    /// field) on the thinned rows, and mark the pending work stale: candidates keep their alone
    /// fits (re-scored when the next round ranks them) and the joint partials resume from where
    /// they were.
    pub(super) fn add_path(&mut self, shot: &Shot, slice: &Slice) {
        self.pressured = slice.tuning.adaptive_joint && self.pending;
        self.record_path(shot);
        let near = |t: &[f64; 3]| {
            shot.path.as_ref().is_some_and(|p| {
                (0..p.row_count()).any(|r| {
                    let c = p.center(r);
                    (t[0] - c[0]).hypot(t[1] - c[1]) < slice.tuning.local_radius
                })
            })
        };
        let (free, fixed): (Vec<[f64; 3]>, Vec<[f64; 3]>) =
            self.theta.iter().partition(|t| near(t));
        if !free.is_empty() && !slice.cancelled.load(Ordering::Relaxed) {
            let shots = self.thin(slice.noise, slice.tuning.row_cap);
            let local = Fit::new(
                &shots,
                WorldParameters::default(),
                slice.cancelled,
                false,
                fixed.iter().map(|t| planet_at(*t)).collect(),
            )
            .with_stats(slice.stats);
            let budget = Budget {
                evaluations: slice.tuning.local_evaluations,
                deadline: None,
                threads: slice.threads,
            };
            let refitted = slice
                .stats
                .time(Part::WarmRefit, || local.refine(&free, &budget));
            // `refine` keeps the free planets off each other and off the fixed ones.
            self.theta = fixed;
            self.theta.extend(refitted.map_or(free, |(t, _)| t));
        }
        if slice.tuning.contact_seeds
            && shot.path.is_some()
            && unmatched_contact(shot, &self.theta).is_some()
        {
            self.contact_path = Some(self.paths.len() - 1);
        }
        self.resume();
    }

    /// Search again on the evidence there is.
    pub(super) fn resume(&mut self) {
        self.pending = true;
        self.seeded = false;
        self.cap_trial_done = false;
        for partial in &mut self.partials {
            partial.done = false;
            partial.rounds = 0;
        }
    }

    /// Whether the map explains `shot` as well as the noise allows, its contact included.
    pub(super) fn explains(&self, shot: &Shot, noise: &Noise) -> bool {
        let Some(path) = &shot.path else {
            return unmatched_contact(shot, &self.theta).is_none();
        };
        let rows = 2 * path.row_count();
        let shot = super::noise::with_noise(std::slice::from_ref(shot), noise);
        let never = AtomicBool::new(false);
        let chi2 = Fit::new(&shot, WorldParameters::default(), &never, false, vec![])
            .trajectory_chi2(&self.theta);
        chi2 <= EXPLAINED_CHI2_PER_ROW * rows as f64
            && unmatched_contact(&shot[0], &self.theta).is_none()
    }

    /// Keep a path as evidence without adjusting the map to it.
    pub(super) fn record_path(&mut self, shot: &Shot) {
        self.rows.append(self.paths.len(), shot);
        self.paths.push(shot.clone());
        self.contacts.extend(shot.contact.clone());
    }

    /// Test a contradicted planet on the same thinned rows, noise and contacts.
    /// Give the parent the same chance to move before dropping a planet.
    pub(super) fn try_removal(&mut self, index: usize, slice: &Slice) -> Option<Vec<[f64; 3]>> {
        let shots = self.thin(slice.noise, slice.tuning.row_cap);
        let joint = Fit::new(
            &shots,
            WorldParameters::default(),
            slice.cancelled,
            false,
            vec![],
        )
        .with_contacts(&self.contacts)
        .with_cut(slice.deadline, slice.preempt)
        .with_stats(slice.stats);
        let budget = Budget {
            evaluations: REMOVAL_EVALUATIONS,
            deadline: Some(slice.deadline),
            threads: slice.threads,
        };
        let mut theta = self.theta.clone();
        let parent = refit(&joint, &theta, &budget)?;
        if slice.cut() || slice.cancelled.load(Ordering::Relaxed) {
            return None;
        }
        theta.remove(index);
        let child = refit(&joint, &theta, &budget)?;
        if slice.cut()
            || slice.cancelled.load(Ordering::Relaxed)
            || !parent.log_evidence.is_finite()
            || !child.log_evidence.is_finite()
            || child.log_evidence <= parent.log_evidence
        {
            return None;
        }
        Some(child.planets.iter().map(theta_of).collect())
    }

    fn extra_removal_due(&self, mode: ExtraRemoval) -> bool {
        !self.cap_trial_done
            && self.theta.len() >= 24
            && match mode {
                ExtraRemoval::Off => false,
                ExtraRemoval::At24 => true,
                ExtraRemoval::UnmatchedAt24 => self
                    .paths
                    .iter()
                    .any(|shot| unmatched_contact(shot, &self.theta).is_some()),
            }
    }

    /// One slice of birth work, until `slice.evaluations` are spent (checked between batches) or
    /// `slice.deadline`. In the opening, return earlier to publish an accepted birth.
    pub(super) fn step(&mut self, slice: &Slice) -> SearchStep {
        let world = WorldParameters::default();
        let opening = self.paths.len() <= OPENING_BIRTH_PATHS;
        // A second slice without another path is an opportunity to widen.
        // Never re-arm first-only on a failed shortlist across arrivals.
        let pressured = std::mem::take(&mut self.pressured);
        if !opening && slice.tuning.adaptive_joint && self.first_only && !pressured {
            self.first_only = false;
            self.comparing_backups = true;
            self.breadth.widened += 1;
        }
        let (stats, cancelled) = (slice.stats, slice.cancelled);
        let first = stats.evaluations();
        let mut changed = false;
        // The paths and the noise do not change within a slice.
        let shots = self.thin(slice.noise, slice.tuning.row_cap);
        while !self.idle()
            && stats.evaluations() - first < slice.evaluations
            && !slice.cut()
            && !cancelled.load(Ordering::Relaxed)
        {
            if !self.deaths_due && self.partials.is_empty() {
                let capped = self.theta.len() >= slice.max_planets;
                // At the cap no birth is attempted, but a map holding a spurious planet must not
                // freeze there: one death trial per path, whose success frees a slot.
                if capped && self.cap_trial_done {
                    self.pending = false;
                    break;
                }
                if capped || self.extra_removal_due(slice.tuning.extra_removal) {
                    self.cap_trial_done = true;
                    self.deaths_due = true;
                    self.death_from_cap = true;
                    continue;
                }
            }
            let joint = Fit::new(&shots, world, cancelled, false, vec![])
                .with_contacts(&self.contacts)
                .with_cut(slice.deadline, slice.preempt)
                .with_stats(stats);
            let mut left = slice.evaluations - (stats.evaluations() - first);
            if self.deaths_due && self.partials.is_empty() {
                let mut weakest: Vec<(usize, f64)> = joint
                    .leave_one_out_chi2_deltas(&self.theta)
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .filter_map(|(i, delta)| Some((i, delta?)))
                    .collect();
                weakest.sort_by(|a, b| a.1.total_cmp(&b.1));
                let from_cap = self.death_from_cap;
                let cap = slice.tuning.death_delta_cap;
                let keep = |&(i, delta): &(usize, f64)| -> bool {
                    let Some(cap) = cap else {
                        return true;
                    };
                    if from_cap || delta <= cap {
                        return true;
                    }
                    let planet = self.theta[i];
                    planet[2] <= 21.0
                        || self
                            .theta
                            .iter()
                            .enumerate()
                            .any(|(j, other)| j != i && overlapping(&planet, other))
                        || self.paths.iter().any(|shot| shot.survives_inside(planet))
                };
                self.partials = weakest
                    .iter()
                    .take(slice.tuning.death_trials)
                    .filter(|entry| keep(entry))
                    .map(|(i, _)| {
                        let mut theta = self.theta.clone();
                        theta.remove(*i);
                        Partial {
                            theta,
                            source: Source::Ordinary,
                            done: false,
                            rounds: 0,
                            refinement: None,
                        }
                    })
                    .collect();
                if self.partials.is_empty() {
                    self.deaths_due = false;
                    self.death_from_cap = false;
                }
                continue;
            }
            if !self.seeded && self.partials.is_empty() {
                let (contact, new, ray) = stats.time(Part::Seeding, || {
                    let windows = joint.unexplained(&self.theta);
                    let new = seeds(&windows, &self.theta, world, slice.tuning);
                    let ray = if slice.tuning.ray_seed && !new.is_empty() && !slice.cut() {
                        rays::proposal(
                            &windows,
                            &self.theta,
                            &self.paths,
                            slice.spawns,
                            slice.tuning,
                        )
                    } else {
                        None
                    };
                    (
                        self.contact_path
                            .take()
                            .and_then(|i| contact_seed(&self.paths[i], &self.theta, slice)),
                        new,
                        ray,
                    )
                });
                if let Some(theta) = contact
                    && !self
                        .candidates
                        .iter()
                        .any(|c| distance(&c.theta, &theta) < SAME_PLANET.0)
                {
                    self.candidates.insert(
                        0,
                        Candidate {
                            theta,
                            chi2: None,
                            source: Source::Contact,
                        },
                    );
                }
                // Keep the original raw seed count and joint budget. The
                // new start gets first choice of its basin after contacts.
                let mut new = new;
                if let Some(theta) = ray
                    && !self
                        .candidates
                        .iter()
                        .any(|c| distance(&c.theta, &theta) < DUPLICATE)
                {
                    self.ray_work.proposed += 1;
                    self.candidates.push(Candidate {
                        theta,
                        source: Source::Rays,
                        chi2: None,
                    });
                    let replace = new
                        .iter()
                        .position(|p| distance(p, &theta) < DUPLICATE)
                        .unwrap_or(new.len() - 1);
                    new.remove(replace);
                }
                for seed in new {
                    // Prefer the contact-constrained proposal within a single candidate basin.
                    if !self
                        .candidates
                        .iter()
                        .any(|c| distance(&c.theta, &seed) < DUPLICATE)
                    {
                        self.candidates.push(Candidate {
                            theta: seed,
                            source: Source::Ordinary,
                            chi2: None,
                        });
                    }
                }
                // Bounded list: the new seeds (unfitted) first, then the fitted candidates by their
                // last chi2.
                self.candidates.sort_by(|a, b| {
                    a.chi2
                        .unwrap_or(f64::NEG_INFINITY)
                        .total_cmp(&b.chi2.unwrap_or(f64::NEG_INFINITY))
                });
                self.candidates.truncate(slice.tuning.max_candidates);
                self.seeded = true;
                if self.candidates.is_empty() {
                    self.finish();
                }
                continue;
            }
            let alone = || {
                Fit::new(
                    &shots,
                    world,
                    cancelled,
                    false,
                    self.theta.iter().map(|t| planet_at(*t)).collect(),
                )
                .with_cut(slice.deadline, slice.preempt)
                .with_stats(stats)
            };
            // Candidates not fitted on the current rows and map: alone against the field of the map.
            let todo: Vec<usize> = (0..self.candidates.len())
                .filter(|&i| self.partials.is_empty() && self.candidates[i].chi2.is_none())
                .take(BATCH)
                .collect();
            if !todo.is_empty() {
                let budget = Budget {
                    evaluations: (left / todo.len() as u64).clamp(15, 150),
                    deadline: Some(slice.deadline),
                    threads: (slice.threads / todo.len()).max(1),
                };
                let alone = alone();
                let fitted = stats.time(Part::BirthAlone, || {
                    par_map(&todo, slice.threads, |&i| {
                        alone.refine_once(&[self.candidates[i].theta], &budget)
                    })
                });
                // An alone fit cut by the deadline or a pre-emption has not settled: it keeps its
                // point and resumes from there in the next slice. One that ended before the cut
                // has settled (only re-scored later).
                for (&i, fit) in todo.iter().zip(fitted) {
                    let candidate = &mut self.candidates[i];
                    if let Some(fit) = fit {
                        candidate.theta = fit.theta[0];
                        candidate.chi2 = (!fit.cut).then_some(fit.chi2);
                    } else {
                        candidate.chi2 = Some(f64::INFINITY);
                    }
                }
                continue;
            }
            if self.partials.is_empty() {
                // Re-score every fitted candidate against the current rows and map.
                let alone = alone();
                let rescored = par_map(&self.candidates, slice.threads, |c| alone.chi2(&[c.theta]));
                for (c, chi2) in self.candidates.iter_mut().zip(rescored) {
                    // A candidate overlapping a planet born since it was fitted is out.
                    c.chi2 = Some(
                        chi2.filter(|_| !overlaps_any(&c.theta, &self.theta))
                            .unwrap_or(f64::INFINITY),
                    );
                }
                let mut ranked: Vec<&Candidate> = self
                    .candidates
                    .iter()
                    .filter(|c| c.chi2.is_some_and(f64::is_finite))
                    .collect();
                ranked.sort_by(|a, b| a.chi2.unwrap().total_cmp(&b.chi2.unwrap()));
                let shortlist_limit = if slice.tuning.probe_joint_births
                    || slice.tuning.learned_birth_weights.is_some()
                {
                    slice.tuning.joint_refits.saturating_mul(2)
                } else if slice.tuning.trace_birth_labels {
                    slice.tuning.joint_refits.saturating_mul(2).max(3)
                } else {
                    slice.tuning.joint_refits
                };
                let mut distinct: Vec<&Candidate> = Vec::new();
                for c in ranked {
                    if distinct.len() < shortlist_limit
                        && !distinct.iter().any(|d| {
                            distance(&d.theta, &c.theta) < SAME_PLANET.0
                                && (d.theta[2] - c.theta[2]).abs() < SAME_PLANET.1
                        })
                    {
                        distinct.push(c);
                    }
                }
                let features = if distinct.len() > slice.tuning.joint_refits
                    && (slice.tuning.trace_birth_labels
                        || slice.tuning.learned_birth_weights.is_some())
                {
                    let best = distinct[0].chi2.unwrap();
                    distinct
                        .iter()
                        .enumerate()
                        .map(|(rank, candidate)| birth_features(candidate, &self.theta, best, rank))
                        .collect()
                } else {
                    Vec::new()
                };
                let mut partials: Vec<_> = distinct
                    .iter()
                    .map(|c| {
                        let mut theta = self.theta.clone();
                        theta.push(c.theta);
                        Partial {
                            theta,
                            source: c.source,
                            done: false,
                            rounds: 0,
                            refinement: None,
                        }
                    })
                    .collect();
                if slice.tuning.trace_birth_labels && features.len() >= 2 {
                    // This teacher runs only for deterministic label collection. No costs, points,
                    // or outcomes flow into the real shortlist or search statistics.
                    let teacher = Fit::new(&shots, world, cancelled, false, vec![])
                        .with_contacts(&self.contacts);
                    let trials = birth_labels(&teacher, &partials, &self.theta, slice.threads);
                    let labels = trials.as_ref().map(|list| {
                        list.iter()
                            .map(|t| t.as_ref().map(|t| t.gain).filter(|g| *g > 0.))
                            .collect::<Vec<_>>()
                    });
                    eprintln!(
                        "birth-labels {}",
                        serde_json::json!({"features": features, "evidence_gain": labels})
                    );
                    if let Some(trials) = trials {
                        self.birth_menus.push(BirthMenu {
                            paths: self.paths.len(),
                            parent: self.theta.iter().copied().map(planet_at).collect(),
                            gap: features[1][1],
                            trials,
                        });
                    }
                }
                if let Some(weights) = slice.tuning.learned_birth_weights
                    && !features.is_empty()
                {
                    let mut scored: Vec<_> = partials.into_iter().zip(features).collect();
                    let score = |features: &[f64; 5]| {
                        features
                            .iter()
                            .zip(weights)
                            .map(|(x, w)| x * w)
                            .sum::<f64>()
                    };
                    scored.sort_by(|(_, a), (_, b)| score(b).total_cmp(&score(a)));
                    partials = scored.into_iter().map(|(partial, _)| partial).collect();
                } else if slice.tuning.probe_joint_births {
                    let available = slice
                        .evaluations
                        .saturating_sub(stats.evaluations() - first);
                    let width =
                        joint_probe_width(slice.tuning.joint_refits, partials.len(), available);
                    if width > 0 && !slice.cut() {
                        let budget = Budget {
                            evaluations: JOINT_PROBE_EVALUATIONS,
                            deadline: Some(slice.deadline),
                            threads: (slice.threads / width).max(1),
                        };
                        let probes = stats.time(Part::BirthJoint, || {
                            par_map(&partials, slice.threads, |partial| {
                                if slice.cut() || cancelled.load(Ordering::Relaxed) {
                                    return None;
                                }
                                joint.refine_once(&partial.theta, &budget)
                            })
                        });
                        // Keep the original ranking when the group was interrupted or incomplete.
                        // Continue from the original starts so only the ordering changes.
                        if !slice.cut()
                            && !cancelled.load(Ordering::Relaxed)
                            && probes.iter().all(|trial| {
                                trial.as_ref().is_some_and(|fit| {
                                    fit.chi2.is_finite() && !any_overlap(&fit.theta)
                                })
                            })
                        {
                            let mut scored: Vec<_> = partials.into_iter().zip(probes).collect();
                            scored.sort_by(|(_, a), (_, b)| {
                                a.as_ref()
                                    .unwrap()
                                    .chi2
                                    .total_cmp(&b.as_ref().unwrap().chi2)
                            });
                            partials = scored.into_iter().map(|(partial, _)| partial).collect();
                        }
                        left = slice
                            .evaluations
                            .saturating_sub(stats.evaluations() - first);
                    }
                }
                partials.truncate(slice.tuning.joint_refits);
                self.ray_work.shortlisted +=
                    partials.iter().filter(|p| p.source == Source::Rays).count() as u64;
                self.partials = partials;
                self.first_only = (opening || pressured) && self.partials.len() > 1;
                self.comparing_backups = false;
                self.breadth.deferred += u64::from(!opening && self.first_only);
                if self.partials.is_empty() {
                    self.finish();
                    continue;
                }
                if slice.tuning.probe_joint_births
                    && (left == 0 || slice.cut() || cancelled.load(Ordering::Relaxed))
                {
                    continue;
                }
            }
            // Joint refits, resumed from where the last slice left them.
            let active = if self.first_only {
                1
            } else {
                self.partials.len()
            };
            let todo: Vec<usize> = (0..active).filter(|&i| !self.partials[i].done).collect();
            if !todo.is_empty() {
                let part = if self.deaths_due {
                    Part::Deaths
                } else {
                    Part::BirthJoint
                };
                let each = (left / todo.len() as u64).max(30);
                let paths_len = self.paths.len();
                let threads_each = (slice.threads / todo.len()).max(1);
                let work: Vec<(usize, Vec<[f64; 3]>, Mutex<Option<PartialRefinement>>)> = todo
                    .iter()
                    .map(|&i| {
                        let p = &mut self.partials[i];
                        (i, p.theta.clone(), Mutex::new(p.refinement.take()))
                    })
                    .collect();
                let fits = stats.time(part, || {
                    par_map(&work, slice.threads, |(i, theta, state)| {
                        let counter = Stats::default();
                        let fit = Fit::new(&shots, world, cancelled, false, vec![])
                            .with_contacts(&self.contacts)
                            .with_cut(slice.deadline, slice.preempt)
                            .with_stats(&counter);
                        let mut pr = match state.lock().unwrap().take() {
                            Some(mut existing) => {
                                if existing.paths != paths_len
                                    || !existing.noise.matches(slice.noise)
                                {
                                    let order: Vec<usize> = (0..theta.len()).collect();
                                    existing.refinement.rows_changed(&fit, theta, &order);
                                    existing.refinement.used = 0;
                                    existing.paths = paths_len;
                                    existing.noise = NoiseKey::of(slice.noise);
                                }
                                existing
                            }
                            None => PartialRefinement {
                                refinement: Refinement::new(&fit, theta),
                                paths: paths_len,
                                noise: NoiseKey::of(slice.noise),
                            },
                        };
                        let budget = Budget {
                            evaluations: pr.refinement.used.saturating_add(each),
                            deadline: Some(slice.deadline),
                            threads: threads_each,
                        };
                        fit.advance_slice(&mut pr.refinement, &budget);
                        let next_theta = pr.refinement.theta(&fit, theta);
                        let finished = pr.refinement.finished();
                        (*i, next_theta, pr, finished, counter)
                    })
                });
                // A pre-empted round is not counted: at 9 paths per second every arrival would
                // otherwise use up one of `MAX_ROUNDS` and settle refits far from converged.
                let preempted = slice.preempt.load(Ordering::Relaxed);
                for (i, next_theta, pr, finished, counter) in fits {
                    let p = &mut self.partials[i];
                    p.rounds += usize::from(!preempted);
                    p.theta = next_theta;
                    p.done = finished || (!preempted && p.rounds >= slice.tuning.max_rounds);
                    p.refinement = Some(pr);
                    stats.absorb(&counter);
                }
                continue;
            }
            // The active refits have settled: adopt the best if it beats the map's evidence.
            let parent = mode_at(&joint, &self.theta).map_or(f64::NEG_INFINITY, |m| m.log_evidence);
            let paths_len = self.paths.len();
            let child = self.partials[..active]
                .iter()
                .filter(|p| !any_overlap(&p.theta))
                .filter(|p| {
                    p.source != Source::Contact
                        || joint.trajectory_chi2(&p.theta[..p.theta.len() - 1])
                            - joint.trajectory_chi2(&p.theta)
                            >= 1.0
                })
                .filter_map(|p| {
                    let cached = p
                        .refinement
                        .as_ref()
                        .filter(|pr| pr.paths == paths_len && pr.noise.matches(slice.noise))
                        .map(|pr| &pr.refinement);
                    joint
                        .log_evidence_after(&p.theta, cached, 1)
                        .map(|ev| (ev, p))
                })
                .max_by(|a, b| a.0.total_cmp(&b.0));
            if self.first_only {
                self.first_only = false;
                // Preserve the first fit. After a weak result the ordinary comparison includes
                // it alongside its backups, which still have their original starts.
                if !parent.is_finite() || child.is_none_or(|(evidence, _)| evidence - parent < 1.0)
                {
                    if !opening && slice.tuning.adaptive_joint {
                        self.comparing_backups = true;
                        self.breadth.fallbacks += 1;
                    }
                    continue;
                }
            }
            let deaths = self.deaths_due;
            self.deaths_due = false;
            self.death_from_cap = false;
            match child {
                Some((evidence, partial))
                    if evidence > parent
                        && (deaths || partial.theta.len() <= slice.max_planets) =>
                {
                    if self.comparing_backups && !std::ptr::eq(partial, &self.partials[0]) {
                        self.breadth.backup_wins += 1;
                    }
                    self.comparing_backups = false;
                    self.ray_work.accepted += u64::from(partial.source == Source::Rays);
                    let theta = partial.theta.clone();
                    self.deaths_due = !deaths;
                    if !deaths {
                        // The candidates stay as warm starts (re-scored next round); the one just
                        // born is spent.
                        let born = *theta.last().unwrap();
                        self.candidates.retain(|c| distance(&c.theta, &born) > 20.0);
                    }
                    self.theta = theta;
                    changed = true;
                    self.partials.clear();
                    self.seeded = false;
                    if opening && !deaths {
                        return SearchStep::YieldedBirth;
                    }
                }
                _ if deaths => self.partials.clear(),
                _ => self.finish(),
            }
        }
        if changed {
            SearchStep::Changed
        } else {
            SearchStep::Unchanged
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::estimator::noise::ModelError;
    use crate::map::PlanetMap;
    use crate::protocol::Point;
    use crate::simulation::{ShotObservation, simulate_shot};
    use std::time::Duration;

    fn shots() -> Vec<Shot> {
        let truth = PlanetMap {
            planets: vec![
                Planet {
                    x: 500.0,
                    y: 500.0,
                    radius: 30.0,
                    mass: 2700.0,
                },
                Planet {
                    x: 1200.0,
                    y: 700.0,
                    radius: 30.0,
                    mass: 2700.0,
                },
            ],
        };
        let world = WorldParameters::default();
        [
            ((350.0, 500.0), 0.0),
            ((1050.0, 700.0), 0.0),
            ((900.0, 600.0), 150.0),
        ]
        .into_iter()
        .map(|((x, y), angle)| {
            let start = ShotObservation {
                player_id: 1,
                angle_degrees: angle,
                velocity: 6.0,
                points: vec![Point { x, y }],
            };
            let path = simulate_shot(&truth, &start, world, 400).unwrap();
            Shot::new(
                ShotObservation {
                    points: path.points,
                    ..start
                },
                None,
                world,
            )
        })
        .collect()
    }

    fn slice<'a>(
        cancelled: &'a AtomicBool,
        stats: &'a Stats,
        noise: &'a Noise,
        evaluations: u64,
    ) -> Slice<'a> {
        Slice {
            evaluations,
            deadline: Instant::now() + Duration::from_secs(60),
            threads: 2,
            max_planets: 24,
            cancelled,
            preempt: cancelled,
            stats,
            noise,
            spawns: &[],
            tuning: Box::leak(Box::default()),
        }
    }

    #[test]
    fn live_row_selection_compacts_paths_but_keeps_every_contact_term() {
        use crate::estimator::rows::thin_rows;
        let mut shots = shots();
        for (index, shot) in shots.iter_mut().enumerate() {
            shot.contact = Some(Contact {
                point: Point {
                    x: 499.0,
                    y: 527.0 + 2.0 * index as f32,
                },
                allowance: 0.5,
            });
        }
        let world = WorldParameters::default();
        let (cancelled, stats) = (AtomicBool::new(false), Stats::default());
        let noise = Noise::new(ModelError::PRIOR, &[], &shots, Some(24));
        let mut search = Search::new();
        for shot in &shots {
            search.add_path(shot, &slice(&cancelled, &stats, &noise, 20));
        }
        let mut historical = thin_rows(&shots, 1);
        apply(&mut historical, &noise);
        let compact = search.thin(&noise, 1);
        assert_eq!(
            compact.len(),
            1,
            "paths with no retained rows need no wrapper"
        );
        let theta = [[500.0, 500.0, 30.0]];
        let full = Fit::new(&historical, world, &cancelled, true, vec![]);
        let live =
            Fit::new(&compact, world, &cancelled, false, vec![]).with_contacts(&search.contacts);
        let without = Fit::new(&compact, world, &cancelled, false, vec![]);
        let expected = full.evaluate(&theta, true, 1).unwrap();
        assert_eq!(live.evaluate(&theta, true, 1).unwrap(), expected);
        assert_eq!(
            expected.0.len() - without.evaluate(&theta, true, 1).unwrap().0.len(),
            shots.len()
        );
    }

    #[test]
    fn unmatched_impact_seeds_a_planet_only_with_trajectory_support() {
        use crate::estimator::tests::{planet, shot_in, shot_with_contact, world_of};
        let truth = world_of(vec![planet(800.0, 500.0, 34.0)]);
        let impact = shot_with_contact(
            &shot_in(&truth, (650.0, 500.0), 0.0, 6.0),
            &[Point {
                x: 1800.0,
                y: 1000.0,
            }],
        );
        assert!(impact.contact.is_some());
        let mut straight = impact.obs.clone();
        straight.points = (0..20)
            .map(|tick| Point {
                x: 650.0 + 6.0 * tick as f32,
                y: 500.0,
            })
            .collect();
        let straight_contact = Contact {
            point: straight.points.last().unwrap().clone(),
            allowance: 0.5,
        };
        let straight = Shot::new(straight, Some(straight_contact), WorldParameters::default());
        let (cancelled, stats) = (AtomicBool::new(false), Stats::default());
        let noise = Noise::new(ModelError::PRIOR, &[], &[], Some(24));
        let slice = slice(&cancelled, &stats, &noise, 300);

        let candidate =
            contact_seed(&impact, &[], &slice).expect("a curved path supports the seed");
        assert!(
            distance(&candidate, &[800.0, 500.0, 34.0]) < 10.0,
            "{candidate:?}"
        );
        assert!(contact_seed(&straight, &[], &slice).is_none());
        assert!(contact_seed(&impact, &[[800.0, 500.0, 34.0]], &slice).is_none());
        // A matched surface is not the only geometry guard. This disk overlaps every viable seed.
        assert!(contact_seed(&impact, &[[808.0, 500.0, 22.0]], &slice).is_none());
    }

    #[test]
    fn search_can_adopt_a_planet_from_a_contact_seed_without_ordinary_seeds() {
        use crate::estimator::tests::{planet, shot_in, shot_with_contact, world_of};
        let truth = world_of(vec![planet(800.0, 500.0, 34.0)]);
        let impact = shot_with_contact(
            &shot_in(&truth, (650.0, 500.0), 0.0, 6.0),
            &[Point {
                x: 1800.0,
                y: 1000.0,
            }],
        );
        let (cancelled, stats) = (AtomicBool::new(false), Stats::default());
        let noise = Noise::new(ModelError::PRIOR, &[], &[], Some(24));
        let tuning = SearchTuning {
            contact_seeds: true,
            max_seeds: 0,
            ..SearchTuning::default()
        };
        let mut slice = slice(&cancelled, &stats, &noise, 300);
        slice.tuning = &tuning;
        let mut search = Search::new();
        search.add_path(&impact, &slice);
        for _ in 0..10 {
            if search.idle() {
                break;
            }
            search.step(&slice);
        }
        let [found] = search.theta.as_slice() else {
            panic!("planets: {:?}", search.theta)
        };
        assert!(distance(found, &[800.0, 500.0, 34.0]) < 2.0, "{found:?}");
    }

    /// A map holding a planet too small for its field (P18's concentric split): the unexplained
    /// windows point at its centre, but no seed may overlap it.
    #[test]
    fn no_seed_overlaps_a_planet_of_the_map() {
        use crate::estimator::tests::{planet, shot_in, shot_with_contact, world_of};
        let truth = world_of(vec![planet(800.0, 500.0, 36.0)]);
        let shots: Vec<Shot> = [
            ((650.0, 500.0), 0.0),
            ((800.0, 650.0), 270.0),
            ((950.0, 520.0), 180.0),
        ]
        .into_iter()
        .map(|(start, angle)| shot_with_contact(&shot_in(&truth, start, angle, 6.0), &[]))
        .collect();
        let cancelled = AtomicBool::new(false);
        let world = WorldParameters::default();
        let joint = Fit::new(&shots, world, &cancelled, true, vec![]);
        let map = [[800.0, 500.0, 25.0]];
        let unexplained = joint.unexplained(&map);
        assert!(unexplained[0].significance > SEED_SIGNIFICANCE);
        let towards_centre = unexplained.iter().take(20).all(|w| {
            let (dx, dy) = (800.0 - w.position[0], 500.0 - w.position[1]);
            dx * w.acceleration[0] + dy * w.acceleration[1] > 0.0
        });
        assert!(towards_centre);
        let seeds = seeds(
            &joint.unexplained(&map),
            &map,
            world,
            &SearchTuning::default(),
        );
        assert!(seeds.iter().all(|s| !overlapping(s, &map[0])), "{seeds:?}");
    }

    /// A path that arrives mid-search is absorbed: the pending candidates survive it and the
    /// search has work again.
    #[test]
    fn a_new_path_keeps_pending_work() {
        let (cancelled, stats) = (AtomicBool::new(false), Stats::default());
        let noise = Noise::new(ModelError::PRIOR, &[], &shots(), Some(24));
        let shots = shots();
        let mut search = Search::new();
        search.add_path(&shots[0], &slice(&cancelled, &stats, &noise, 20));
        search.add_path(&shots[1], &slice(&cancelled, &stats, &noise, 20));
        // Enough work for seeds and alone fits, not for a joint refit to settle.
        search.step(&slice(&cancelled, &stats, &noise, 20));
        assert!(!search.candidates.is_empty() && !search.idle());
        let pending = search.candidates.len();
        search.add_path(&shots[2], &slice(&cancelled, &stats, &noise, 20));
        assert_eq!(search.candidates.len(), pending);
        assert!(search.pending);
    }

    #[test]
    fn extra_removal_obeys_the_contact_gate_and_runs_once_per_path() {
        let mut search = Search::new();
        search.theta = vec![[500., 500., 30.]; 23];
        assert!(!search.extra_removal_due(ExtraRemoval::At24));
        search.theta.push([800., 500., 30.]);
        assert!(!search.extra_removal_due(SearchTuning::default().extra_removal));
        assert!(search.extra_removal_due(ExtraRemoval::At24));
        let mut shot = shots().remove(0);
        shot.contact = Some(Contact {
            point: Point { x: 830., y: 500. },
            allowance: 0.5,
        });
        search.paths.push(shot);
        assert!(!search.extra_removal_due(ExtraRemoval::UnmatchedAt24));
        search.theta[23][0] = 900.;
        assert!(search.extra_removal_due(ExtraRemoval::UnmatchedAt24));
        search.cap_trial_done = true;
        assert!(!search.extra_removal_due(ExtraRemoval::At24));
        assert!(!search.extra_removal_due(ExtraRemoval::UnmatchedAt24));
    }

    /// Slices make progress and the search ends idle with planets found; at the planet cap no
    /// birth is attempted.
    #[test]
    fn slices_grow_the_map_until_idle() {
        let (cancelled, stats) = (AtomicBool::new(false), Stats::default());
        let noise = Noise::new(ModelError::PRIOR, &[], &shots(), Some(24));
        let mut search = Search::new();
        for shot in &shots() {
            search.add_path(shot, &slice(&cancelled, &stats, &noise, 300));
        }
        let mut rounds = 0;
        while !search.idle() && rounds < 200 {
            search.step(&slice(&cancelled, &stats, &noise, 300));
            rounds += 1;
        }
        assert!(search.idle(), "not idle after {rounds} slices");
        assert!(!search.theta.is_empty());

        let mut capped = Search::new();
        for shot in &shots() {
            capped.add_path(shot, &slice(&cancelled, &stats, &noise, 300));
        }
        let mut limited = slice(&cancelled, &stats, &noise, 300);
        limited.max_planets = 0;
        capped.step(&limited);
        assert!(capped.idle() && capped.theta.is_empty());
    }

    #[test]
    fn short_joint_screen_falls_back_if_it_cannot_check_the_whole_menu() {
        assert_eq!(joint_probe_width(3, 5, 19), 0);
        assert_eq!(joint_probe_width(3, 5, 20), 5);
        assert_eq!(joint_probe_width(3, 8, 24), 6);
        assert_eq!(joint_probe_width(3, 3, 24), 0);
    }

    #[test]
    fn opening_birth_tries_backup_if_first_joint_fit_fails_exact_check() {
        let shots = shots();
        let (cancelled, stats) = (AtomicBool::new(false), Stats::default());
        let noise = Noise::new(ModelError::PRIOR, &[], &shots[..2], Some(24));
        let mut slice = slice(&cancelled, &stats, &noise, 300);
        slice.max_planets = 2;
        let mut search = Search::new();
        search.add_path(&shots[0], &slice);
        search.add_path(&shots[1], &slice);
        let parent = [1200.0, 700.0, 30.0];
        search.theta = vec![parent];
        search.first_only = true;
        search.partials = vec![
            Partial {
                theta: vec![parent, parent],
                source: Source::Ordinary,
                done: true,
                rounds: 1,
                refinement: None,
            },
            Partial {
                theta: vec![parent, [500.0, 500.0, 30.0]],
                source: Source::Ordinary,
                done: false,
                rounds: 0,
                refinement: None,
            },
        ];
        assert_eq!(search.step(&slice), SearchStep::YieldedBirth);
        assert_eq!(search.theta.len(), 2, "{:?}", search.theta);
        assert!(distance(&search.theta[1], &[500.0, 500.0, 30.0]) < 2.0);
    }

    #[test]
    fn default_live_search_jointly_refits_only_the_leader() {
        let defaults = SearchTuning::default();
        assert_eq!(defaults.joint_refits, 1);
        assert_eq!(defaults.death_trials, 1);
        assert_eq!(defaults.death_delta_cap, Some(DEATH_DELTA_CAP));
    }

    #[test]
    fn death_delta_cap_skips_strong_non_cap_planets_but_keeps_exceptions() {
        let shots = shots();
        let (cancelled, stats) = (AtomicBool::new(false), Stats::default());
        let noise = Noise::new(ModelError::PRIOR, &[], &shots, Some(24));
        let tuning = SearchTuning {
            death_trials: 1,
            death_delta_cap: Some(200.0),
            ..SearchTuning::default()
        };
        let mut slice = slice(&cancelled, &stats, &noise, 1);
        slice.tuning = &tuning;
        // Two well-supported true planets: both have huge leave-one-out delta-chi2 and r=30.
        let mut search = Search::new();
        for shot in &shots {
            search.add_path(shot, &slice);
        }
        search.theta = vec![[500.0, 500.0, 30.0], [1200.0, 700.0, 30.0]];
        search.deaths_due = true;
        search.death_from_cap = false;
        search.partials.clear();
        // Run one iteration: the death gate should prune the strong planet and clear deaths_due.
        let mut no_seed_slice = slice;
        let no_seed_tuning = SearchTuning {
            max_seeds: 0,
            ..tuning
        };
        no_seed_slice.tuning = &no_seed_tuning;
        search.step(&no_seed_slice);
        assert!(!search.deaths_due);
        assert_eq!(search.theta.len(), 2);

        // With r <= 21, the exception keeps the death trial even at high delta-chi2.
        let mut min_r = Search::new();
        for shot in &shots {
            min_r.add_path(shot, &no_seed_slice);
        }
        min_r.theta = vec![[500.0, 500.0, 20.5], [1200.0, 700.0, 30.0]];
        min_r.deaths_due = true;
        min_r.death_from_cap = false;
        min_r.partials.clear();
        min_r.step(&no_seed_slice);
        assert!(min_r.deaths_due && min_r.partials.len() == 1);
    }

    #[test]
    fn only_a_busy_arrival_defers_the_late_shortlist_until_the_next_slice() {
        let shots = shots();
        let stop = AtomicBool::new(false);
        let noise = Noise::new(ModelError::PRIOR, &[], &shots, Some(24));
        for (adaptive, busy) in [(true, true), (false, true), (true, false)] {
            let stats = Stats::default();
            let tuning = SearchTuning {
                adaptive_joint: adaptive,
                joint_refits: 3,
                ..Default::default()
            };
            let mut slice = slice(&stop, &stats, &noise, 1);
            slice.tuning = &tuning;
            let mut search = Search::new();
            for _ in 0..12 {
                search.add_path(&shots[0], &slice);
            }
            if !busy {
                search.finish();
            }
            search.add_path(&shots[1], &slice);
            search.seeded = true;
            search.candidates = [[500., 500., 30.], [1200., 700., 30.]]
                .into_iter()
                .map(|theta| Candidate {
                    theta,
                    source: Source::Ordinary,
                    chi2: Some(0.),
                })
                .collect();
            search.step(&slice);
            assert_eq!(search.partials.len(), 2);
            assert_eq!(search.first_only, adaptive && busy);
            search.step(&slice);
            assert!(!search.first_only);
            assert_eq!(search.breadth.widened, u64::from(adaptive && busy));
        }
    }

    #[test]
    fn late_pressure_defers_backups_once_but_does_not_discard_them() {
        let shots = shots();
        let (stop, stats) = (AtomicBool::new(false), Stats::default());
        let noise = Noise::new(ModelError::PRIOR, &[], &shots[..1], Some(24));
        let mut slice = slice(&stop, &stats, &noise, 1);
        let tuning = SearchTuning {
            adaptive_joint: true,
            ..Default::default()
        };
        slice.tuning = &tuning;
        let mut search = Search::new();
        for _ in 0..13 {
            search.add_path(&shots[0], &slice);
        }
        // An overlapping start is unambiguously invalid, unlike a distant
        // planet that may still improve evidence over an incomplete parent.
        let parent = [1200., 700., 30.];
        search.theta = vec![parent];
        search.partials = vec![
            Partial {
                theta: vec![parent, parent],
                source: Source::Ordinary,
                done: true,
                rounds: 1,
                refinement: None,
            },
            Partial {
                theta: vec![parent, [500., 500., 30.]],
                source: Source::Ordinary,
                done: true,
                rounds: 1,
                refinement: None,
            },
        ];
        search.first_only = true;
        assert!(search.pressured);
        // Scoring the parent consumes this one-evaluation slice. The
        // fallback must survive the cut and resume with the full menu.
        assert_eq!(search.step(&slice), SearchStep::Unchanged);
        assert_eq!(search.breadth.fallbacks, 1);
        assert_eq!(search.step(&slice), SearchStep::Changed);
        assert_eq!(search.theta, vec![parent, [500., 500., 30.]]);
        assert_eq!(search.breadth.fallbacks, 1);
        assert_eq!(search.breadth.backup_wins, 1);
    }

    #[test]
    fn default_birth_search_yields_through_path_twelve() {
        let shots = shots();
        let (cancelled, stats) = (AtomicBool::new(false), Stats::default());
        let noise = Noise::new(ModelError::PRIOR, &[], &shots[..1], Some(24));
        for (paths, expected) in [(12, SearchStep::YieldedBirth), (13, SearchStep::Changed)] {
            let slice = slice(&cancelled, &stats, &noise, 1);
            let mut search = Search::new();
            for _ in 0..paths {
                search.add_path(&shots[0], &slice);
            }
            search.first_only = paths == 12;
            search.partials = vec![
                Partial {
                    theta: vec![[500.0, 500.0, 30.0]],
                    source: Source::Ordinary,
                    done: true,
                    rounds: 1,
                    refinement: None,
                },
                Partial {
                    theta: vec![[1800.0, 1000.0, 30.0]],
                    source: Source::Ordinary,
                    done: paths > 12,
                    rounds: 0,
                    refinement: None,
                },
            ];
            assert_eq!(search.step(&slice), expected);
            assert_eq!(search.theta, vec![[500.0, 500.0, 30.0]]);
        }
    }
}
