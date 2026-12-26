//! Planet-map estimator (v2). The default belief is a flat world (no planets); a planet is
//! admitted only when trajectory evidence supports it.
//!
//! Estimation compares the model's gravity field with the field implied by the observed paths
//! (`window`: windowed velocity-change comparison with the engine's exact discrete kernel); no
//! dynamics are simulated in the fit. The likelihood (`noise`) is the exact measurement floor
//! plus a model-error process for the field of planets not found yet, whose two scalars are
//! estimated from prequential residuals and frozen within each operation. `fit` jointly fits K
//! planets `(x, y, radius)` to the rows of every path.
//!
//! The live map is maintained incrementally (`search`): each new path first gets a local refit of
//! the planets near it, and that map is published at once; bounded slices of birth work then
//! continue the planet search on a thinned row set, with state that survives across slices and
//! new paths. The published belief carries one map and no alternatives. The map the search keeps
//! is refit on all rows for publication, which also gives the covariance. A background audit
//! (`audit`) rebuilds the map from scratch (`rebuild`) and replaces the maintained map only when
//! its evidence on all rows is higher.
//!
//! Surface contacts (`contacts`) are extra evidence only: a robust surface likelihood in the
//! joint fit (a contact lies on the surface of the planet it hit within its penetration
//! allowance, or comes from a planet the map does not hold) that never creates a planet. Every
//! map, the flat one included, carries one term per contact, so maps are compared on the same
//! contacts. Oracle planets are never an input.
mod audit;
mod contacts;
mod count;
mod eval;
mod fit;
mod fog;
mod lm;
mod noise;
mod rebuild;
mod residual;
mod rows;
mod search;
pub mod sparse;
mod tuning;
mod window;
mod work;

pub use count::{CountChange, CountPosterior, CountPrior, LearnedCount};
pub use eval::{
    BeliefUncertainty, belief_uncertainty, exact_chi2, position_rmse, residual_posterior,
    shot_observations, shot_position_rmse, synthetic_world,
};
pub use fog::{
    Fog, FogModel, FogSummary, PathInformation, fog as unseen_fog, information as fog_information,
    timeline as fog_timeline,
};
pub use residual::{
    GATE_ACCELERATION, ResidualCorrection, ResidualCursor, ResidualGate, ResidualModel,
    ResidualPosterior,
};
pub use search::{BirthMenu, BirthTrial, BreadthWork, RayWork};
pub use tuning::{ExtraRemoval, SearchTuning};
pub use work::{CeilingViolation, Part, PartCeilings, PartReport, UpdateReport};

use crate::map::PlanetMap;
use crate::protocol::{Point, ServerEvent};
use crate::simulation::{ShotObservation, WorldParameters};
use crate::strategy::MapBelief;
use audit::{Audit, Stage};
use fit::{CONTACT_MATCH, Evidence, Fit, planet_at};
use noise::{Admissible, ModelError, Noise, TickMask};
use search::{ProposalOutcome, Search, SearchStep, Slice};
use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use window::PathData;
use work::{Stats, cores};

/// No refit is forced to its end before this: planets are still being found then, and a long refit
/// holds that up.
const UNCUT_REFITS_FROM: Duration = Duration::from_secs(20);
/// Default cap on the number of planets in a map when the count is not known: the top of the
/// count prior's plausible range (24 + 2 sd). Raised from 24 once overlapping planets were
/// excluded (P21): with them excluded, caps 24, 32 and 64 gave the same maps on 24-planet replays,
/// and 32 finds 26-planet worlds without `--planets` (`docs/estimator-experiments.md`).
pub const DEFAULT_MAX_PLANETS: usize = 32;
/// Default evaluations of one search slice.
pub const DEFAULT_SLICE_EVALUATIONS: u64 = 300;
/// Default wall-clock ceiling of one search slice.
pub const DEFAULT_SLICE_CEILING: Duration = Duration::from_millis(250);
/// Default search slices owed after each new path.
pub const DEFAULT_SLICES_PER_PATH: usize = 6;
/// Evaluations of the full-row refit of the published map.
const POLISH_EVALUATIONS: u64 = 600;
/// Default player radius with slack for f32 position rounding.
const SPAWN_CLEARANCE: f64 = 4.0 - 0.001;
/// Allow for the fitted radius approaching its lower bound asymptotically.
const SUSPECT_RADIUS: f64 = fit::RADIUS_RANGE.0 + 0.001;
/// When the live queue drains, a due refit gets priority over discovery after this
/// many paths. Slow aims allow more discovery at the cost of less frequent covariance
/// and count-limit updates. Both schedules retain the wall ceiling.
const POLISH_STARVED_PATHS: usize = 8;
const PRESSURED_POLISH_STARVED_PATHS: usize = 32;
/// Count-limit warning (P23): a polished map at the planet cap whose residual correction still
/// reaches this acceleration somewhere is evidence of a planet the cap leaves out. Measured: at
/// most 0.015 (the third largest of five) on correct counts at the cap, at least 0.094 with two
/// or more planets left out (`docs/estimator-experiments.md`).
pub const COUNT_LIMIT_ACCELERATION: f64 = 0.03;
/// The warning holds when `COUNT_LIMIT_HITS` of the last `COUNT_LIMIT_WINDOW` polished maps at
/// the cap exceed `COUNT_LIMIT_ACCELERATION`.
pub const COUNT_LIMIT_WINDOW: usize = 5;
pub const COUNT_LIMIT_HITS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CovarianceUnavailableReason {
    /// No covariance was computed (the belief did not come from the estimator).
    NotComputed,
    /// The published map has no planets: uncertainty about planets not yet found is not modelled.
    NoPlanets,
    /// The full-row refit ran, but its Laplace evidence or posterior covariance could not be
    /// computed (a non-finite residual or a failed Cholesky factorization).
    FactorizationFailed,
}

/// Whether the data determine a planet of a published map (its covariance is the posterior under
/// the Gaussian prior, so it always exists; this says how far to trust it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Identifiability {
    /// Every posterior sd of `[x, y, radius]` is at most half the prior sd.
    Identified,
    /// The prior carries much of the precision: the sds are honest but wide.
    PriorDominated,
    /// The planet sits at a bound of the radius range or the battlefield, where the Gaussian
    /// approximation does not hold (the sds may be too small or too large).
    AtBound,
}

/// Why the planet search has work left in the published belief.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchLimit {
    /// The map has the maximum number of planets, so growing it is not attempted (a supported
    /// extra planet may or may not exist).
    PlanetCap,
    /// A search slice was cut by its wall-clock ceiling.
    TimeBudget,
    /// The search has work left: a slice reached its evaluation limit, or the slices owed after
    /// the latest path have not all run.
    WorkBudget,
}

/// Whether the planet cap may be below the map's true count (P23). A warning only: the cap is
/// never raised automatically.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct CountLimit {
    /// The cap: the known count (`--planets`), else `max_planets`.
    pub cap: usize,
    /// The published map holds `cap` planets.
    pub at_cap: bool,
    /// Paths of the epoch when the rule (`count_limited`) first held; latched for the map epoch.
    /// `None`: it has not held (no evidence of more planets than the cap, which is not evidence
    /// that there are none).
    pub detected_at_path: Option<usize>,
    /// Largest residual-correction magnitude of each of the latest polished maps at the cap,
    /// oldest first (at most `COUNT_LIMIT_WINDOW`); `None` where no correction was applied (its
    /// gate: the model error or the correction below `GATE_ACCELERATION`), which counts as below
    /// the threshold.
    pub recent_magnitudes: Vec<Option<f64>>,
}

impl CountLimit {
    pub fn limited(&self) -> bool {
        self.detected_at_path.is_some()
    }
}

/// The count-limit rule on the latest magnitudes of polished maps at the cap.
fn count_limited(recent: &[Option<f64>]) -> bool {
    recent
        .iter()
        .rev()
        .take(COUNT_LIMIT_WINDOW)
        .filter(|m| m.is_some_and(|m| m > COUNT_LIMIT_ACCELERATION))
        .count()
        >= COUNT_LIMIT_HITS
}

/// A completed trajectory, its prepared windowed comparison (`None` when it is too short for a
/// window) and its possible terminal contact, classified with the players known when it finished.
#[derive(Clone, Debug)]
struct Shot {
    obs: ShotObservation,
    contact: Option<contacts::Contact>,
    path: Option<PathData>,
}

impl Shot {
    /// Surviving samples only. The launch can be duplicated and the last
    /// dot can be the collision itself. Chords between samples are not ticks.
    fn survives_inside(&self, disk: [f64; 3]) -> bool {
        if self
            .path
            .as_ref()
            .is_some_and(|path| !path.may_cross_planet(disk))
        {
            return false;
        }
        let points = window::without_duplicate_launch(&self.obs.points);
        points
            .iter()
            .skip(1)
            .take(points.len().saturating_sub(2))
            .any(|q| {
                let dx = f64::from(q.x) - disk[0];
                let dy = f64::from(q.y) - disk[1];
                dx * dx + dy * dy < disk[2] * disk[2]
            })
    }

    /// The noise of the path is the measurement floor alone (`noise::apply` adds a model error).
    fn new(
        obs: ShotObservation,
        contact: Option<contacts::Contact>,
        world: WorldParameters,
    ) -> Self {
        let path = PathData::new(&obs.points, obs.angle_degrees, obs.velocity, world);
        Self { obs, contact, path }
    }
}

/// Hash finite observations for lookup. Equality still decides collisions, including
/// signed zero, so the same capture keeps exactly the same evidence.
fn observation_hash(observation: &ShotObservation) -> u64 {
    let mut state = DefaultHasher::new();
    observation.player_id.hash(&mut state);
    for value in [observation.angle_degrees, observation.velocity] {
        (if value == 0.0 { 0 } else { value.to_bits() }).hash(&mut state);
    }
    observation.points.len().hash(&mut state);
    for point in &observation.points {
        for value in [point.x, point.y] {
            (if value == 0.0 { 0 } else { value.to_bits() }).hash(&mut state);
        }
    }
    state.finish()
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpawnRemoval {
    Off,
    Clearance,
    ClearanceAndPotential,
}

/// Limits and switches of an estimator. Loadable from JSON (`devtool eval --config`): missing keys
/// take the defaults, unknown keys are errors; `threads` and `ceilings` are not configurable there.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Maximum number of planets in a map when the count is not known (`planets` is `None`).
    pub max_planets: usize,
    /// The known total planet count of the map (the server's `planets` setting, which it does not
    /// send). `Some(n)` fixes the count: `n - K` planets are unseen and the cap is `n`. `None`: the
    /// unseen count comes from a broad prior on the total (`noise::unseen`), capped by
    /// `max_planets`.
    pub planets: Option<usize>,
    /// Dynamic planet count (P25, `count.rs`): without `planets`, fix the count at
    /// `count::LEARN_START`, raise it by one on the count-limit warning and lower it by one on the
    /// too-high signal; `Estimator::carry_count` takes it to the next map. With `planets` it
    /// starts from that count (P26).
    pub learn_planets: bool,
    /// With `learn_planets`, carry the count and its prior to the next map (P26; off for servers
    /// whose count varies between maps).
    pub carry_planets: bool,
    /// Evaluations of one search slice (checked between batches of refits, so a slice may exceed
    /// it a little). Deterministic: the same paths and limits give the same belief whatever the
    /// load, as long as `slice_ceiling` does not cut a slice and no audit is adopted. The polish
    /// of the published map may be cut by the ceiling; a completed one can become the maintained
    /// map (`refresh_every`).
    pub slice_evaluations: u64,
    /// Wall-clock ceiling of a slice (`None`: no ceiling); the best map so far is kept when it is hit.
    #[serde(rename = "slice_ceiling_ms", with = "tuning::optional_ms")]
    pub slice_ceiling: Option<Duration>,
    /// Slices owed after each new path.
    pub slices_per_path: usize,
    /// Extra interruptible search slices after the normal budget and polish,
    /// only during quiet periods with unexplained contacts or a contradicted disk.
    pub recovery_slices: usize,
    /// Take a completed full-row refit back into the maintained map and the noise estimate
    /// (`refresh`) when at least this many paths came since the last time. `None`: the refit only
    /// shapes the published map. Taking every refit back finds planets sooner but also adds
    /// planets that do not exist, some of them for the rest of the map.
    pub refresh_every: Option<usize>,
    /// Once a refit taken back leaves quiet noise, the map is settled: new paths are only recorded,
    /// without local adjustment or search, and a refit follows after this long. Local adjustments
    /// use thinned rows and undo the refit's accuracy. A path the settled map does not explain
    /// brings the refit forward; ordinary work resumes if the refit does not explain it either.
    /// An unsettled map gets a refit that nothing cuts after this long, from `UNCUT_REFITS_FROM`
    /// on. `None`, or without a `slice_ceiling` (replays that must not depend on the clock): every
    /// path is adjusted to and searched on.
    #[serde(rename = "settled_refit_ms", with = "tuning::optional_ms")]
    pub settled_refit: Option<Duration>,
    /// Allow a quiet slice to test a planet contradicted by paths or spawns.
    pub targeted_removal: bool,
    /// Spend the first quiet check after this many ordinary slices, if possible.
    /// None waits for settlement. The check still charges the recovery budget.
    pub removal_after_slices: Option<usize>,
    /// Additional evidence allowed to nominate a disk for guarded recovery.
    pub spawn_removal: SpawnRemoval,
    /// Threads of the live search; the audit uses half of them.
    #[serde(skip)]
    pub threads: usize,
    /// Run the background audit. Off by default, because an adopted audit depends on timing; the
    /// live map leaves it off too (P13: no measured benefit at 2.2 times the CPU).
    pub audit_enabled: bool,
    /// Wall-clock ceilings per part of the update; exceeded ones are listed in `last_report`.
    #[serde(skip)]
    pub ceilings: PartCeilings,
    /// Model the field of planets not found yet as an error correlated along each path. `false`
    /// is the ablation: errors of the same estimated size, independent from row to row.
    pub correlated_errors: bool,
    /// Constants of the live planet search.
    pub search: SearchTuning,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            max_planets: DEFAULT_MAX_PLANETS,
            planets: None,
            learn_planets: false,
            carry_planets: true,
            slice_evaluations: DEFAULT_SLICE_EVALUATIONS,
            slice_ceiling: Some(DEFAULT_SLICE_CEILING),
            slices_per_path: DEFAULT_SLICES_PER_PATH,
            recovery_slices: 24,
            refresh_every: Some(16),
            settled_refit: Some(Duration::from_secs(3)),
            targeted_removal: true,
            removal_after_slices: None,
            spawn_removal: SpawnRemoval::Off,
            threads: cores(),
            audit_enabled: false,
            ceilings: PartCeilings::default(),
            correlated_errors: true,
            search: SearchTuning::default(),
        }
    }
}

impl Settings {
    /// The refit interval of a settled map, if this estimator settles maps.
    fn settling(&self) -> Option<Duration> {
        self.slice_ceiling.and(self.settled_refit)
    }

    /// The planet cap: the known count, else `max_planets`.
    pub fn cap(&self) -> usize {
        self.planets.unwrap_or(self.max_planets)
    }

    fn slice<'a>(
        &'a self,
        cancelled: &'a AtomicBool,
        preempt: &'a AtomicBool,
        stats: &'a Stats,
        noise: &'a Noise,
        spawns: &'a [[f32; 2]],
    ) -> Slice<'a> {
        Slice {
            spawns,
            noise,
            evaluations: self.slice_evaluations,
            deadline: Instant::now() + self.slice_ceiling.unwrap_or(Duration::from_secs(24 * 3600)),
            threads: self.threads,
            max_planets: self.cap(),
            tuning: &self.search,
            cancelled,
            preempt,
            stats,
        }
    }
}

pub struct Estimator {
    players: BTreeMap<u32, Point>,
    spawns: Vec<[f32; 2]>,
    /// Every path of the map epoch. Their noise is whatever the last polish set; every user sets
    /// the noise it needs (`noise::apply`, `with_noise`).
    shots: Vec<Shot>,
    shots_by_hash: HashMap<u64, Vec<usize>>,
    impact_contacts: std::sync::Arc<crate::strategy::contact_grid::ContactGrid>,
    /// The ticks of the first paths of `shots` stamped on the candidate-centre raster (extended
    /// path by path; every noise of the epoch starts from it).
    mask: TickMask,
    /// The path sections the residual correction is built from.
    ground: residual::NewGround,
    /// Two-slot cache of `Admissible` keyed on `(mask.paths(), planet bits)` so slices, polishes
    /// and publishes reuse the EDT when the tick mask and planet set are unchanged.
    admissible_cache: [Option<AdmissibleCache>; 2],
    /// Prequential residuals of the latest paths (at most `noise::WINDOW`).
    series: Vec<noise::Series>,
    /// The model-error scalars of the current fits: estimated from `series` without the latest
    /// path's.
    model: ModelError,
    search: Search,
    /// Paths already given to the search (the rest were ingested when an update was cancelled).
    searched: usize,
    audit: Option<Audit>,
    belief: Option<MapBelief>,
    /// Search slices still owed for the latest path.
    slices_left: usize,
    recovery_used: usize,
    /// The published map has not been polished since the latest search change.
    polish_due: bool,
    /// Paths given to the search since the last completed polish.
    paths_since_polish: usize,
    /// Paths at the last refresh (`Settings::refresh_every`).
    refreshed_at: usize,
    /// The map of the last refresh; the map is settled while it is still the maintained one.
    refreshed: Vec<[f64; 3]>,
    /// When that was.
    refreshed_when: Option<Instant>,
    /// The first path the settled map did not explain, until the next refit.
    doubtful: Option<usize>,
    /// When the first work on this map began.
    begun: Option<Instant>,
    /// Why the search has work left, if it has.
    limit: Option<SearchLimit>,
    pub settings: Settings,
    stats: Stats,
    /// Work and timing of the most recent update (a path's local refit and the slices since).
    last_report: Option<UpdateReport>,
    /// Window-build and contact-classification times of shots ingested since the last update.
    pending_timings: Vec<(Part, Duration)>,
    /// `rho0` of the latest path's noise.
    last_rho0: Option<f64>,
    /// Residual-correction magnitudes of the latest polished maps at the cap (`CountLimit`).
    cap_magnitudes: Vec<Option<f64>>,
    /// Paths when the count-limit rule first held in this epoch.
    count_limited_at: Option<usize>,
    /// The dynamic planet count (`Settings::learn_planets`), which sets `settings.planets`.
    learner: Option<count::Learner>,
    /// Ticks of the paths given to the search, for the fog of war (`fog.rs`).
    fog_coverage: count::Coverage,
    /// Work of the full-row refits of the map epoch.
    polish_work: PolishWork,
    /// Why the search slices and refits of the map epoch stopped.
    slice_stops: SliceStops,
    /// The latest full-row refit: cut ones continue, a finished one warm-starts the next.
    polish: Option<Polish>,
    /// Pending sparse-to-ordinary bridge checkpoint run.
    sparse_bridge_due: bool,
    /// Pending whole-map sparse proposal awaiting thinned-row polish and Laplace evidence test.
    sparse_proposal: Option<(Vec<[f64; 3]>, usize)>,
}

/// Cached admissible region for a `(mask.paths(), planets)` key.
struct AdmissibleCache {
    paths: usize,
    planets: Vec<[u64; 3]>,
    admissible: Arc<Admissible>,
}

/// What the rows and noise of a full-row refit depend on besides the model-error scalars (which
/// change only with the paths): the paths, the planet count of the noise
/// and the maintained map (which shapes the noise and is the refit's start).
#[derive(Clone, Debug, PartialEq)]
struct PolishKey {
    paths: usize,
    planets: Option<usize>,
    map: Vec<[f64; 3]>,
}

/// A full-row refit and the rows it was last advanced on.
struct Polish {
    refinement: fit::Refinement,
    key: PolishKey,
}

/// Work of the full-row refits (the polish) of one map epoch, for throughput measurements.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct PolishWork {
    /// Refits that completed and published.
    pub completed: u64,
    /// Residual and Jacobian evaluations of every refit attempt, the evidence's included.
    pub evaluations: u64,
    /// Evaluations of refit work that was dropped and is not continued by a later attempt.
    pub wasted_evaluations: u64,
    /// The most paths given to the search between two completed refits (or since the first
    /// path before the first one).
    pub longest_gap_paths: usize,
}

/// Why the search slices and full-row refits of one map epoch stopped, for scheduling
/// measurements (each slice or cut refit counts once).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct SliceStops {
    /// Paths recorded without adjusting a settled map (`Settings::settled_refit`).
    pub settled_paths: u64,
    /// Paths it did not explain, and how often a refit did not either.
    pub doubted_paths: u64,
    pub unsettled: u64,
    pub removal_checks: u64,
    pub early_checks: u64,
    pub removal_trials: u64,
    pub removal_cut: u64,
    pub removal_accepted: u64,
    /// Arrivals interrupting outstanding joint work and reopening settled siblings.
    pub arrivals_during_joint: u64,
    pub reopened_fits: u64,
    /// The search ran out of work for the latest path.
    pub finished: u64,
    /// The slice spent its evaluation budget.
    pub budget: u64,
    /// A new path pre-empted the slice before its budget was spent.
    pub preempted: u64,
    /// The slice ended early to publish an opening birth.
    pub yielded_birth: u64,
    /// The slice's wall-clock ceiling cut it (or a cancellation did).
    pub ceiling: u64,
    /// Full-row refits cut by a waiting path (they continue at the next refit).
    pub polish_preempted: u64,
    /// Full-row refits cut by the wall ceiling.
    pub polish_ceiling: u64,
    /// Full-row refits that spent their evaluation budget unfinished.
    pub polish_budget: u64,
}

/// What the estimator holds about its map epoch, for status output (cheap: no fit).
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct EstimatorSummary {
    /// Distinct paths ingested and paths given to the search.
    pub paths: usize,
    pub searched: usize,
    /// Planets of the maintained map.
    pub planets: usize,
    /// Whether `step` has work left (slices owed, a polish, an audit to adopt).
    pub search_pending: bool,
    pub search_limit: Option<SearchLimit>,
    /// Model-error scalars and the known total planet count (`None`: the prior).
    pub model: ResidualModel,
    /// Expected unseen planets `N_u` for the maintained map, and the expected total `K + N_u`
    /// (the known count when given; with the prior it is the prior's mean given `N >= K`, not a
    /// fitted count).
    pub unseen: f64,
    pub expected_total: f64,
    /// The most probable total count: the known one, else the prior's mode given `N >= K`
    /// (`max(K, 24)`). The data say no more about the count than that `K` were found.
    pub likely_total: usize,
    /// Near cutoff of the latest path's noise (`None` before the first path).
    pub rho0: Option<f64>,
    /// The count-limit warning as of the latest publication.
    pub count_limit: CountLimit,
    /// The dynamic planet count, when `Settings::learn_planets` is on.
    pub learned: Option<LearnedCount>,
}

impl Default for Estimator {
    fn default() -> Self {
        Self {
            players: BTreeMap::new(),
            spawns: Vec::new(),
            shots: Vec::new(),
            shots_by_hash: HashMap::new(),
            impact_contacts: Default::default(),
            mask: TickMask::new(WorldParameters::default()),
            ground: residual::NewGround::new(),
            admissible_cache: [None, None],
            series: Vec::new(),
            model: ModelError::PRIOR,
            search: Search::new(),
            searched: 0,
            audit: None,
            belief: None,
            slices_left: 0,
            recovery_used: 0,
            polish_due: false,
            paths_since_polish: 0,
            refreshed_at: 0,
            refreshed: Vec::new(),
            doubtful: None,
            begun: None,
            refreshed_when: None,
            limit: None,
            settings: Settings::default(),
            stats: Stats::default(),
            last_report: None,
            pending_timings: Vec::new(),
            last_rho0: None,
            cap_magnitudes: Vec::new(),
            count_limited_at: None,
            learner: None,
            fog_coverage: count::Coverage::new(WorldParameters::default()),
            polish_work: PolishWork::default(),
            slice_stops: SliceStops::default(),
            polish: None,
            sparse_bridge_due: false,
            sparse_proposal: None,
        }
    }
}

fn sparse_bridge_checkpoint(n: usize) -> bool {
    matches!(n, 12 | 24 | 48 | 96)
}

fn clamp_sparse_planets(
    planets: &[crate::protocol::Planet],
    cap: usize,
    world: WorldParameters,
) -> Vec<[f64; 3]> {
    let margin = 0.01;
    planets
        .iter()
        .take(cap)
        .filter(|p| p.x.is_finite() && p.y.is_finite() && p.radius.is_finite())
        .map(|p| {
            let r = p
                .radius
                .clamp(fit::RADIUS_RANGE.0 + margin, fit::RADIUS_RANGE.1 - margin);
            let x = p.x.clamp(r + margin, world.battlefield_width - r - margin);
            let y = p.y.clamp(r + margin, world.battlefield_height - r - margin);
            [x, y, r]
        })
        .collect()
}

fn matches_maintained(maintained: &[[f64; 3]], proposal: &[[f64; 3]]) -> bool {
    maintained.len() == proposal.len()
        && proposal.iter().all(|p| {
            maintained
                .iter()
                .any(|m| (m[0] - p[0]).hypot(m[1] - p[1]) <= 2.0 && (m[2] - p[2]).abs() <= 1.0)
        })
}

impl Estimator {
    /// Ingest an ordered group of events. When there are new trajectories, the planets near each
    /// get a local refit and the resulting map is published (returned). The rest of the search is
    /// `step`. `None` when nothing changed or the update was cancelled.
    pub fn observe_batch(
        &mut self,
        events: &[ServerEvent],
        cancelled: &AtomicBool,
    ) -> Option<MapBelief> {
        self.observe_batch_with_paths(events, cancelled, &mut Vec::new())
    }

    pub(crate) fn observe_batch_with_paths(
        &mut self,
        events: &[ServerEvent],
        cancelled: &AtomicBool,
        accepted_paths: &mut Vec<usize>,
    ) -> Option<MapBelief> {
        let world = WorldParameters::default();
        for (event_index, event) in events.iter().enumerate() {
            if cancelled.load(Ordering::SeqCst) {
                return None;
            }
            match event {
                ServerEvent::Planets { .. } => {
                    self.reset();
                    accepted_paths.clear();
                }
                ServerEvent::PlayerPosition { player_id, x, y } => {
                    self.players.insert(*player_id, Point { x: *x, y: *y });
                }
                ServerEvent::PlayerLeave { player_id } => {
                    self.players.remove(player_id);
                }
                ServerEvent::ShotFin { .. } => {
                    let Ok(obs) = ShotObservation::try_from(event) else {
                        continue;
                    };
                    // Non-finite values would make every residual (and the evidence) NaN.
                    if !obs.angle_degrees.is_finite()
                        || !obs.velocity.is_finite()
                        || !obs
                            .points
                            .iter()
                            .all(|point| point.x.is_finite() && point.y.is_finite())
                    {
                        continue;
                    }
                    let hash = observation_hash(&obs);
                    let indices = self.shots_by_hash.entry(hash).or_default();
                    if indices.iter().any(|&index| self.shots[index].obs == obs) {
                        continue;
                    }
                    indices.push(self.shots.len());
                    let players = self.players.values().cloned().collect::<Vec<_>>();
                    let started = Instant::now();
                    // New positions can precede the next map disclosure. Only
                    // confirm the roster when a distinct path finishes in this epoch.
                    for p in &players {
                        let q = [p.x, p.y];
                        if p.x.is_finite() && p.y.is_finite() && !self.spawns.contains(&q) {
                            self.spawns.push(q);
                        }
                    }
                    let contact = contacts::classify(&obs.points, &players, world);
                    self.pending_timings
                        .push((Part::Contacts, started.elapsed()));
                    let started = Instant::now();
                    self.shots.push(Shot::new(obs, contact, world));
                    accepted_paths.push(event_index);
                    self.pending_timings
                        .push((Part::WindowBuild, started.elapsed()));
                }
                _ => {}
            }
        }
        if self.searched == self.shots.len() {
            return None;
        }
        let before = self.searched;
        let mut settled = self.settings.settling().is_some();
        self.stats = Stats::default();
        for (part, elapsed) in self.pending_timings.drain(..) {
            self.stats.add(part, elapsed);
        }
        while self.searched < self.shots.len() {
            // The new path's prequential residuals against the maintained map before its local
            // refit. The background scalars come from the earlier paths' residuals only, so a path
            // is fitted (its local refit and the slices after it) under a background that has not
            // seen it; its residuals join the window for the next path.
            let started = Instant::now();
            let maintained = self.maintained_planets();
            self.mask.cover(&self.shots[..=self.searched]);
            let mut noise = self.noise_for(&maintained);
            let current = self.shots[self.searched]
                .path
                .as_ref()
                .map(|path| noise::Series::new(path, &maintained, &noise));
            self.model = noise::estimate_as(
                &self.series,
                current.as_ref(),
                self.settings.correlated_errors,
            );
            noise.model = self.model;
            self.last_rho0 = Some(noise.rho0);
            if let Some(series) = current {
                self.series.push(series);
                if self.series.len() > noise::WINDOW {
                    self.series.remove(0);
                }
            }
            self.stats.add(Part::Noise, started.elapsed());
            // The path's own local refit is not pre-empted (nothing new can be waiting for it).
            let never = AtomicBool::new(false);
            let slice = self
                .settings
                .slice(cancelled, &never, &self.stats, &noise, &self.spawns);
            let kept = settled
                && self.search.idle()
                && !self.refreshed.is_empty()
                && self.search.theta == self.refreshed;
            settled = kept;
            if kept
                && self.doubtful.is_none()
                && !self.search.explains(&self.shots[self.searched], &noise)
            {
                self.doubtful = Some(self.searched);
                self.slice_stops.doubted_paths += 1;
            }
            if let Some(done) = self.search.pending_joint() {
                self.slice_stops.arrivals_during_joint += 1;
                self.slice_stops.reopened_fits += done as u64;
            }
            if settled {
                self.search.record_path(&self.shots[self.searched]);
                self.slice_stops.settled_paths += 1;
            } else {
                self.search.add_path(&self.shots[self.searched], &slice);
            }
            if let Some(contact) = &self.shots[self.searched].contact {
                std::sync::Arc::make_mut(&mut self.impact_contacts).insert(contact.point.clone());
            }
            self.searched += 1;
            self.paths_since_polish += 1;
            if cancelled.load(Ordering::SeqCst) {
                return None;
            }
        }
        if !settled {
            self.slices_left = self.settings.slices_per_path;
            self.recovery_used = 0;
        }
        self.polish_due |= !settled
            || self.doubtful.is_some()
            || (self.refreshed_when.zip(self.settings.settling()))
                .is_some_and(|(at, after)| at.elapsed() >= after);
        self.limit = (!self.search.idle()).then_some(SearchLimit::WorkBudget);
        if self.settings.search.sparse_bridge
            && self.search.theta.len() < self.settings.cap()
            && (before + 1..=self.searched).any(sparse_bridge_checkpoint)
        {
            self.sparse_bridge_due = true;
        }
        if self.audit.is_none()
            && self.settings.audit_enabled
            && (before + 1..=self.searched).any(audit::due)
        {
            self.audit = Some(Audit::rebuild(
                self.shots.clone(),
                self.noise(),
                self.settings.cap(),
                self.audit_threads(),
            ));
        }
        let theta = self.search.theta.clone();
        Some(self.publish(&theta, None, false))
    }

    /// Sequential replay: one event.
    pub fn observe(&mut self, event: &ServerEvent, cancelled: &AtomicBool) -> Option<MapBelief> {
        self.observe_batch(std::slice::from_ref(event), cancelled)
    }

    /// The most recently published belief.
    pub fn belief(&self) -> Option<&MapBelief> {
        self.belief.as_ref()
    }

    /// An estimator with `settings`.
    pub fn new(settings: Settings) -> Self {
        let mut estimator = Self {
            settings,
            ..Self::default()
        };
        estimator.start_learning();
        estimator
    }

    /// The state of the map epoch (`EstimatorSummary`).
    pub fn summary(&self) -> EstimatorSummary {
        let planets = self.search.theta.len();
        let unseen = noise::unseen(planets, self.settings.planets);
        EstimatorSummary {
            paths: self.shots.len(),
            searched: self.searched,
            planets,
            search_pending: self.search_pending() || self.searched < self.shots.len(),
            search_limit: self.belief.as_ref().and_then(|b| b.search_limit),
            model: ResidualModel::new(self.model, self.settings.planets),
            unseen,
            expected_total: planets as f64 + unseen,
            likely_total: noise::likely_total(planets, self.settings.planets),
            rho0: self.last_rho0,
            count_limit: self.count_limit(planets),
            learned: self.learner.as_ref().map(|l| l.learned.clone()),
        }
    }

    /// The completed paths of the map epoch.
    pub fn observations(&self) -> Vec<ShotObservation> {
        self.shots.iter().map(|shot| shot.obs.clone()).collect()
    }

    /// Work counts and per-part timings of the most recent update.
    pub fn last_report(&self) -> Option<&UpdateReport> {
        self.last_report.as_ref()
    }

    /// Includes background work since the last publication. Sample before the next batch.
    pub fn current_update_report(&self) -> UpdateReport {
        self.stats.report(&self.settings.ceilings)
    }

    /// Work of the full-row refits of the map epoch so far.
    pub fn polish_work(&self) -> PolishWork {
        self.polish_work
    }

    /// Frozen alternatives from deterministic replay with trace_birth_labels enabled.
    pub fn birth_menus(&self) -> &[BirthMenu] {
        &self.search.birth_menus
    }

    /// Post-opening first-candidate trials and backup use.
    pub fn breadth_work(&self) -> BreadthWork {
        self.search.breadth
    }

    /// Counts shortlist placements, including reused candidates and untried backups.
    /// Accepted births can later be removed or move under joint refits.
    pub fn ray_work(&self) -> RayWork {
        self.search.ray_work
    }

    /// Why the search slices and refits of the map epoch so far stopped.
    pub fn slice_stops(&self) -> SliceStops {
        self.slice_stops
    }

    /// Whether an audit is running, so that `step` will have a map to adopt at some point.
    pub fn audit_running(&self) -> bool {
        self.audit.is_some()
    }

    /// Whether `step` has work: a finished audit to adopt, search slices owed, or a map to polish.
    pub fn search_pending(&self) -> bool {
        self.audit.as_ref().is_some_and(Audit::finished)
            || self.sparse_bridge_due
            || self.sparse_proposal.is_some()
            || (!self.search.idle() && self.slices_left > 0)
            || self.polish_due
    }

    fn removal_due(&self) -> bool {
        self.settings.targeted_removal
            && self.settings.slice_evaluations >= 2 * search::REMOVAL_EVALUATIONS
            && self.recovery_used == 0
            && self.search.theta.len() > 1
            && self.search.theta.iter().any(|p| p[2] <= SUSPECT_RADIUS)
    }

    /// Optional work after ordinary settlement. Only the live worker and
    /// paced replay request it, one slice at a time between arrivals.
    pub fn recovery_pending(&self) -> bool {
        self.searched == self.shots.len()
            && self.recovery_used < self.settings.recovery_slices
            && !self.search_pending()
            && (self.removal_due()
                || (!self.search.idle()
                    && self.search.theta.len() < self.settings.cap()
                    && self
                        .belief
                        .as_ref()
                        .is_some_and(|b| b.unmatched_contacts > 0)))
    }

    /// Surviving samples deep inside a minimum-radius disk contradict it.
    /// A chord can cut a corner and the last sample may be a collision.
    fn contradicted_planet(&self, theta: &[[f64; 3]]) -> Option<usize> {
        theta
            .iter()
            .position(|p| {
                p[2] <= SUSPECT_RADIUS
                    && self
                        .shots
                        .iter()
                        .rev()
                        .any(|shot| shot.survives_inside([p[0], p[1], 10.]))
            })
            .or_else(|| self.spawn_suspect(theta))
    }

    // All accepted spawns share a potential interval of width 40. Missing mass
    // can also break this bound, so only nominate a suspect for the same
    // trajectory refit as a crossing. Never delete on potential alone.
    fn spawn_suspect(&self, theta: &[[f64; 3]]) -> Option<usize> {
        if self.settings.spawn_removal == SpawnRemoval::Off || self.spawns.is_empty() {
            return None;
        }
        let distance =
            |p: &[f64; 3], q: &[f32; 2]| (p[0] - f64::from(q[0])).hypot(p[1] - f64::from(q[1]));
        let suspects = theta
            .iter()
            .enumerate()
            .filter(|(_, p)| p[2] <= SUSPECT_RADIUS);
        for (i, p) in suspects.clone() {
            if self
                .spawns
                .iter()
                .any(|q| distance(p, q) < p[2] + SPAWN_CLEARANCE)
            {
                return Some(i);
            }
        }
        if self.settings.spawn_removal != SpawnRemoval::ClearanceAndPotential {
            return None;
        }
        let contribution =
            |p: &[f64; 3], q: &[f32; 2]| fit::planet_at(*p).mass / distance(p, q).max(1e-6);
        let potentials: Vec<f64> = self
            .spawns
            .iter()
            .map(|q| theta.iter().map(|p| contribution(p, q)).sum())
            .collect();
        let fits = |omit: Option<&[f64; 3]>| {
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for (q, u) in self.spawns.iter().zip(&potentials) {
                let v = u - omit.map_or(0., |p| contribution(p, q));
                lo = lo.min(v);
                hi = hi.max(v);
            }
            hi - lo <= 40.001
        };
        if fits(None) {
            return None;
        }
        let mut restoring = suspects.filter(|(_, p)| fits(Some(p)));
        let (i, _) = restoring.next()?;
        restoring.next().is_none().then_some(i)
    }

    /// One unit of background work: adopt a finished audit, else one search slice, else the exact
    /// refit of the published map. Returns the belief when the published map changed.
    pub fn step(&mut self, cancelled: &AtomicBool) -> Option<MapBelief> {
        self.step_until(cancelled, &AtomicBool::new(false))
    }

    /// `step` that stops early once `preempt` is set (new work is waiting, for the live map):
    /// a cut slice keeps its pending state for the next one, and a cut full-row refit keeps its
    /// solver state and continues at the next refit (on the rows known then). Neither publishes:
    /// the waiting path's update publishes the maintained map; an evidence step already started
    /// finishes and publishes. Only a wall clock sets `preempt`, so replays without it stay
    /// deterministic.
    pub fn step_until(
        &mut self,
        cancelled: &AtomicBool,
        preempt: &AtomicBool,
    ) -> Option<MapBelief> {
        self.step_with_pressure(cancelled, preempt, false)
    }

    pub(crate) fn step_with_pressure(
        &mut self,
        cancelled: &AtomicBool,
        preempt: &AtomicBool,
        aim_pressure: bool,
    ) -> Option<MapBelief> {
        if cancelled.load(Ordering::Relaxed) || preempt.load(Ordering::Relaxed) {
            return None;
        }
        if self.audit.as_ref().is_some_and(Audit::finished) {
            if let Some(belief) = self.collect_audit() {
                return Some(belief);
            }
        }
        if self.sparse_bridge_due && !aim_pressure {
            self.sparse_bridge_due = false;
            if self.settings.search.sparse_bridge && self.search.theta.len() < self.settings.cap() {
                let obs: Vec<ShotObservation> = self.shots.iter().map(|s| s.obs.clone()).collect();
                let planets = self
                    .stats
                    .time(Part::Seeding, || sparse::fit(&obs, sparse::Mode::Full));
                let theta =
                    clamp_sparse_planets(&planets, self.settings.cap(), WorldParameters::default());
                if !theta.is_empty() && !matches_maintained(&self.search.theta, &theta) {
                    self.sparse_proposal = Some((theta, 2));
                }
            }
            return None;
        }
        if !aim_pressure && let Some((proposal, rounds_left)) = self.sparse_proposal.take() {
            let noise = self.noise();
            let slice = self
                .settings
                .slice(cancelled, preempt, &self.stats, &noise, &self.spawns);
            match self.search.try_adopt_proposal(&proposal, &slice) {
                ProposalOutcome::Adopted(adopted) => {
                    self.search.adopt_with_deaths(adopted.clone());
                    self.polish = None;
                    self.polish_due = true;
                    self.slices_left = self.settings.slices_per_path;
                    self.limit = Some(SearchLimit::WorkBudget);
                    return Some(self.publish(&adopted, None, false));
                }
                ProposalOutcome::Preempted(partial) => {
                    if rounds_left > 1 {
                        self.sparse_proposal = Some((partial, rounds_left - 1));
                    }
                    return None;
                }
                ProposalOutcome::Rejected => return None,
            }
        }
        let polish_ready = self.polish_due;
        // Under pressure give discovery more chances before forcing a full refit.
        // An idle search still polishes immediately.
        let force_after = if aim_pressure {
            PRESSURED_POLISH_STARVED_PATHS
        } else {
            POLISH_STARVED_PATHS
        };
        let begun = *self.begun.get_or_insert_with(Instant::now);
        let uncut = polish_ready
            && (self.doubtful.is_some()
                || self.settings.settling().is_some_and(|after| {
                    begun.elapsed() >= UNCUT_REFITS_FROM
                        && self.refreshed_when.is_none_or(|at| at.elapsed() >= after)
                }));
        let starved = uncut || polish_ready && self.paths_since_polish >= force_after;
        let recovering = !aim_pressure && self.recovery_pending();
        if recovering || (!starved && !self.search.idle() && self.slices_left > 0) {
            // Never delay an arrival, an aim, or a starved polish. Borrow
            // the quiet check only when ordinary work would otherwise run.
            let early = !recovering
                && !aim_pressure
                && self.settings.removal_after_slices.is_some_and(|k| {
                    self.settings
                        .slices_per_path
                        .saturating_sub(self.slices_left)
                        >= k
                })
                && self.settings.recovery_slices > 0
                && self.removal_due();
            let check_removal = early || (recovering && self.removal_due());
            if recovering || early {
                self.recovery_used += 1;
            } else {
                self.slices_left -= 1;
            }
            let noise = self.noise();
            let slice = self
                .settings
                .slice(cancelled, preempt, &self.stats, &noise, &self.spawns);
            // Check the maintained map once per batch. A polish may have
            // moved the suspect without fixing the map used by the next search.
            if check_removal {
                self.slice_stops.removal_checks += 1;
                self.slice_stops.early_checks += u64::from(early);
                let index = self.contradicted_planet(&self.search.theta)?;
                self.slice_stops.removal_trials += 1;
                let result = self
                    .stats
                    .time(Part::Deaths, || self.search.try_removal(index, &slice));
                if result.is_none()
                    && (preempt.load(Ordering::Relaxed) || Instant::now() >= slice.deadline)
                {
                    self.slice_stops.removal_cut += 1;
                }
                let theta = result?;
                self.slice_stops.removal_accepted += 1;
                if !early {
                    self.slices_left = 0;
                }
                self.search.adopt(theta.clone());
                self.polish = None;
                self.polish_due = true;
                self.limit = Some(SearchLimit::WorkBudget);
                return Some(self.publish(&theta, None, false));
            }
            let before = self.stats.evaluations();
            let result = self.search.step(&slice);
            let changed = result != SearchStep::Unchanged;
            let spent = self.stats.evaluations() - before;
            let preempted = preempt.load(Ordering::Relaxed);
            self.limit = if self.search.idle() {
                None
            } else if spent >= self.settings.slice_evaluations
                || preempted
                || result == SearchStep::YieldedBirth
            {
                Some(SearchLimit::WorkBudget)
            } else {
                Some(SearchLimit::TimeBudget)
            };
            self.polish_due |= changed;
            let stops = &mut self.slice_stops;
            *if self.search.idle() {
                &mut stops.finished
            } else if preempted && spent < self.settings.slice_evaluations {
                &mut stops.preempted
            } else if result == SearchStep::YieldedBirth {
                &mut stops.yielded_birth
            } else if spent >= self.settings.slice_evaluations {
                &mut stops.budget
            } else {
                &mut stops.ceiling
            } += 1;
            if preempted {
                // Refund cut ordinary work. Optional attempts stay bounded.
                if !recovering && spent < self.settings.slice_evaluations {
                    self.slices_left += 1;
                }
                return None;
            }
            if changed {
                let theta = self.search.theta.clone();
                return Some(self.publish(&theta, None, false));
            }
            return None;
        }
        if polish_ready {
            let started = Instant::now();
            let first = self.stats.evaluations();
            // In place: every other user of `self.shots` sets its own noise.
            let noise = self.noise();
            noise::apply(&mut self.shots, &noise);
            // A starved refit is not pre-empted by paths, but every refit keeps the wall ceiling.
            let deadline = (self.settings.slice_ceiling)
                .filter(|_| !uncut)
                .map(|ceiling| started + ceiling);
            let never = AtomicBool::new(false);
            let preempt = if starved { &never } else { preempt };
            let full = Fit::new(
                &self.shots,
                WorldParameters::default(),
                cancelled,
                true,
                vec![],
            )
            .with_cut(
                deadline.unwrap_or(started + Duration::from_secs(24 * 3600)),
                preempt,
            )
            .with_progress()
            .with_stats(&self.stats);
            let map = self.search.theta.clone();
            let key = PolishKey {
                paths: self.shots.len(),
                planets: self.settings.planets,
                map: map.clone(),
            };
            let (theta, evidence) = if map.is_empty() {
                if let Some(polish) = self.polish.take().filter(|p| !p.refinement.finished()) {
                    self.polish_work.wasted_evaluations += polish.refinement.used;
                }
                (map, None)
            } else {
                let mut refinement = resume_polish(
                    self.polish.take(),
                    &full,
                    &key,
                    self.settings.threads,
                    &mut self.polish_work.wasted_evaluations,
                );
                let budget = fit::Budget {
                    evaluations: POLISH_EVALUATIONS,
                    deadline,
                    threads: self.settings.threads,
                };
                full.advance(&mut refinement, &budget);
                if !refinement.finished() || full.preempted() {
                    let stops = &mut self.slice_stops;
                    *if full.preempted() {
                        &mut stops.polish_preempted
                    } else if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                        &mut stops.polish_ceiling
                    } else {
                        &mut stops.polish_budget
                    } += 1;
                    // Cut by a waiting path or by the wall ceiling: nothing is published, the
                    // refinement is kept and continues at the next refit, on the rows known
                    // then (the starvation count keeps running). Every refit makes at least
                    // one evaluation (`with_progress`) or reaches its evidence, so `settle`
                    // cannot spin. The ceiling cuts only the solver: deferring a finished
                    // refit's evidence past the ceiling starved it under load (each new path
                    // reopened the refit, which then ran past the ceiling again).
                    self.polish = Some(Polish { refinement, key });
                    self.stats.add(Part::Polish, started.elapsed());
                    self.polish_work.evaluations += self.stats.evaluations() - first;
                    return None;
                }
                let theta = refinement.theta(&full, &map);
                // Not pre-empted once started: a finished evidence is published, never dropped.
                let evidence = full.evidence_after(&theta, &refinement, self.settings.threads);
                // The next refit starts from this one (`resume_polish`).
                self.polish = Some(Polish { refinement, key });
                (theta, evidence)
            };
            self.polish_due = false;
            self.stats.add(Part::Polish, started.elapsed());
            self.polish_work.evaluations += self.stats.evaluations() - first;
            self.polish_work.completed += 1;
            self.polish_work.longest_gap_paths = self
                .polish_work
                .longest_gap_paths
                .max(self.paths_since_polish);
            self.paths_since_polish = 0;
            let belief = self.publish(&theta, evidence, true);
            if (self.doubtful.is_some()
                || self
                    .settings
                    .refresh_every
                    .is_some_and(|every| self.shots.len() >= self.refreshed_at + every))
                && (self.search.idle() || uncut)
                && !theta.is_empty()
            {
                self.refresh(theta);
            }
            return Some(belief);
        }
        None
    }

    /// Make the full-row refit `theta` the maintained map and measure the noise against it. Without
    /// this the noise window holds residuals of older, less accurate maps, so the model error stays
    /// too large and later refits trust the paths too little.
    fn refresh(&mut self, theta: Vec<[f64; 3]>) {
        self.refreshed_at = self.shots.len();
        self.refreshed_when = Some(Instant::now());
        let searching = !self.search.idle();
        let refreshed = theta.clone();
        self.search.replace(theta);
        // Its key is the map just replaced.
        self.polish = None;
        let planets = self.maintained_planets();
        let noise = self.noise_for(&planets);
        self.series = (self.shots.iter().rev())
            .filter_map(|shot| shot.path.as_ref())
            .take(noise::WINDOW)
            .map(|path| noise::Series::new(path, &planets, &noise))
            .collect();
        // Oldest first: the next path replaces the oldest.
        self.series.reverse();
        self.model = noise::estimate_as(&self.series, None, self.settings.correlated_errors);
        if self.settings.settling().is_none() {
            return;
        }
        let noise = self.noise_for(&planets);
        let doubtful = self.doubtful.take();
        let explained = doubtful.is_none_or(|k| self.search.explains(&self.shots[k], &noise));
        if explained && residual::peak_sd(&noise) < residual::GATE_ACCELERATION {
            self.refreshed = refreshed;
        } else {
            self.slice_stops.unsettled += u64::from(!self.refreshed.is_empty());
            self.refreshed.clear();
            if searching || !explained {
                self.search.resume();
                self.slices_left = self.settings.slices_per_path;
            }
        }
    }

    /// Run `step` until nothing is pending; the latest published belief if any was.
    pub fn settle(&mut self, cancelled: &AtomicBool) -> Option<MapBelief> {
        let mut latest = None;
        while self.search_pending() && !cancelled.load(Ordering::SeqCst) {
            latest = self.step(cancelled).or(latest);
        }
        latest
    }

    /// Wait for the running audit to end and adopt its map if it is better. Returns the belief
    /// when it was adopted. For replays, where time does not pass between paths.
    pub fn finish_audit(&mut self) -> Option<MapBelief> {
        while self.audit.is_some() {
            if let Some(belief) = self.collect_audit() {
                return Some(belief);
            }
        }
        None
    }

    fn audit_threads(&self) -> usize {
        (self.settings.threads / 2).max(1)
    }

    /// Take the result of the audit thread (waiting if it still runs). A rebuilt map goes on to
    /// its comparison on the paths known now; a map that won the comparison replaces the
    /// maintained one (it was refit on the paths known when the comparison started).
    fn collect_audit(&mut self) -> Option<MapBelief> {
        let audit = self.audit.take()?;
        let stage = audit.stage;
        let found = audit.join()?;
        if stage == Stage::Rebuild {
            self.audit = Some(Audit::compare(
                self.shots.clone(),
                self.noise(),
                self.search.theta.clone(),
                found,
                self.audit_threads(),
            ));
            return None;
        }
        self.search.adopt(found);
        self.slices_left = self.settings.slices_per_path;
        self.polish_due = true;
        self.limit = Some(SearchLimit::WorkBudget);
        let theta = self.search.theta.clone();
        Some(self.publish(&theta, None, false))
    }

    /// Planets of the maintained map (the search's, not the polished published one, so that a
    /// polish cut by its wall ceiling cannot change any later noise or search).
    fn maintained_planets(&self) -> Vec<crate::protocol::Planet> {
        self.search.theta.iter().map(|t| planet_at(*t)).collect()
    }

    /// Cached admissible region for `planets` under the current `self.mask`.
    fn admissible(&mut self, planets: &[crate::protocol::Planet]) -> Arc<Admissible> {
        let paths = self.mask.paths();
        let matches = |entry: &AdmissibleCache| {
            entry.paths == paths
                && entry.planets.len() == planets.len()
                && entry.planets.iter().zip(planets).all(|(a, p)| {
                    a[0] == p.x.to_bits() && a[1] == p.y.to_bits() && a[2] == p.radius.to_bits()
                })
        };
        if let Some(entry) = &self.admissible_cache[0]
            && matches(entry)
        {
            return Arc::clone(&entry.admissible);
        }
        if let Some(entry) = &self.admissible_cache[1]
            && matches(entry)
        {
            let hit = Arc::clone(&entry.admissible);
            self.admissible_cache.swap(0, 1);
            return hit;
        }
        let admissible = Arc::new(Admissible::new(planets, &self.mask));
        let key = planets
            .iter()
            .map(|p| [p.x.to_bits(), p.y.to_bits(), p.radius.to_bits()])
            .collect();
        self.admissible_cache[1] = self.admissible_cache[0].take();
        self.admissible_cache[0] = Some(AdmissibleCache {
            paths,
            planets: key,
            admissible: Arc::clone(&admissible),
        });
        admissible
    }

    /// Noise for `planets` under the current `self.mask`, reusing cached `Admissible` when valid.
    fn noise_for(&mut self, planets: &[crate::protocol::Planet]) -> Noise {
        let admissible = self.admissible(planets);
        Noise::with_admissible(self.model, admissible, planets.len(), self.settings.planets)
    }

    /// The noise of an operation starting now: the current model-error estimate, shaped by the
    /// maintained map and every path.
    fn noise(&mut self) -> Noise {
        self.mask.cover(&self.shots);
        let maintained = self.maintained_planets();
        self.noise_for(&maintained)
    }

    /// Forget the map epoch's evidence. Player positions survive: the server announces a
    /// player's new position just before that player's `Planets` event.
    pub fn reset(&mut self) {
        *self = Self {
            players: std::mem::take(&mut self.players),
            settings: self.settings.clone(),
            learner: self.learner.as_ref().map(count::Learner::next_map),
            ..Self::default()
        };
        if let Some(learner) = &self.learner {
            self.settings.planets = Some(learner.learned.planets);
        }
    }

    /// The count-limit state for a map of `planets` planets.
    fn count_limit(&self, planets: usize) -> CountLimit {
        CountLimit {
            cap: self.settings.cap(),
            at_cap: planets >= self.settings.cap(),
            detected_at_path: self.count_limited_at,
            recent_magnitudes: self.cap_magnitudes.clone(),
        }
    }

    /// The belief of the map `theta`; `evidence` is its exact evidence when that was computed.
    /// A `polished` map at the cap adds its residual-correction magnitude to the count-limit
    /// window (one sample per polish, so at most one per path between audit adoptions).
    fn publish(
        &mut self,
        theta: &[[f64; 3]],
        evidence: Option<Evidence>,
        polished: bool,
    ) -> MapBelief {
        let started = Instant::now();
        let planets: Vec<_> = theta.iter().map(|th| planet_at(*th)).collect();
        let mut belief = MapBelief::new(PlanetMap { planets }, None);
        belief.covariance_unavailable_reason = match (theta.is_empty(), evidence) {
            (true, _) => Some(CovarianceUnavailableReason::NoPlanets),
            (
                false,
                Some(Evidence {
                    covariance: Some(covariance),
                    identifiability,
                    ..
                }),
            ) => {
                belief.parameter_covariance =
                    Some(fit::covariance_xym(&covariance, &belief.map.planets));
                belief.planet_identifiability = identifiability;
                None
            }
            (false, _) if polished => Some(CovarianceUnavailableReason::FactorizationFailed),
            (false, _) => Some(CovarianceUnavailableReason::NotComputed),
        };
        belief.search_limit = if theta.len() >= self.settings.cap() {
            Some(SearchLimit::PlanetCap)
        } else {
            self.limit
        };
        belief.contacts = self.impact_contacts.clone();
        // Contacts farther than `CONTACT_MATCH` from every planet surface: no found planet near
        // them (a planet not found yet, or a model mismatch).
        belief.unmatched_contacts = belief
            .contact_points()
            .iter()
            .filter(|point| {
                !belief.map.planets.iter().any(|planet| {
                    ((f64::from(point.x) - planet.x).hypot(f64::from(point.y) - planet.y)
                        - planet.radius)
                        .abs()
                        <= CONTACT_MATCH
                })
            })
            .count();
        self.stats.add(Part::Diagnostics, started.elapsed());
        // The correction must match the published map (a birth explains part of the residual).
        let started = Instant::now();
        self.mask.cover(&self.shots);
        self.ground.cover(&self.shots);
        let noise = self.noise_for(&belief.map.planets);
        belief.residual_model = Some(ResidualModel::new(self.model, self.settings.planets));
        match residual::build(
            &belief.map.planets,
            &self.shots,
            &self.ground.sections,
            &noise,
            self.settings.threads,
        ) {
            Ok(correction) => {
                belief.residual_correction = Some(correction);
                belief.residual_correction_unavailable_reason = None;
            }
            Err(gate) => belief.residual_correction_unavailable_reason = Some(gate),
        }
        self.stats.add(Part::ResidualCorrection, started.elapsed());
        if polished && theta.len() >= self.settings.cap() {
            self.cap_magnitudes
                .push(belief.residual_correction.as_ref().map(|c| c.max_magnitude));
            if self.cap_magnitudes.len() > COUNT_LIMIT_WINDOW {
                self.cap_magnitudes.remove(0);
            }
            if self.count_limited_at.is_none() && count_limited(&self.cap_magnitudes) {
                self.count_limited_at = Some(self.searched);
            }
        }
        belief.count_limit = Some(self.count_limit(theta.len()));
        if polished {
            let magnitude = belief.residual_correction.as_ref().map(|c| c.max_magnitude);
            self.learn(&belief.map.planets, magnitude);
        }
        let started = Instant::now();
        let fog = self.fog(&belief.map.planets);
        belief.set_fog(fog, self.searched);
        self.stats.add(Part::Diagnostics, started.elapsed());
        self.last_report = Some(self.stats.report(&self.settings.ceilings));
        self.belief = Some(belief.clone());
        belief
    }
}

/// The refinement the full-row refit of the maintained map `key.map` continues. On the rows
/// it was last advanced on, the kept one as it is. Otherwise (new paths, a changed map or
/// count) it is warm-started: each maintained planet that descends from a planet of the kept
/// refinement's map (the same planet, `search::same_planet`) takes that planet's refined value
/// moved as the search moved it since (a new path's local refit), the others their maintained
/// value. A refinement that has not finished keeps its solver state and evaluation count when
/// every planet is matched; a finished one starts a new refinement from the warm point. The
/// warm point is used only if it is feasible and fits all rows at least as well as the
/// maintained map; else the refit starts afresh from the map, and an unfinished refinement's
/// evaluations are counted as wasted.
fn resume_polish(
    polish: Option<Polish>,
    full: &Fit,
    key: &PolishKey,
    threads: usize,
    wasted: &mut u64,
) -> fit::Refinement {
    let fresh = || fit::Refinement::new(full, &key.map);
    let Some(Polish {
        mut refinement,
        key: kept_key,
    }) = polish
    else {
        return fresh();
    };
    if kept_key == *key {
        return refinement;
    }
    // Planet `i` of the refinement is the refined planet `i` of its key's map.
    let (kept, old) = (refinement.theta(full, &kept_key.map), &kept_key.map);
    let mut taken = vec![false; old.len()];
    let order: Vec<Option<usize>> = key
        .map
        .iter()
        .map(|t| {
            let nearest = (0..old.len())
                .filter(|&i| !taken[i] && search::same_planet(&planet_at(*t), &planet_at(old[i])))
                .min_by(|&a, &b| {
                    search::distance(t, &old[a]).total_cmp(&search::distance(t, &old[b]))
                });
            if let Some(i) = nearest {
                taken[i] = true;
            }
            nearest
        })
        .collect();
    let warm: Vec<[f64; 3]> = key
        .map
        .iter()
        .zip(&order)
        .map(|(t, i)| {
            i.map_or(*t, |i| {
                std::array::from_fn(|p| kept[i][p] + t[p] - old[i][p])
            })
        })
        .collect();
    let unfinished = !refinement.finished();
    let chi2 = |theta: &[[f64; 3]]| full.residual_norm_squared(theta, threads);
    let better = order.iter().any(Option::is_some)
        && full.feasible(&warm)
        && (warm == key.map
            || match (chi2(&warm), chi2(&key.map)) {
                (Some(warm), Some(map)) => warm <= map,
                (Some(_), None) => true,
                _ => false,
            });
    if !better {
        if unfinished {
            *wasted += refinement.used;
        }
        return fresh();
    }
    if unfinished && kept.len() == key.map.len() && order.iter().all(Option::is_some) {
        let order: Vec<usize> = order.into_iter().flatten().collect();
        refinement.rows_changed(full, &warm, &order);
        return refinement;
    }
    let mut warm_started = fit::Refinement::new(full, &warm);
    if unfinished {
        warm_started.used = refinement.used;
    }
    warm_started
}

/// The residual correction (`residual.rs`) of `map` from the paths `observations` of its epoch,
/// for replays and recorded decisions. `model` is the recorded model-error scalars (with the
/// planet count they were used with); without one they are estimated from the last
/// `noise::WINDOW` paths' residuals against `map` (not prequential like the live estimator's, so
/// the scale can come out lower), with the count unknown.
pub fn residual_correction(
    map: &PlanetMap,
    observations: &[ShotObservation],
    model: Option<ResidualModel>,
) -> (ResidualModel, Result<ResidualCorrection, ResidualGate>) {
    let world = WorldParameters::default();
    let shots: Vec<Shot> = observations
        .iter()
        .map(|obs| Shot::new(obs.clone(), None, world))
        .collect();
    let model = model.unwrap_or_else(|| {
        let noise = Noise::new(ModelError::PRIOR, &map.planets, &shots, None);
        let series: Vec<noise::Series> = shots
            .iter()
            .rev()
            .filter_map(|shot| shot.path.as_ref())
            .take(noise::WINDOW)
            .map(|path| noise::Series::new(path, &map.planets, &noise))
            .collect();
        ResidualModel::new(noise::estimate(&series, None), None)
    });
    let noise = Noise::new(model.into(), &map.planets, &shots, model.total_planets);
    (
        model,
        residual::build(
            &map.planets,
            &shots,
            &residual::NewGround::of(&shots).sections,
            &noise,
            cores(),
        ),
    )
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod measurements;

#[cfg(test)]
mod diagnose;
