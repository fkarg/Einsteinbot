pub(crate) mod contact_grid;
mod fractional;
pub mod hit_model;
mod near_miss;
mod screen;
use contact_grid::ContactGrid;

use crate::coverage::path_cells;
use crate::estimator::{ResidualCorrection, ResidualGate, ResidualModel};
use crate::flex::{self, FlexRules};
use crate::in_flight::{
    DEFAULT_STEP_RATE, FIRE_LATENCY_MS, FlightPaths, InFlightShot, PredictedKill, SHOT_SLOTS,
    doom_probability, predict_kills, predict_kills_cached,
};
use crate::map::{PlanetMap, Vec2};
use crate::players::{PlayerLedger, SPAWN_ENERGY};
use crate::protocol::{ClientCommand, Point, ServerEvent};
use crate::rate_limit::{CommandPlanner, HIT_RESERVE};
use crate::round_clock::RoundClock;
use crate::simulation::{
    ShotObservation, Termination, WorldParameters, simulate_corrected_targeting_shot,
};
use nalgebra::DMatrix;
use rayon::prelude::*;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

/// One retained alternative map with its approximate-evidence weight.
#[derive(Clone, Debug)]
pub struct WeightedMap {
    pub map: PlanetMap,
    /// Normalized approximate-evidence weight among the retained modes. This is a heuristic
    /// ranking, not a calibrated probability.
    pub weight: f64,
}

/// What the estimator publishes. `map` is the maximum-weight mode; targeting simulates only it.
#[derive(Clone, Debug)]
pub struct MapBelief {
    pub map: PlanetMap,
    /// Approximate-evidence weight of `map` among the retained modes (not a calibrated
    /// probability). `None` when no evidence weighting was computed or when the search was cut short
    /// (`search_limit` set): the weights are normalized over the modes found, so they would read
    /// as certainty.
    pub map_weight: Option<f64>,
    /// Other retained modes in descending weight, at most a few. Not consulted by targeting yet.
    pub alternatives: Vec<WeightedMap>,
    /// Covariance of `map` ordered by `[center_x, center_y, mass]` for each planet.
    pub parameter_covariance: Option<DMatrix<f64>>,
    /// Why `parameter_covariance` is unavailable. Unavailable is never zero uncertainty.
    pub covariance_unavailable_reason: Option<crate::estimator::CovarianceUnavailableReason>,
    /// Per planet of `map`, whether the data determine it (empty without a covariance).
    pub planet_identifiability: Vec<crate::estimator::Identifiability>,
    /// Terminal points classified as possible planet surface contacts.
    pub(crate) contacts: Arc<ContactGrid>,
    /// Possible contacts farther than 15 units from the surface
    /// of every planet in `map` (a model mismatch, or planets this slice does not model). With an
    /// empty map this is all of them.
    pub unmatched_contacts: usize,
    /// Coordinate RMSE of `map` against the regular samples of every path fitted. The live
    /// estimator no longer computes it (P18: it re-simulated every path on each publication and
    /// is misleading under chaotic divergence); `None` is unavailable. Offline tools compute it
    /// with `estimator::position_rmse`.
    pub model_position_rmse: Option<f64>,
    /// Set when the planet-count search stopped at its cap or time budget rather than by running
    /// out of proposals.
    pub search_limit: Option<crate::estimator::SearchLimit>,
    /// Residual correction for aiming (`estimator::residual`): the smoothed model error along
    /// the observed paths, spread to nearby space. Targeting adds it to the planets' field.
    pub residual_correction: Option<ResidualCorrection>,
    /// Why `residual_correction` is absent (gated off or not computed). Absent is not zero
    /// model error.
    pub residual_correction_unavailable_reason: Option<ResidualGate>,
    /// Model-error scalars the correction was (or would have been) built with; with `map` and
    /// the epoch's paths they rebuild it (`estimator::residual_correction`).
    pub residual_model: Option<ResidualModel>,
    /// Whether the planet cap is likely below the true count (P23); `None`: not assessed (the
    /// belief did not come from the estimator).
    pub count_limit: Option<crate::estimator::CountLimit>,
    /// Fog of war (P26, `estimator::Fog`): where unseen planets could be. `None`: not computed
    /// (the belief did not come from the estimator).
    pub fog: Option<std::sync::Arc<crate::estimator::Fog>>,
    /// What `fog` was built with; with `map` and the first `paths_fitted` paths of the epoch it
    /// rebuilds it (`estimator::unseen_fog`).
    pub fog_model: Option<crate::estimator::FogModel>,
    /// Paths of the map epoch the estimator had fitted when it published this belief.
    pub paths_fitted: Option<usize>,
    pub(crate) disclosed_for_aiming: bool,
}

impl MapBelief {
    pub fn new(map: PlanetMap, parameter_covariance: Option<DMatrix<f64>>) -> Self {
        let covariance_unavailable_reason = parameter_covariance
            .is_none()
            .then_some(crate::estimator::CovarianceUnavailableReason::NotComputed);
        Self {
            map,
            map_weight: None,
            alternatives: Vec::new(),
            parameter_covariance,
            covariance_unavailable_reason,
            planet_identifiability: Vec::new(),
            contacts: Arc::default(),
            unmatched_contacts: 0,
            model_position_rmse: None,
            search_limit: None,
            residual_correction: None,
            residual_correction_unavailable_reason: Some(ResidualGate::NotComputed),
            residual_model: None,
            count_limit: None,
            fog: None,
            fog_model: None,
            paths_fitted: None,
            disclosed_for_aiming: false,
        }
    }

    /// Attach the fog of war of the paths the belief had fitted.
    pub(crate) fn flex_geometry_ready(&self) -> bool {
        !self.map.planets.is_empty()
            && (self.disclosed_for_aiming
                || self
                    .paths_fitted
                    .is_some_and(|paths| paths >= flex::MIN_FITTED_PATHS))
    }

    pub fn set_fog(&mut self, fog: crate::estimator::Fog, paths_fitted: usize) {
        self.fog_model = Some(fog.model.clone());
        self.paths_fitted = Some(paths_fitted);
        self.fog = Some(std::sync::Arc::new(fog));
    }

    /// Probability that an unseen planet's centre lies within 100 units of `position`; `None`
    /// when no fog was computed.
    pub fn unseen_risk_at(&self, position: Vec2) -> Option<f64> {
        self.fog.as_ref().map(|fog| fog.risk_at(position))
    }

    /// Root mean square pull of the unseen planets at `position` (acceleration units); `None`
    /// when no fog was computed.
    pub fn unseen_pull_at(&self, position: Vec2) -> Option<f64> {
        self.fog.as_ref().map(|fog| fog.pull_at(position))
    }

    /// The residual correction at `position` (acceleration units); `None` when unavailable
    /// (`residual_correction_unavailable_reason`), never a silent zero.
    pub fn residual_correction_at(&self, position: Vec2) -> Option<Vec2> {
        self.residual_correction
            .as_ref()
            .map(|correction| correction.at(position))
    }

    pub fn contact_points(&self) -> &[Point] {
        self.contacts.points()
    }

    pub fn set_contact_points(&mut self, points: Vec<Point>) {
        let mut contacts = ContactGrid::default();
        for point in points {
            contacts.insert(point);
        }
        self.contacts = Arc::new(contacts);
    }

    /// The belief as recorded in capture diagnostics (`map_belief`). Dropped fields are simply
    /// absent; consumers must treat absent as unavailable, never zero.
    pub fn diagnostic_json(&self) -> serde_json::Value {
        let mut diagnostic = self.compact_diagnostic_json();
        diagnostic["contact_points"] = serde_json::json!(self.contact_points());
        diagnostic
    }

    pub(crate) fn compact_diagnostic_json(&self) -> serde_json::Value {
        serde_json::json!({
            "planets": self.map.planets,
            "covariance": self.parameter_covariance.as_ref().map(|matrix| {
                (0..matrix.nrows())
                    .map(|row| (0..matrix.ncols()).map(|col| matrix[(row, col)]).collect::<Vec<_>>())
                    .collect::<Vec<_>>()
            }),
            "covariance_unavailable_reason": self.covariance_unavailable_reason,
            "planet_identifiability": self.planet_identifiability,
            "map_weight": self.map_weight,
            "alternatives": self.alternatives.iter().map(|alternative| serde_json::json!({
                "planets": alternative.map.planets,
                "weight": alternative.weight,
            })).collect::<Vec<_>>(),
            "unmatched_contacts": self.unmatched_contacts,
            "model_position_rmse": self.model_position_rmse,
            "search_limit": self.search_limit,
            "residual_correction": self.residual_correction.as_ref().map(|c| serde_json::json!({
                "length": c.length,
                "max_magnitude": c.max_magnitude,
                "rows": c.rows,
            })),
            "residual_correction_unavailable_reason": self.residual_correction_unavailable_reason,
            "residual_model": self.residual_model,
            "count_limit": self.count_limit,
            "fog_model": self.fog_model,
            "paths_fitted": self.paths_fitted,
            "fog": self.fog.as_ref().map(|fog| fog.summary()),
        })
    }
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub(crate) struct KnownShot {
    launch: Point,
    velocity: f64,
    angle_degrees: f64,
}

type LaunchKey = (u32, u32);

fn angle_key(angle: f64) -> u64 {
    if angle == 0.0 { 0 } else { angle.to_bits() }
}

fn launch_key(point: &Point) -> LaunchKey {
    // Preserve f32 equality for signed zero.
    let bits = |v: f32| if v == 0.0 { 0 } else { v.to_bits() };
    (bits(point.x), bits(point.y))
}

/// Deliberate completed shots of the map epoch. `ordered` is the map's history for
/// diagnostics; `own_life` holds the integer-speed inputs launched from our current
/// placement. Spawns are random and never repeat, so `own_life` is emptied whenever we are
/// placed again instead of being kept per launch position.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(from = "Vec<KnownShot>")]
struct CompletedShots {
    ordered: Vec<KnownShot>,
    own_life: BTreeSet<(i32, u64)>,
}

impl CompletedShots {
    fn push(&mut self, shot: KnownShot, own_position: Option<&Point>) {
        if crate::players::is_debris(shot.angle_degrees, shot.velocity) {
            return;
        }
        if own_position == Some(&shot.launch) {
            self.own_life.extend(integer_inputs(&shot));
        }
        self.ordered.push(shot);
    }
}

fn integer_inputs(shot: &KnownShot) -> Option<(i32, u64)> {
    let velocity = shot.velocity as i32;
    (f64::from(velocity) == shot.velocity).then(|| (velocity, angle_key(shot.angle_degrees)))
}

impl From<Vec<KnownShot>> for CompletedShots {
    fn from(shots: Vec<KnownShot>) -> Self {
        let mut history = Self::default();
        for shot in shots {
            history.push(shot, None);
        }
        history
    }
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(from = "Vec<Point>")]
struct SpawnLocations {
    ordered: Vec<Point>,
    seen: BTreeSet<LaunchKey>,
}

impl SpawnLocations {
    fn observe(&mut self, point: &Point) {
        if self.seen.insert(launch_key(point)) {
            self.ordered.push(point.clone());
        }
    }
}

impl From<Vec<Point>> for SpawnLocations {
    fn from(ordered: Vec<Point>) -> Self {
        let seen = ordered.iter().map(launch_key).collect();
        Self { ordered, seen }
    }
}

/// Own energy for the next server step and its growth per step (`firing`). Targeting adds the
/// steps until a velocity is affordable to its flight time when ranking hits, so a shot that is
/// affordable soon competes with the cheap shots affordable now.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EnergyOutlook {
    pub energy: f64,
    pub per_step: f64,
}

impl EnergyOutlook {
    /// Steps until a shot of `velocity` is affordable (0 when it is now).
    pub fn wait_ticks(&self, velocity: i32) -> usize {
        let missing = f64::from(velocity) - self.energy;
        if missing <= 0.0 || self.per_step <= 0.0 {
            return 0;
        }
        (missing / self.per_step - 1e-9).ceil().max(0.0) as usize
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct HistoryPrefix {
    generation: u64,
    shots: usize,
    spawns: usize,
    covered_cells: usize,
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct BotState {
    own_id: Option<u32>,
    player_positions: BTreeMap<u32, Point>,
    /// Distinct spawn-like positions reported in this map epoch. These are observed
    /// possibilities, not a complete catalogue; a later spawn may be somewhere new.
    #[serde(default)]
    observed_spawn_locations: SpawnLocations,
    #[serde(skip)]
    map_belief: Option<MapBelief>,
    known_shots: CompletedShots,
    #[serde(skip)]
    recent_own_paths: near_miss::OwnPaths,
    #[serde(skip)]
    history_generation: u64,
    covered_cells: BTreeSet<(i32, i32)>,
    /// Discovery order for dispatch-time coverage prefixes in live recordings.
    #[serde(skip)]
    coverage_history: Vec<(i32, i32)>,
    in_flight: Vec<InFlightShot>,
    /// Local time (unix ms) of the latest observed event, or set for a decision; `None` when
    /// events are observed without a clock (doomed-target avoidance is then off).
    #[serde(default)]
    clock_ms: Option<i64>,
    /// Server steps per second measured from begin/finish pairs (`None`: not measured yet).
    #[serde(default)]
    step_rate: Option<f64>,
    /// Shots begun per player (slot reuse, `in_flight::SHOT_SLOTS`).
    #[serde(default)]
    begin_counts: BTreeMap<u32, u64>,
    /// Playing time left in the round (`round_clock`).
    #[serde(default)]
    round_clock: RoundClock,
    /// Every player's inferred energy and round score (`players`).
    #[serde(default)]
    players: PlayerLedger,
    /// Own energy growth for the wait term of hit ranking; `None` ranks as if every searched
    /// velocity were affordable now.
    #[serde(skip)]
    energy_outlook: Option<EnergyOutlook>,
}

impl BotState {
    /// Restore the bot's captured targeting state for offline inspection and replay.
    pub fn from_diagnostic_snapshot(
        snapshot: &serde_json::Value,
    ) -> Result<Self, serde_json::Error> {
        let mut state: Self = serde_json::from_value(snapshot.clone())?;
        // A snapshot holds one placement: its launches there are the current life's shots.
        if let Some(own) = state.own_position().cloned() {
            let shots = &mut state.known_shots;
            shots.own_life = shots
                .ordered
                .iter()
                .filter(|shot| shot.launch == own)
                .filter_map(integer_inputs)
                .collect();
        }
        Ok(state)
    }

    /// Forget everything tied to the previous map (shots, coverage, belief, spawn sightings).
    /// Called at every detected map boundary; a `Planets` message calls it too.
    pub fn start_new_map(&mut self) {
        // The connection's first `Planets` (handshake) precedes every position: no boundary.
        let boundary = !self.player_positions.is_empty();
        self.round_clock.new_map(self.clock_ms.filter(|_| boundary));
        if let Some(now_ms) = self.clock_ms.filter(|_| boundary) {
            self.players
                .new_map(self.player_positions.keys().copied(), now_ms);
        }
        self.known_shots = CompletedShots::default();
        self.history_generation += 1;
        self.covered_cells.clear();
        self.coverage_history.clear();
        self.map_belief = None;
        self.in_flight.clear();
        self.reset_near_miss_paths();
        // During map reinitialization, NewtonWars sends each player's new position
        // immediately before that player's Planets message. Other entries may still
        // be stale because those players' updates can arrive after this boundary.
        self.observed_spawn_locations = SpawnLocations::default();
        if let Some(own_id) = self.own_id
            && let Some(position) = self.player_positions.get(&own_id)
        {
            self.observed_spawn_locations.observe(position);
        }
    }

    /// Observe an event without a clock (tests, offline tools): in-flight shots get no begin time.
    pub fn observe(&mut self, event: &ServerEvent) {
        self.observe_event(event, None);
    }

    /// Observe an event received at `now_ms` (local unix ms).
    pub fn observe_at(&mut self, event: &ServerEvent, now_ms: i64) {
        self.clock_ms = Some(now_ms);
        self.observe_event(event, Some(now_ms));
    }

    fn observe_event(&mut self, event: &ServerEvent, now_ms: Option<i64>) {
        match event {
            ServerEvent::Planets { .. } => self.start_new_map(),
            ServerEvent::OwnId { player_id } => {
                self.own_id = Some(*player_id);
                self.known_shots.own_life.clear();
                self.reset_near_miss_paths();
            }
            ServerEvent::PlayerPosition { player_id, x, y } => {
                let position = Point { x: *x, y: *y };
                let old = self.player_positions.get(player_id).cloned();
                if let Some(now_ms) = now_ms
                    && old.as_ref() != Some(&position)
                {
                    self.players.repositioned(*player_id, old.as_ref(), now_ms);
                }
                self.observed_spawn_locations.observe(&position);
                self.set_player_position(*player_id, position);
            }
            ServerEvent::PlayerLeave { player_id } => {
                self.player_positions.remove(player_id);
                self.players.player_left(*player_id);
                self.in_flight.retain(|shot| shot.player_id != *player_id);
                self.reset_near_miss_paths();
            }
            ServerEvent::ShotBegin {
                player_id,
                angle,
                velocity,
            } => {
                // Every connection receives every ShotBegin broadcast. Shots take seconds to
                // finish, so in-flight own shots must already count as known outcomes.
                if let Some(now_ms) = now_ms {
                    self.players
                        .shot_begin(*player_id, *angle, *velocity, now_ms);
                }
                let ordinal = self.begin_counts.entry(*player_id).or_insert(0);
                *ordinal += 1;
                let ordinal = *ordinal;
                if crate::players::is_debris(*angle, *velocity) {
                    // The victim has moved, although its new position follows the burst.
                    self.reset_near_miss_paths();
                }
                // The new shot takes the slot of the shooter's 16th-last one, ending it silently.
                self.in_flight.retain(|shot| {
                    shot.player_id != *player_id || shot.ordinal + SHOT_SLOTS > ordinal
                });
                self.in_flight.push(InFlightShot {
                    player_id: *player_id,
                    launch: self.player_positions.get(player_id).cloned(),
                    velocity: *velocity,
                    angle_degrees: *angle,
                    begun_ms: now_ms,
                    ordinal,
                });
            }
            ServerEvent::ShotFin {
                player_id,
                angle,
                velocity,
                points,
            } => {
                if let Some(index) = self.in_flight.iter().position(|shot| {
                    shot.player_id == *player_id
                        && shot.velocity == *velocity
                        && shot.angle_degrees == *angle
                }) {
                    let shot = self.in_flight.swap_remove(index);
                    if let (Some(begun_ms), Some(now_ms)) = (shot.begun_ms, now_ms) {
                        self.measure_step_rate(points.len(), now_ms - begun_ms);
                    }
                    if Some(*player_id) == self.own_id
                        && shot.ordinal > self.recent_own_paths.launch_floor
                        && let Some(finished_ms) = now_ms
                        && shot.launch.is_some()
                        && shot.launch.as_ref() == points.first()
                        && !self.in_flight.iter().any(|other| {
                            other.player_id == *player_id
                                && other.velocity == *velocity
                                && other.angle_degrees == *angle
                                && other.launch == shot.launch
                        })
                    {
                        self.recent_own_paths
                            .record(*velocity, *angle, finished_ms, points);
                    }
                }
                self.players.shot_finished(*player_id, points.last());
                if let Some(now_ms) = now_ms {
                    self.round_clock.shot_finished(now_ms);
                }
                // All paths contribute to coverage. The shot cache keeps deliberate launches.
                for cell in path_cells(&points[..points.len().saturating_sub(1)]) {
                    if self.covered_cells.insert(cell) {
                        self.coverage_history.push(cell);
                    }
                }
                if let Some(launch) = points.first() {
                    let shot = KnownShot {
                        launch: launch.clone(),
                        velocity: *velocity,
                        angle_degrees: *angle,
                    };
                    let own = self.own_id.and_then(|id| self.player_positions.get(&id));
                    self.known_shots.push(shot, own);
                }
            }
            ServerEvent::OwnEnergy { player_id, energy } => {
                if let Some(now_ms) = now_ms {
                    self.players.own_energy(*player_id, *energy, now_ms);
                }
            }
            _ => {}
        }
    }

    /// Fold one finished shot's duration into the step-rate estimate. Short flights are skipped:
    /// receive jitter of a step or two dominates them.
    fn measure_step_rate(&mut self, point_count: usize, duration_ms: i64) {
        if duration_ms < 1_000 || point_count < 2 {
            return;
        }
        let sample = (point_count - 1) as f64 / (duration_ms as f64 / 1000.0);
        self.step_rate = Some(match self.step_rate {
            // One flight caught in a network stall counts as at most 10% off.
            Some(rate) => 0.9 * rate + 0.1 * sample.clamp(0.9 * rate, 1.1 * rate),
            None => sample,
        });
    }

    /// Server steps per second measured from shot lengths, `None` before the first long shot.
    pub fn measured_step_rate(&self) -> Option<f64> {
        self.step_rate
    }

    /// How many ticks a new shot at `victim` may fly (`TargetingSettings::min_flight_survival`).
    /// By impact the victim must not have died, and we at most once: the debris of our second
    /// death takes the shot's slot.
    fn flight_limit(&self, settings: &TargetingSettings, victim: u32) -> usize {
        let longest = settings.max_simulation_ticks.max(2);
        let (Some(now), Some(own)) = (self.clock_ms, self.own_id) else {
            return longest;
        };
        let per_tick = |id| {
            let players = self.player_positions.keys().copied();
            let share = settings.own_pace_share;
            self.players.death_rate(id, players, share, now) * 1000.0 / self.step_rate()
        };
        let (theirs, ours) = (per_tick(victim), per_tick(own));
        (MIN_FLIGHT_LIMIT..longest)
            .find(|&ticks| {
                let t = ticks as f64;
                (-(theirs + ours) * t).exp() * (1.0 + ours * t) < settings.min_flight_survival
            })
            .unwrap_or(longest)
    }

    /// Server steps per second: measured, else `in_flight::DEFAULT_STEP_RATE`.
    pub fn step_rate(&self) -> f64 {
        self.step_rate.unwrap_or(DEFAULT_STEP_RATE)
    }

    /// Set the decision time (local unix ms) the policy times in-flight shots against.
    pub fn set_clock_ms(&mut self, now_ms: i64) {
        self.clock_ms = Some(now_ms);
    }

    /// Set the energy outlook hit ranking adds wait ticks from (`firing`).
    pub fn set_energy_outlook(&mut self, outlook: Option<EnergyOutlook>) {
        self.energy_outlook = outlook;
    }

    fn wait_ticks(&self, velocity: i32) -> usize {
        self.energy_outlook
            .map_or(0, |outlook| outlook.wait_ticks(velocity))
    }

    fn own_position(&self) -> Option<&Point> {
        self.player_positions.get(&self.own_id?)
    }

    /// Whether we already fired this deliberate shot in the current life, completed or still in
    /// flight. A life is one placement: the trajectory's first point, `PlayerPosition`, and the
    /// launch captured at `ShotBegin` are the same f32 rounding of the server's launch position.
    pub fn is_known_shot(&self, velocity: i32, angle_degrees: impl Into<f64>) -> bool {
        let angle = angle_degrees.into();
        if crate::players::is_debris(angle, f64::from(velocity)) {
            return false;
        }
        let Some(own) = self.own_position() else {
            return false;
        };
        self.known_shots
            .own_life
            .contains(&(velocity, angle_key(angle)))
            || self.own_projectiles().any(|shot| {
                shot.launch.as_ref() == Some(own)
                    && shot.velocity == f64::from(velocity)
                    && shot.angle_degrees == angle
            })
    }

    /// Aim only needs the current life's shots. The session owns the full event history.
    pub(crate) fn snapshot_for_aim(&self) -> Self {
        Self {
            own_id: self.own_id,
            player_positions: self.player_positions.clone(),
            known_shots: CompletedShots {
                own_life: self.known_shots.own_life.clone(),
                ..Default::default()
            },
            recent_own_paths: self.recent_own_paths.clone(),
            covered_cells: self.covered_cells.clone(),
            in_flight: self.in_flight.clone(),
            clock_ms: self.clock_ms,
            step_rate: self.step_rate,
            begin_counts: self.begin_counts.clone(),
            round_clock: self.round_clock.clone(),
            players: self.players.clone(),
            ..Self::default()
        }
    }

    pub(crate) fn history_prefix(&self) -> HistoryPrefix {
        HistoryPrefix {
            generation: self.history_generation,
            shots: self.known_shots.ordered.len(),
            spawns: self.observed_spawn_locations.ordered.len(),
            covered_cells: self.coverage_history.len(),
        }
    }

    pub(crate) fn decision_history<'a>(
        &'a self,
        prefix: HistoryPrefix,
        contacts: &'a [Point],
    ) -> Option<crate::event_store::DecisionHistory<'a, KnownShot>> {
        (prefix.generation == self.history_generation).then(|| {
            crate::event_store::DecisionHistory {
                generation: prefix.generation,
                known_shots: &self.known_shots.ordered[..prefix.shots],
                spawns: &self.observed_spawn_locations.ordered[..prefix.spawns],
                covered_cells: &self.coverage_history[..prefix.covered_cells],
                contacts,
            }
        })
    }

    pub fn diagnostic_snapshot(&self) -> serde_json::Value {
        let mut snapshot = self.compact_diagnostic_snapshot();
        snapshot["known_shots"] = serde_json::json!(self.known_shots.ordered);
        snapshot["observed_spawn_locations"] =
            serde_json::json!(self.observed_spawn_locations.ordered);
        snapshot["covered_cells"] = serde_json::json!(self.covered_cells);
        snapshot
    }

    pub(crate) fn compact_diagnostic_snapshot(&self) -> serde_json::Value {
        serde_json::json!({
            "own_id": self.own_id,
            "player_positions": self.player_positions,
            "spawn_locations_complete": false,
            "new_spawn_locations_possible": true,
            "in_flight": self.in_flight,
            "clock_ms": self.clock_ms,
            "step_rate": self.step_rate,
            "begin_counts": self.begin_counts,
            "round_clock": self.round_clock,
            "players": self.players,
        })
    }

    pub fn player_positions(&self) -> &BTreeMap<u32, Point> {
        &self.player_positions
    }

    /// Update a position from a simulated/test state that is not evidence of a spawn.
    pub fn set_player_position(&mut self, player_id: u32, position: Point) {
        if Some(player_id) == self.own_id
            && self.player_positions.get(&player_id) != Some(&position)
        {
            // We were placed again (respawn, join or new map): a new life.
            self.known_shots.own_life.clear();
        }
        self.player_positions.insert(player_id, position);
        self.reset_near_miss_paths();
    }

    fn reset_near_miss_paths(&mut self) {
        let last_launch = self
            .own_id
            .and_then(|id| self.begin_counts.get(&id))
            .copied()
            .unwrap_or(0);
        self.recent_own_paths.reset(last_launch);
    }

    /// Distinct positions reported during the current map epoch. More locations may exist.
    pub fn observed_spawn_locations(&self) -> &[Point] {
        &self.observed_spawn_locations.ordered
    }

    pub(crate) fn has_own_projectile(&self) -> bool {
        self.own_projectiles().next().is_some()
    }

    pub(crate) fn has_deliberate_own_projectile(&self) -> bool {
        self.own_projectiles()
            .any(|shot| !crate::players::is_debris(shot.angle_degrees, shot.velocity))
    }

    pub(crate) fn flex_geometry_ready(&self) -> bool {
        self.map_belief
            .as_ref()
            .is_some_and(MapBelief::flex_geometry_ready)
    }

    pub(crate) fn flex_projectile_limit_reached(&self, rules: FlexRules) -> bool {
        if rules.overtake {
            self.own_projectiles()
                .filter(|shot| !crate::players::is_debris(shot.angle_degrees, shot.velocity))
                .nth(1)
                .is_some()
        } else {
            rules.single_projectile && self.has_deliberate_own_projectile()
        }
    }

    fn own_projectiles(&self) -> impl Iterator<Item = &InFlightShot> {
        self.in_flight
            .iter()
            .filter(|shot| Some(shot.player_id) == self.own_id)
    }

    pub fn own_id(&self) -> Option<u32> {
        self.own_id
    }

    pub fn map_belief(&self) -> Option<&MapBelief> {
        self.map_belief.as_ref()
    }

    pub fn set_map_belief(&mut self, map_belief: Option<MapBelief>) {
        self.map_belief = map_belief;
    }

    /// Estimated playing time left in the round at `now_ms` (`round_clock`).
    pub fn round_time_left_ms(&self, now_ms: i64) -> Option<i64> {
        self.round_clock.time_left_ms(now_ms)
    }

    /// Restore a round length measured on an earlier map (offline replays of one-map captures).
    pub fn set_round_play_ms(&mut self, play_ms: Option<i64>) {
        self.round_clock.set_play_ms(play_ms);
    }

    /// The inferred energy of `player` at `now_ms`, `None` when unknown (`players`).
    pub fn player_energy(&self, player: u32, now_ms: i64) -> Option<f64> {
        self.players.energy(player, now_ms)
    }

    pub(crate) fn forecast_best(&mut self) {
        if let (Some(start), Some(play)) = (self.clock_ms, self.round_clock.play_ms()) {
            self.players.forecast_best(start, play);
        }
    }

    fn impact_bounty(&self, victim: u32, shot: &ShotChoice, now_ms: i64) -> Option<u32> {
        let latency = (FIRE_LATENCY_MS * 0.06).round() as usize;
        self.players.bounty_at(
            victim,
            now_ms,
            shot.wait_ticks + shot.flight_ticks.saturating_sub(1) + latency,
        )
    }

    /// The inferred bounty on killing `player` (`players`), `None` when unknown.
    pub fn player_bounty(&self, player: u32) -> Option<u32> {
        self.players.bounty(player)
    }
}

/// Below this energy a shot without a predicted hit is not fired; the bot waits for energy.
pub const APPROACH_MIN_ENERGY: f64 = 15.0;
/// Hit ranking weight of one unit of predicted impact offset, in flight ticks.
const MISS_DISTANCE_TICKS: f64 = 5.0;
/// How far ahead an in-flight shot predicted to kill us counts as a threat (`Decision::own_doom`):
/// about the next decision (energy poll 1 s plus the map wait).
const THREAT_HORIZON_MS: f64 = 1_500.0;
/// Alternative hits recorded per decision (`Decision::top_hits`).
const RECORDED_HITS: usize = 5;
/// Flight ticks over which a predicted hit's chance falls by a factor e (the recalibrated
/// `in_flight::kill_probability`: 0.72 below 40 ticks, 0.25 at 80-99).
const HIT_TICKS_PER_EFOLD: f64 = 55.0;
/// Launch velocities above this threshold pay an excess-speed energy penalty unless we are
/// imminently doomed or in the closing seconds of a round (when unspent energy is forfeited).
const EXCESS_SPEED_THRESHOLD: i32 = 12;
/// Flight-tick equivalent charged per unit of launch velocity above `EXCESS_SPEED_THRESHOLD`.
const EXCESS_SPEED_TICKS: f64 = 2.0;
/// Own doom probability above which energy conservation turns off (spend before death).
const OWN_DOOM_SPEND_THRESHOLD: f64 = 0.25;
/// Remaining round time (ms) below which energy conservation turns off (spend before buzzer).
const ROUND_END_SPEND_MS: i64 = 3_000;
/// Grace margin (ms) added to `round_time_left_ms` before penalizing shots that miss the buzzer.
const ROUND_END_GRACE_MS: f64 = 250.0;
/// Tick penalty for a shot whose predicted impact falls past `round_time_left_ms + grace`.
const ROUND_END_OVERSHOOT_TICKS: f64 = 200.0;
/// Flight ticks above which 16-slot projectile ring-buffer eviction and rival races accelerate.
const SLOT_HAZARD_START_TICKS: usize = 100;
/// No pace shortens the longest flight below this (`min_flight_survival`).
const MIN_FLIGHT_LIMIT: usize = 60;
/// Extra tick penalty per flight tick past `SLOT_HAZARD_START_TICKS`.
const SLOT_HAZARD_SLOPE: f64 = 1.0;
const PREFER_TENTHS_LEVEL: f64 = HIT_RESERVE / 2.0;
const PREFER_WHOLE_LEVEL: f64 = PREFER_TENTHS_LEVEL / 2.0;
/// When the original fits, only trade this much predicted impact offset for a cheaper angle.
const MAX_PROACTIVE_MISS_INCREASE: f64 = 1.0;

/// Devtool's alternatives for the first pass after a live roster change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReaimSearch {
    #[default]
    Full,
    Bearing,
    Bracket,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SparsePolicy {
    Ordinary,
    Refined,
    /// Devtool comparison without the low-residual handoff.
    AlwaysRefined,
    /// Stop the original unrefined opening at this path count.
    Until(usize),
}

/// Loadable from JSON (`devtool eval --config`): missing keys take the defaults, unknown keys are
/// errors.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TargetingSettings {
    pub angle_step_degrees: u16,
    pub max_simulation_ticks: usize,
    /// The least chance that a shot's flight outlasts neither its target nor its shooter, at
    /// the pace players die lately; a longer flight is not fired. 0.185 is 1.25 average
    /// lifetimes among equals, and shortens flights below `max_simulation_ticks` only when
    /// players die more than about 25 times a minute.
    pub min_flight_survival: f64,
    /// How much of a player's death rate is its own recent one for `min_flight_survival`; the
    /// rest is the average of the game's players.
    pub own_pace_share: f64,
    pub target_radius: f64,
    /// New coverage cells (`coverage::CELL_SIZE`) a probe's predicted path must cross to be
    /// fired when no hit is predicted (`ShotReason::Information`); infinite disables probes.
    pub information_threshold: f64,
    /// Maximum approach-distance penalty for retracing observed space (world units).
    pub coverage_penalty: f64,
    /// A predicted hit whose victim an in-flight shot kills first with at least this chance is
    /// skipped (`in_flight::doom_probability`); above 1 disables doomed-target avoidance. Just
    /// below the lowest `kill_probability` (0.05), so any predicted kill dooms its victim: P24
    /// replays lost 16 true hits (5 held out) when kills more than 100 ticks away no longer did.
    pub doom_threshold: f64,
    /// Kills a unit of energy gained is worth when ranking hits (the killer gains half the
    /// victim's energy). Zero disables this reward.
    pub energy_value: f64,
    /// Flight ticks added to the ranking score per unit of launch energy (speed).
    pub velocity_cost_ticks: f64,
    /// Multiplier for flight time in the ranking score, separate from impact offset.
    pub flight_cost_scale: f64,
    /// Weight of the victim's inferred bounty (extra score points) when ranking hits; 0 off.
    /// At 1 a kill on the round leader counts as the two points it scores (P24 replays: score
    /// +2% on captures 53 and 55-68, +5% held out on 69-71).
    pub bounty_value: f64,
    /// Aim and predict in-flight kills with the belief's residual correction; off simulates
    /// against the planet map alone (ablation).
    pub residual_correction: bool,
    /// Centre a chosen predicted hit with `fractional::centered_angle` before firing, keeping the
    /// centred angle only if it still hits the same victim with the current roster (P8; live
    /// switch `EINSTEINBOT_CENTRE_HITS`).
    pub centre_hits: bool,
    /// Also forecast other players' in-flight shots in ordinary targeting (P9, experiment
    /// switch `EINSTEINBOT_OPPONENT_FORECAST`): doomed-target skips and victim energy at impact.
    /// Off forecasts only our own shots.
    pub opponent_forecast: bool,
    /// Devtool's live comparison arm. The normal client never enables it.
    #[serde(skip)]
    pub experiment_short_angles: bool,
    /// Devtool only, for paced 60 Hz rounds.
    #[serde(skip)]
    pub experiment_best: bool,
    /// Devtool only. Screen every nonempty map and retry long hits at one degree.
    #[serde(skip)]
    pub experiment_widen: bool,
    /// Devtool only. Wait on a predicted hit with a high summed fog risk.
    #[serde(skip)]
    pub experiment_fog_wait: bool,
    /// None selects the live policy from the allocated estimator workers.
    #[serde(skip)]
    pub sparse_policy: Option<SparsePolicy>,
    /// Devtool only. Require ordinary backlog or unresolved contacts from this path.
    #[serde(skip)]
    pub sparse_gate_from: Option<usize>,
    #[serde(skip)]
    pub sparse_timings: bool,
    #[serde(skip)]
    pub sparse_screen: bool,
    #[serde(skip)]
    pub reaim_search: ReaimSearch,
    /// Disable the live budget fallback for devtool comparisons.
    #[serde(skip)]
    pub disable_budget_angles: bool,
    /// Voluntary live constraints, configured by the CLI.
    #[serde(skip)]
    pub flex: FlexRules,
}

impl Default for TargetingSettings {
    fn default() -> Self {
        Self {
            angle_step_degrees: 10,
            max_simulation_ticks: 180,
            min_flight_survival: 0.185,
            own_pace_share: 0.5,
            target_radius: 4.0,
            information_threshold: f64::INFINITY,
            coverage_penalty: 40.0,
            doom_threshold: 0.04,
            energy_value: 0.0,
            velocity_cost_ticks: 0.0,
            flight_cost_scale: 1.0,
            bounty_value: 0.6,
            residual_correction: true,
            centre_hits: true,
            opponent_forecast: true,
            experiment_short_angles: false,
            experiment_best: false,
            experiment_widen: false,
            experiment_fog_wait: false,
            sparse_policy: None,
            sparse_gate_from: None,
            sparse_timings: false,
            sparse_screen: false,
            reaim_search: ReaimSearch::Full,
            disable_budget_angles: false,
            flex: FlexRules::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShotReason {
    Hit,
    Information,
    Approach,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShotChoice {
    pub velocity: i32,
    pub angle_degrees: f64,
    pub miss_distance: f64,
    pub information_score: f64,
    pub uncertainty_available: bool,
    pub covered_fraction: f64,
    /// A provisional contact disk intersects this path before its closest target passage.
    pub contact_before_target: bool,
    pub reason: ShotReason,
    pub predicted_hit: bool,
    pub predicted_victim: Option<u32>,
    /// Simulated ticks until the path ends (impact for a predicted hit).
    pub flight_ticks: usize,
    /// Steps until the shot is affordable (`EnergyOutlook`); ranking adds them to the flight.
    pub wait_ticks: usize,
    /// Chance the predicted victim is killed by an in-flight shot before this one lands;
    /// `None` when not computed (no predicted hit, or no clock).
    pub victim_doom: Option<f64>,
    /// Predicted hits skipped because their victim was doomed.
    pub doomed_hits_skipped: usize,
    /// The predicted victim's inferred energy at our impact (`players`); `None` when
    /// unknown or not a hit.
    pub victim_energy: Option<f64>,
    /// The predicted victim's inferred bounty (`players`); `None` when unknown or not a hit.
    pub victim_bounty: Option<u32>,
}

fn own_hit_pending(kills: &[PredictedKill], own: u32, victim: u32) -> bool {
    kills
        .iter()
        .any(|kill| kill.shooter == own && kill.victim == victim)
}

/// Why the policy fired nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitReason {
    /// Our position or every target is unknown.
    NoTarget,
    /// Below 2 energy, or below `APPROACH_MIN_ENERGY` without a predicted hit.
    LowEnergy,
    /// Every predicted hit's victim is killed first by a shot in flight.
    AllHitsDoomed,
    /// An own projectile is predicted to hit each remaining target.
    OwnHitPending,
    NoCandidate,
    FlexRestriction,
    Cancelled,
}

/// A targeting decision: the shot, or why there is none, and the context it was made in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Decision {
    pub choice: Option<ShotChoice>,
    budget_angles: BudgetAngles,
    pub wait_reason: Option<WaitReason>,
    /// Estimated playing time left (`round_clock`); `None` until a full map was observed.
    pub round_time_left_ms: Option<i64>,
    /// Chance an in-flight shot kills us within `THREAT_HORIZON_MS`; `None` without a clock.
    pub own_doom: Option<f64>,
    /// The longest flight allowed at the game's pace, at the player it is longest for
    /// (`TargetingSettings::min_flight_survival`).
    pub flight_limit_ticks: Option<usize>,
    /// Ranked candidates (unknown outcomes first) and predicted hits among them.
    pub candidates: usize,
    pub hits: usize,
    /// The best predicted hits in ranking order, before doomed ones are skipped.
    pub top_hits: Vec<HitSummary>,
    /// Measured passage used by an accepted own-route retry.
    pub observed_retry: Option<ObservedRetry>,
    /// The hit model rerank of the deciding hit ranking (`Ranker::Model` only).
    pub rerank: Option<hit_model::Rerank>,
    /// Centring of the chosen predicted hit; `None` when it did not run (switch off, no hit).
    pub centring: Option<HitCentring>,
    /// Other players' in-flight shots forecast for this decision; `None` when the switch is off
    /// or there is no clock.
    pub opponent_forecast: Option<OpponentForecast>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct BudgetAngles {
    tenth: Option<ShotChoice>,
    whole: Option<ShotChoice>,
}

/// Centring of a chosen predicted hit (`TargetingSettings::centre_hits`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct HitCentring {
    /// The ranked hit's angle.
    pub from_angle_degrees: f64,
    /// The centred wire angle and its change (wrapped); `None` when `centered_angle` found no
    /// step within its limits.
    pub to_angle_degrees: Option<f64>,
    pub angle_change_degrees: Option<f64>,
    /// The centred angle still hit the same victim with the current roster and was chosen;
    /// otherwise the ranked angle fires.
    pub kept: bool,
    pub elapsed_us: u64,
}

/// What forecasting other players' in-flight shots did in one decision (P9).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct OpponentForecast {
    /// Other players' shots simulated (debris included).
    pub shots: usize,
    /// Wall time of their simulation, in microseconds.
    pub micros: u64,
    /// Their predicted kills, in shot order.
    pub kills: Vec<PredictedKill>,
    /// Ranked hits skipped because another shot kills the victim before ours lands (fallback
    /// and centring checks are not counted).
    pub doomed_skips: usize,
    /// Ranked hits whose victim energy at impact includes a kill the victim's own shot makes
    /// first.
    pub energy_gains: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct ObservedRetry {
    pub original_angle_degrees: f64,
    pub finished_ms: i64,
    pub passage_tick: f64,
}

/// One considered hit, for the decision record.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct HitSummary {
    pub velocity: i32,
    pub angle_degrees: f64,
    pub victim: u32,
    pub flight_ticks: usize,
    pub wait_ticks: usize,
    pub miss_distance: f64,
    /// `hit_score`, lower is better.
    pub score: f64,
    pub victim_doom: Option<f64>,
    pub victim_energy: Option<f64>,
    pub victim_bounty: Option<u32>,
    /// In-flight shots predicted to kill the victim before this hit would land.
    pub doomed_by: Vec<PredictedKill>,
    /// The hit model's probability when the rerank scored this hit.
    pub model_probability: Option<f64>,
}

impl Decision {
    pub(crate) fn choice_for_budget(&self, planner: &CommandPlanner) -> Option<ShotChoice> {
        let full = self.choice?;
        let BudgetAngles { tenth, whole } = self.budget_angles;
        if tenth.is_none() && whole.is_none() {
            return Some(full);
        }
        let now = Instant::now();
        let fits = |shot: &ShotChoice| planner.can_send_hit(shot.velocity, shot.angle_degrees, now);
        if !fits(&full) {
            return tenth
                .filter(fits)
                .or_else(|| whole.filter(fits))
                .or(Some(full));
        }

        let credit = planner.credit_at(now);
        let similar_miss = |short: &ShotChoice| {
            short.miss_distance <= full.miss_distance + MAX_PROACTIVE_MISS_INCREASE
        };
        if credit < PREFER_WHOLE_LEVEL
            && let Some(short) = whole.filter(similar_miss)
        {
            return Some(short);
        }
        if credit < PREFER_TENTHS_LEVEL
            && let Some(short) = tenth.filter(similar_miss)
        {
            return Some(short);
        }
        Some(full)
    }

    fn waiting(self, reason: WaitReason) -> Self {
        Self {
            wait_reason: Some(reason),
            ..self
        }
    }

    fn firing(self, choice: ShotChoice) -> Self {
        Self {
            choice: Some(choice),
            ..self
        }
    }

    pub fn diagnostic_json(&self) -> serde_json::Value {
        serde_json::json!({
            "wait_reason": self.wait_reason,
            "round_time_left_ms": self.round_time_left_ms,
            "own_doom": self.own_doom,
            "flight_limit_ticks": self.flight_limit_ticks,
            "candidates": self.candidates,
            "hits": self.hits,
            "top_hits": self.top_hits,
            "observed_retry": self.observed_retry,
            "centring": self.centring,
            "opponent_forecast": self.opponent_forecast,
            "rerank": self.rerank,
        })
    }
}

/// Return the live targeting and estimator worker budgets. Leave a core for session I/O
/// when possible, and give the estimator most of the remaining capacity.
pub(crate) fn live_compute_workers(
    cores: usize,
    clients: usize,
    estimating: bool,
) -> (usize, usize) {
    if !estimating {
        return (cores.saturating_sub(1).max(1), 0);
    }
    let compute = cores.saturating_sub(1).max(2);
    let targeting = (compute / 3).clamp(1, clients.saturating_add(1));
    (targeting, compute - targeting)
}

/// How predicted hits are ordered: `hit_score` alone, or its shortlist reranked by the frozen
/// hit model (P7, the default; `Heuristic` remains for offline comparisons).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Ranker {
    Heuristic,
    #[default]
    Model,
}

#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct CandidateSearchWork {
    pub exact_integrations: usize,
    pub reused_paths: usize,
    pub screened_controls: usize,
    pub safe_wave_candidates: usize,
    pub thinned_screen: bool,
}

#[derive(Default)]
struct CandidateCounters {
    exact_integrations: std::sync::atomic::AtomicUsize,
    reused_paths: std::sync::atomic::AtomicUsize,
    screened_controls: std::sync::atomic::AtomicUsize,
    safe_wave_candidates: std::sync::atomic::AtomicUsize,
    thinned_screen: std::sync::atomic::AtomicBool,
}

impl CandidateCounters {
    fn measurement(&self) -> CandidateSearchWork {
        use std::sync::atomic::Ordering::Relaxed;
        CandidateSearchWork {
            exact_integrations: self.exact_integrations.load(Relaxed),
            reused_paths: self.reused_paths.load(Relaxed),
            screened_controls: self.screened_controls.load(Relaxed),
            safe_wave_candidates: self.safe_wave_candidates.load(Relaxed),
            thinned_screen: self.thinned_screen.load(Relaxed),
        }
    }
}

struct CandidateExperiment<'a> {
    routes: &'a [PreparedRoute],
    reuse_paths: bool,
    thin_screen: bool,
    work: CandidateCounters,
}

pub struct TargetingPolicy {
    pub(crate) aim_pressure: bool,
    pub(crate) sparse_screen: bool,
    pub(crate) reaim_search: ReaimSearch,
    settings: TargetingSettings,
    world: WorldParameters,
    pool: Option<Arc<rayon::ThreadPool>>,
    /// Hits kept in `Decision::top_hits` (offline exports record every hit).
    recorded_hits: usize,
    ranker: Ranker,
    prepared_route_samples: usize,
}

impl Default for TargetingPolicy {
    fn default() -> Self {
        Self::new(TargetingSettings::default())
    }
}

impl TargetingPolicy {
    pub fn new(settings: TargetingSettings) -> Self {
        Self {
            settings,
            world: WorldParameters::default(),
            pool: None,
            aim_pressure: false,
            sparse_screen: false,
            reaim_search: settings.reaim_search,
            recorded_hits: RECORDED_HITS,
            ranker: Ranker::default(),
            prepared_route_samples: prepared::MAX_TICKS + 1,
        }
    }

    pub fn with_ranker(mut self, ranker: Ranker) -> Self {
        self.ranker = ranker;
        self
    }

    /// Record up to `count` ranked hits in `Decision::top_hits` (default `RECORDED_HITS`).
    pub fn with_recorded_hits(mut self, count: usize) -> Self {
        self.recorded_hits = count;
        self
    }

    pub(crate) fn with_pool(mut self, pool: Arc<rayon::ThreadPool>) -> Self {
        self.pool = Some(pool);
        self
    }

    pub fn choose(&self, state: &BotState, energy: f64) -> Option<ShotChoice> {
        self.decide(state, energy).choice
    }

    pub fn decide(&self, state: &BotState, energy: f64) -> Decision {
        self.choose_with_check(state, energy, || true)
    }

    pub fn decide_with_flight_paths(
        &self,
        state: &BotState,
        energy: f64,
        flight_paths: &mut FlightPaths,
    ) -> Decision {
        self.choose_with_start(
            state,
            energy,
            None,
            || true,
            || {},
            None,
            Some(flight_paths),
        )
    }

    /// Offline targeting experiment. Reuse paths only when the caller can establish that
    /// preparation used the same field, residual correction and simulation settings.
    pub fn decide_with_cached_candidates(
        &self,
        state: &BotState,
        energy: f64,
        routes: &[PreparedRoute],
        reuse_paths: bool,
        thin_screen: bool,
    ) -> (Decision, CandidateSearchWork) {
        let experiment = CandidateExperiment {
            routes,
            reuse_paths,
            thin_screen,
            work: CandidateCounters::default(),
        };
        let decision =
            self.choose_with_start(state, energy, None, || true, || {}, Some(&experiment), None);
        (decision, experiment.work.measurement())
    }

    pub fn decide_while_running(
        &self,
        state: &BotState,
        energy: f64,
        running: &std::sync::atomic::AtomicBool,
    ) -> Decision {
        self.decide_on_worker(state, energy, None, running, || {}, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn decide_on_worker_with_cached_candidates(
        &self,
        state: &BotState,
        energy: f64,
        budget: Option<&CommandPlanner>,
        running: &std::sync::atomic::AtomicBool,
        on_start: impl FnOnce() + Send,
        routes: (&[PreparedRoute], bool),
        flight_paths: Option<&mut FlightPaths>,
    ) -> (Decision, CandidateSearchWork) {
        let experiment = CandidateExperiment {
            routes: routes.0,
            reuse_paths: routes.1,
            thin_screen: false,
            work: CandidateCounters::default(),
        };
        let decision = self.choose_with_start(
            state,
            energy,
            budget,
            || running.load(std::sync::atomic::Ordering::Relaxed),
            on_start,
            Some(&experiment),
            flight_paths,
        );
        (decision, experiment.work.measurement())
    }

    pub(crate) fn decide_on_worker(
        &self,
        state: &BotState,
        energy: f64,
        budget: Option<&CommandPlanner>,
        running: &std::sync::atomic::AtomicBool,
        on_start: impl FnOnce() + Send,
        flight_paths: Option<&mut FlightPaths>,
    ) -> Decision {
        self.choose_with_start(
            state,
            energy,
            budget,
            || running.load(std::sync::atomic::Ordering::Relaxed),
            on_start,
            None,
            flight_paths,
        )
    }

    fn choose_with_check(
        &self,
        state: &BotState,
        energy: f64,
        running: impl Fn() -> bool + Sync,
    ) -> Decision {
        self.choose_with_start(state, energy, None, running, || {}, None, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn choose_with_start(
        &self,
        state: &BotState,
        energy: f64,
        budget: Option<&CommandPlanner>,
        running: impl Fn() -> bool + Sync,
        on_start: impl FnOnce() + Send,
        experiment: Option<&CandidateExperiment<'_>>,
        mut flight_paths: Option<&mut FlightPaths>,
    ) -> Decision {
        let choose = || {
            on_start();
            let mut search = |step| {
                self.choose_candidates(
                    state,
                    energy,
                    budget,
                    &running,
                    experiment,
                    step,
                    flight_paths.as_deref_mut(),
                )
            };
            if !self.settings.experiment_widen {
                return search(self.settings.angle_step_degrees);
            }
            let first = search(5);
            // flight_ticks includes the launch sample.
            if self.reaim_search == ReaimSearch::Full
                && first
                    .choice
                    .as_ref()
                    .is_some_and(|c| c.predicted_hit && c.flight_ticks > 90)
                && running()
            {
                search(1)
            } else {
                first
            }
        };
        match &self.pool {
            Some(pool) => pool.install(choose),
            None => choose(),
        }
    }

    fn velocity_limit(&self, state: &BotState, energy: f64) -> i32 {
        // Reserve energy for the next shot while the first blind duel probe flies.
        let blind_duel = self.settings.flex == FlexRules::default()
            && state.player_positions.len() == 2
            && state.map_belief.is_none()
            && state.covered_cells.is_empty()
            && state.known_shots.own_life.is_empty()
            && !state.has_own_projectile();
        (energy.floor() as i32).min(if blind_duel { 10 } else { 50 })
    }

    #[allow(clippy::too_many_arguments)]
    fn choose_candidates(
        &self,
        state: &BotState,
        energy: f64,
        budget: Option<&CommandPlanner>,
        running: &(impl Fn() -> bool + Sync),
        experiment: Option<&CandidateExperiment<'_>>,
        step: u16,
        mut flight_paths: Option<&mut FlightPaths>,
    ) -> Decision {
        use std::sync::atomic::Ordering::Relaxed;
        let mut decision = Decision::default();
        let (Some(own_id), Some(start)) = (
            state.own_id,
            state.own_id.and_then(|id| state.player_positions.get(&id)),
        ) else {
            return decision.waiting(WaitReason::NoTarget);
        };
        if state.player_positions.len() == 1 {
            return decision.waiting(WaitReason::NoTarget);
        }
        if !energy.is_finite() || energy < 2.0 {
            return decision.waiting(WaitReason::LowEnergy);
        }

        let rules = self.settings.flex;
        if state.flex_projectile_limit_reached(rules) {
            return decision.waiting(WaitReason::FlexRestriction);
        }
        let max_velocity = self.velocity_limit(state, energy);
        let (min_velocity, max_velocity) = if rules.fixed_speed {
            (flex::FIXED_SPEED, max_velocity.min(flex::FIXED_SPEED))
        } else {
            (2, max_velocity)
        };
        if max_velocity < min_velocity {
            return decision.waiting(WaitReason::LowEnergy);
        }
        let geometry = rules.uses_geometry() && state.flex_geometry_ready();
        let overtake_followup = rules.overtake && state.has_deliberate_own_projectile();
        let flex_path = geometry || rules.overtake;
        let empty_map = PlanetMap { planets: vec![] };
        let map = state
            .map_belief
            .as_ref()
            .map(|belief| &belief.map)
            .unwrap_or(&empty_map);
        let correction = state
            .map_belief
            .as_ref()
            .filter(|_| self.settings.residual_correction)
            .and_then(|belief| belief.residual_correction.as_ref());
        let covariance_available = state.map_belief.as_ref().is_some_and(|belief| {
            belief
                .parameter_covariance
                .as_ref()
                .is_some_and(|covariance| {
                    covariance.nrows() == belief.map.planets.len() * 3
                        && covariance.ncols() == belief.map.planets.len() * 3
                })
        });
        // Long, narrow hit windows benefit from the denser proposal grid used in flex replay.
        let angle_step = usize::from(if flex_path {
            self.settings.angle_step_degrees.clamp(1, 4)
        } else {
            step.max(1)
        });
        let max_samples = if flex_path {
            self.settings.max_simulation_ticks.max(flex::HORIZON)
        } else {
            self.settings.max_simulation_ticks.max(2)
        };
        // Shots already flying are forecast to `max_samples`; new ones may not fly past these.
        let flight_limits = state
            .player_positions
            .keys()
            .filter(|&&id| !flex_path && id != own_id)
            .map(|&id| (id, state.flight_limit(&self.settings, id)))
            .collect::<BTreeMap<_, _>>();
        let flight_limit = flight_limits.values().copied().max().unwrap_or(max_samples);
        decision.flight_limit_ticks = Some(flight_limit);
        let players = state
            .player_positions
            .iter()
            .map(|(&id, position)| (id, Vec2::new(f64::from(position.x), f64::from(position.y))))
            .collect::<Vec<_>>();
        if let Some(paths) = flight_paths.as_deref_mut()
            && state.clock_ms.is_some()
        {
            paths.prepare_for(map, correction, self.world, &state.in_flight);
        }
        // Forecast our own projectiles to avoid firing again at a covered target.
        let mut kills = match state.clock_ms {
            Some(now_ms) if state.has_own_projectile() => {
                let own_shots = state.own_projectiles().cloned().collect::<Vec<_>>();
                match flight_paths.as_deref_mut() {
                    Some(paths) => predict_kills_cached(
                        map,
                        correction,
                        &own_shots,
                        &players,
                        now_ms,
                        state.step_rate(),
                        self.world,
                        |_| max_samples,
                        self.settings.target_radius,
                        paths,
                    ),
                    None => predict_kills(
                        map,
                        correction,
                        &own_shots,
                        &players,
                        now_ms,
                        state.step_rate(),
                        self.world,
                        max_samples,
                        self.settings.target_radius,
                    ),
                }
            }
            _ => Vec::new(),
        };
        if (self.settings.opponent_forecast || (geometry && rules.long_goodbye))
            && let Some(now_ms) = state.clock_ms
        {
            let started = std::time::Instant::now();
            let others = state
                .in_flight
                .iter()
                .filter(|shot| Some(shot.player_id) != state.own_id)
                .cloned()
                .collect::<Vec<_>>();
            let predicted = match flight_paths.as_deref_mut() {
                Some(paths) => predict_kills_cached(
                    map,
                    correction,
                    &others,
                    &players,
                    now_ms,
                    state.step_rate(),
                    self.world,
                    |_| max_samples,
                    self.settings.target_radius,
                    paths,
                ),
                None => predict_kills(
                    map,
                    correction,
                    &others,
                    &players,
                    now_ms,
                    state.step_rate(),
                    self.world,
                    max_samples,
                    self.settings.target_radius,
                ),
            };
            kills.extend_from_slice(&predicted);
            decision.opponent_forecast = Some(OpponentForecast {
                shots: others.len(),
                micros: started.elapsed().as_micros() as u64,
                kills: predicted,
                ..OpponentForecast::default()
            });
        }
        if let Some(now_ms) = state.clock_ms {
            decision.own_doom = Some(doom_probability(
                &kills,
                own_id,
                now_ms as f64 + THREAT_HORIZON_MS,
            ));
            decision.round_time_left_ms = state.round_time_left_ms(now_ms);
        }
        let score_ctx = ScoreContext::new(
            decision.own_doom,
            decision.round_time_left_ms,
            1000.0 / state.step_rate(),
        );
        let eligible_targets = players
            .iter()
            .copied()
            .filter(|&(id, _)| id != own_id && !own_hit_pending(&kills, own_id, id))
            .collect::<Vec<_>>();
        if eligible_targets.is_empty() {
            return decision.waiting(WaitReason::OwnHitPending);
        }
        let cached = experiment
            .filter(|experiment| experiment.reuse_paths)
            .map(|experiment| {
                experiment
                    .routes
                    .iter()
                    .filter(|route| route.origin == *start)
                    .map(|route| {
                        (
                            (route.hit.velocity, angle_key(route.hit.angle_degrees)),
                            &route.path,
                        )
                    })
                    .collect::<BTreeMap<_, _>>()
            });
        let simulate_with = |velocity: i32, angle: f64, roster: &[(u32, Vec2)], samples: usize| {
            let samples = samples.min(flight_limit);
            if let Some(path) = cached
                .as_ref()
                .and_then(|paths| paths.get(&(velocity, angle_key(angle))))
                && let Some(trajectory) = path.hit_trajectory(
                    start.clone(),
                    own_id,
                    roster,
                    self.settings.target_radius,
                    samples,
                )
            {
                if let Some(experiment) = experiment {
                    experiment.work.reused_paths.fetch_add(1, Relaxed);
                }
                return Some(trajectory);
            }
            if let Some(experiment) = experiment {
                experiment.work.exact_integrations.fetch_add(1, Relaxed);
            }
            let shot = ShotObservation {
                player_id: own_id,
                angle_degrees: angle,
                velocity: f64::from(velocity),
                points: vec![start.clone()],
            };
            simulate_corrected_targeting_shot(
                map,
                correction,
                &shot,
                self.world,
                samples,
                roster,
                self.settings.target_radius,
            )
            .ok()
        };
        let closest_passage = |points: &[Point]| {
            eligible_targets
                .iter()
                .map(|(_, target)| {
                    closest_path_passage(target, points, self.settings.target_radius)
                })
                .min_by(|left, right| left.0.total_cmp(&right.0))
                .unwrap()
        };
        let closest_distance = |points: &[Point]| {
            eligible_targets
                .iter()
                .map(|(_, target)| closest_segment_distance_sq(target, points))
                .min_by(f64::total_cmp)
                .unwrap()
                .sqrt()
        };
        let contact_for_points = |points: &[Point]| {
            let (_, passage) = closest_passage(points);
            map.planets
                .iter()
                .any(|planet| contact_before_target(planet, points, passage))
                || state
                    .map_belief
                    .as_ref()
                    .is_some_and(|belief| belief.contacts.any_before(points, passage))
        };
        let populate_coverage = |choice: &mut ShotChoice, points: &[Point]| {
            let cells = path_cells(points);
            let covered = cells.intersection(&state.covered_cells).count();
            choice.covered_fraction = if cells.is_empty() {
                1.0
            } else {
                covered as f64 / cells.len() as f64
            };
            choice.information_score = (cells.len() - covered) as f64;
        };
        let ms_per_tick = 1000.0 / state.step_rate();
        let round_time_left_ms = decision.round_time_left_ms;
        let flex_eligible = |points: &[Point], victim, wait_ticks| {
            let flight_ticks = points.len() - 1;
            let launch = state
                .clock_ms
                .map(|now| now as f64 + FIRE_LATENCY_MS + wait_ticks as f64 * ms_per_tick);
            let impact = launch.map(|launch| launch + flight_ticks as f64 * ms_per_tick);
            if let (Some(impact), Some(now), Some(remaining)) =
                (impact, state.clock_ms, round_time_left_ms)
                && impact >= now.saturating_add(remaining) as f64
            {
                return false;
            }
            if rules.overtake {
                if overtake_followup {
                    if !impact.is_some_and(|impact| {
                        kills.iter().any(|first| {
                            first.shooter == own_id
                                && first.victim != victim
                                && !crate::players::is_debris(first.angle_degrees, first.velocity)
                                && first.impact_ms > impact
                        })
                    }) {
                        return false;
                    }
                } else if flight_ticks as f64 * ms_per_tick < 1000.0 {
                    return false;
                }
            }
            if geometry
                && rules.long_goodbye
                && !launch.zip(impact).is_some_and(|(launch, impact)| {
                    kills.iter().any(|kill| {
                        kill.shooter != own_id
                            && kill.victim == own_id
                            && kill.impact_ms > launch
                            && kill.impact_ms < impact
                    })
                })
            {
                return false;
            }
            !geometry || rules.accepts_path(points, &state.player_positions[&victim], &map.planets)
        };
        let evaluate_with_limit = |velocity: i32, angle: f64, samples| -> Option<Evaluated> {
            if rules.fixed_speed && velocity != flex::FIXED_SPEED {
                return None;
            }
            let trajectory = simulate_with(velocity, angle, &players, samples)?;
            if let Termination::PlayerCollision(victim) = trajectory.termination
                && victim != own_id
                && own_hit_pending(&kills, own_id, victim)
            {
                return None;
            }
            let wait_ticks = state.wait_ticks(velocity);
            let predicted_hit = matches!(
                trajectory.termination,
                Termination::PlayerCollision(victim) if victim != own_id
                    && (!flex_path || flex_eligible(&trajectory.points, victim, wait_ticks))
            );
            let miss_distance = match trajectory.termination {
                Termination::PlayerCollision(id) if id == own_id => 1.0e9,
                Termination::PlayerCollision(id) => {
                    // Estimate the impact margin from the incoming direction, rather than
                    // treating every first entry into the player radius as equally central.
                    let target = &state.player_positions[&id];
                    let points = &trajectory.points;
                    let end = &points[points.len() - 1];
                    let previous = &points[points.len() - 2];
                    let dx = f64::from(end.x - previous.x);
                    let dy = f64::from(end.y - previous.y);
                    let length = dx.hypot(dy);
                    if length == 0.0 {
                        closest_distance(&trajectory.points)
                    } else {
                        let tx = f64::from(target.x - end.x);
                        let ty = f64::from(target.y - end.y);
                        (tx * dy - ty * dx).abs() / length
                    }
                }
                _ => closest_distance(&trajectory.points),
            };
            if let Termination::PlayerCollision(id) = trajectory.termination
                && flight_limits
                    .get(&id)
                    .is_some_and(|&limit| trajectory.points.len() > limit)
            {
                return None;
            }
            let choice = ShotChoice {
                velocity,
                angle_degrees: angle,
                miss_distance,
                // Populated lazily only for the chosen shot or fallback/probe pools.
                information_score: 0.0,
                uncertainty_available: covariance_available,
                covered_fraction: 0.0,
                contact_before_target: false,
                reason: ShotReason::Approach,
                predicted_hit,
                predicted_victim: match trajectory.termination {
                    Termination::PlayerCollision(id) if id != own_id => Some(id),
                    _ => None,
                },
                flight_ticks: trajectory.points.len(),
                wait_ticks,
                victim_doom: None,
                doomed_hits_skipped: 0,
                victim_energy: None,
                victim_bounty: None,
            };
            Some(Evaluated {
                choice,
                points: trajectory.points,
            })
        };
        let evaluate = |velocity, angle| evaluate_with_limit(velocity, angle, flight_limit);
        let evaluate_batch = |shots: Vec<(i32, i32)>| {
            let candidate =
                |(velocity, angle)| running().then(|| evaluate(velocity, f64::from(angle)));
            if self.pool.is_some() {
                // An indexed collect keeps the original order, including ties in ranking.
                shots
                    .into_par_iter()
                    .map(candidate)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .collect::<Option<Vec<_>>>()
            } else {
                shots.into_iter().map(candidate).collect::<Option<Vec<_>>>()
            }
            .map(|results| results.into_iter().flatten())
        };
        let impact_ms = |choice: &ShotChoice, now_ms: i64| {
            now_ms as f64
                + FIRE_LATENCY_MS
                + (choice.wait_ticks + choice.flight_ticks) as f64 * ms_per_tick
        };
        let race_safe = |choice: &ShotChoice| {
            choice.predicted_hit
                && state.clock_ms.is_none_or(|now| {
                    doom_probability(
                        &kills,
                        choice.predicted_victim.unwrap(),
                        impact_ms(choice, now),
                    ) < self.settings.doom_threshold
                })
        };
        let mut extra = Vec::new();
        if let Some(experiment) = experiment {
            let mut hints = experiment
                .routes
                .iter()
                .filter(|route| route.origin == *start)
                .map(|route| route.hit)
                .filter(|hit| {
                    (min_velocity..=max_velocity).contains(&hit.velocity)
                        && !state.is_known_shot(hit.velocity, hit.angle_degrees)
                        && hit.predicted_victim.is_some_and(|victim| {
                            !own_hit_pending(&kills, own_id, victim)
                                && state.clock_ms.is_none_or(|now| {
                                    let wait = state.wait_ticks(hit.velocity);
                                    let impact = now as f64
                                        + FIRE_LATENCY_MS
                                        + (wait + hit.flight_ticks) as f64 * ms_per_tick;
                                    doom_probability(&kills, victim, impact)
                                        < self.settings.doom_threshold
                                })
                        })
                })
                .collect::<Vec<_>>();
            hints.sort_by(|left, right| {
                let key = |hit: &ShotChoice| {
                    let wait = state.wait_ticks(hit.velocity);
                    self.settings.flight_cost_scale * (wait + hit.flight_ticks) as f64
                        + score_ctx.flight_and_speed_penalty(hit.velocity, hit.flight_ticks, wait)
                };
                key(left)
                    .total_cmp(&key(right))
                    .then_with(|| left.velocity.cmp(&right.velocity))
            });
            let mut seen = BTreeSet::new();
            for hint in hints
                .into_iter()
                .filter(|hit| seen.insert((hit.velocity, angle_key(hit.angle_degrees))))
                .take(12)
            {
                if !running() {
                    return decision.waiting(WaitReason::Cancelled);
                }
                if let Some(candidate) = evaluate(hint.velocity, hint.angle_degrees)
                    .filter(|evaluated| race_safe(&evaluated.choice))
                {
                    extra.push(candidate);
                }
            }
            experiment
                .work
                .safe_wave_candidates
                .store(extra.len(), Relaxed);
        }
        let add_extra = |ordinary: &[Evaluated]| {
            let mut pool = ordinary.to_vec();
            for candidate in &extra {
                if !ordinary.iter().any(|shot| {
                    shot.choice.velocity == candidate.choice.velocity
                        && angle_key(shot.choice.angle_degrees)
                            == angle_key(candidate.choice.angle_degrees)
                }) {
                    pool.push(candidate.clone());
                }
            }
            pool
        };
        let rerank_context = state.map_belief.as_ref().and_then(|belief| {
            Some(hit_model::Context {
                map,
                correction,
                world: self.world,
                own: own_id,
                launch: start,
                roster: &players,
                covered: &state.covered_cells,
                max_samples: flight_limit,
                target_radius: self.settings.target_radius,
                noise_scale: belief.residual_model?.scale,
                paths_fitted: belief.paths_fitted?,
            })
        });
        let rank_hits = |pool: &[Evaluated], decision: &mut Decision| -> Option<Evaluated> {
            let mut hits: Vec<(ShotChoice, &[Point])> = pool
                .iter()
                .filter(|candidate| candidate.choice.predicted_hit)
                .map(|candidate| (candidate.choice, candidate.points.as_slice()))
                .collect();
            if let Some(now_ms) = state.clock_ms {
                for (hit, _) in &mut hits {
                    let (victim, impact) = (hit.predicted_victim.unwrap(), impact_ms(hit, now_ms));
                    hit.victim_energy = victim_energy_at(state, &kills, victim, impact);
                    if let Some(forecast) = &mut decision.opponent_forecast
                        && hit.victim_energy != state.player_energy(victim, impact as i64)
                    {
                        forecast.energy_gains += 1;
                    }
                    hit.victim_doom = Some(doom_probability(&kills, victim, impact));
                }
            }
            for (hit, _) in &mut hits {
                hit.victim_bounty = state.impact_bounty(
                    hit.predicted_victim.unwrap(),
                    hit,
                    state.clock_ms.unwrap_or_default(),
                );
            }
            decision.candidates = pool.len();
            decision.hits = hits.len();
            let (mut live, mut doomed): (Vec<_>, Vec<_>) = if state.clock_ms.is_some() {
                hits.into_iter().partition(|(hit, _)| {
                    hit.victim_doom.unwrap_or(0.0) < self.settings.doom_threshold
                })
            } else {
                (hits, Vec::new())
            };
            let skipped = doomed.len();
            live.sort_by(|left, right| {
                compare_hit_quality_with_context(&left.0, &right.0, &self.settings, score_ctx)
            });
            doomed.sort_by(|left, right| {
                compare_hit_quality_with_context(&left.0, &right.0, &self.settings, score_ctx)
            });
            let mut probabilities = Vec::new();
            if self.ranker == Ranker::Model && !live.is_empty() {
                let (mut rerank, scored) = match &rerank_context {
                    Some(context) => hit_model::HitModel::frozen().rerank_with_points(
                        &mut live,
                        context,
                        self.pool.is_some(),
                        |hit| time_and_reward_score_with_context(hit, &self.settings, score_ctx),
                    ),
                    None => (hit_model::Rerank::unavailable(), Vec::new()),
                };
                rerank.chosen_probability = scored.first().copied();
                decision.rerank = Some(rerank);
                probabilities = scored;
            }
            if let (Some(now_ms), false) = (state.clock_ms, live.is_empty() && doomed.is_empty()) {
                decision.top_hits = live
                    .iter()
                    .zip(
                        probabilities
                            .iter()
                            .copied()
                            .map(Some)
                            .chain(std::iter::repeat(None)),
                    )
                    .chain(doomed.iter().map(|entry| (entry, None)))
                    .take(self.recorded_hits)
                    .map(|((hit, _), probability)| {
                        let victim = hit.predicted_victim.unwrap();
                        let impact = impact_ms(hit, now_ms);
                        HitSummary {
                            model_probability: probability,
                            ..hit_summary_with_context(
                                hit,
                                victim,
                                &self.settings,
                                score_ctx,
                                &kills,
                                Some(impact),
                            )
                        }
                    })
                    .collect();
                if let Some(forecast) = &mut decision.opponent_forecast {
                    forecast.doomed_skips += skipped;
                }
                if live.is_empty() {
                    // Every predicted hit is doomed: wait for the targets to respawn rather than
                    // spend the energy on a shot that lands on nobody (P24: doomed hits fired
                    // anyway were all wasted in replays, 17 of 17).
                    decision.wait_reason = Some(WaitReason::AllHitsDoomed);
                    return None;
                }
                for (hit, _) in &mut live {
                    hit.doomed_hits_skipped = skipped;
                }
            }
            live.first().map(|&(choice, points)| Evaluated {
                choice,
                points: points.to_vec(),
            })
        };
        let angles = (-180..180).step_by(angle_step).collect::<Vec<_>>();
        let coarse: Vec<_> = (min_velocity..=max_velocity)
            .flat_map(|velocity| angles.iter().map(move |&angle| (velocity, angle)))
            .collect();
        let is_known = |(velocity, angle)| state.is_known_shot(velocity, f64::from(angle));
        // Simulate a refined control with the current roster; keep it only if it still hits
        // `victim` (near the measured tick for a retry) and the victim is not doomed first.
        let check_refined = |velocity, angle, victim, observed_tick: Option<f64>| {
            let mut evaluated = evaluate(velocity, angle)?;
            let refined = &mut evaluated.choice;
            if !refined.predicted_hit
                || refined.predicted_victim != Some(victim)
                || observed_tick
                    .is_some_and(|tick| ((refined.flight_ticks - 1) as f64 - tick).abs() > 4.0)
            {
                return None;
            }
            refined.victim_bounty =
                state.impact_bounty(victim, refined, state.clock_ms.unwrap_or_default());
            if let Some(impact) = state.clock_ms.map(|now| impact_ms(refined, now)) {
                refined.victim_doom = Some(doom_probability(&kills, victim, impact));
                refined.victim_energy =
                    victim_energy_at(state, &kills, victim, impact - ms_per_tick);
            }
            if refined
                .victim_doom
                .is_some_and(|doom| doom >= self.settings.doom_threshold)
            {
                return None;
            }
            refined.reason = ShotReason::Hit;
            refined.contact_before_target = contact_for_points(&evaluated.points);
            populate_coverage(refined, &evaluated.points);
            Some(evaluated)
        };
        // P8: centre the chosen hit on its victim as the fallback refinement does.
        let centre_hit = |evaluated: Evaluated, decision: &mut Decision| -> Evaluated {
            let hit = evaluated.choice;
            if !self.settings.centre_hits || hit.velocity < fractional::MIN_SPEED {
                return evaluated;
            }
            let victim = hit.predicted_victim.unwrap();
            let Some(&target) = eligible_targets.iter().find(|(id, _)| *id == victim) else {
                return evaluated;
            };
            let started = std::time::Instant::now();
            let centred = fractional::centered_angle(
                hit.angle_degrees,
                own_id,
                &[target],
                hit.flight_ticks + 2,
                |angle, samples| {
                    running()
                        .then(|| simulate_with(hit.velocity, angle, &[], samples))
                        .flatten()
                },
            )
            .map(|(angle, _)| angle);
            let refined = centred
                .filter(|&angle| running() && !state.is_known_shot(hit.velocity, angle))
                .and_then(|angle| check_refined(hit.velocity, angle, victim, None));
            decision.centring = Some(HitCentring {
                from_angle_degrees: hit.angle_degrees,
                to_angle_degrees: centred,
                angle_change_degrees: centred.map(|angle| match angle - hit.angle_degrees {
                    change if change > 180.0 => change - 360.0,
                    change if change < -180.0 => change + 360.0,
                    change => change,
                }),
                kept: refined.is_some(),
                elapsed_us: started.elapsed().as_micros() as u64,
            });
            match refined {
                Some(mut refined) => {
                    refined.choice.doomed_hits_skipped = hit.doomed_hits_skipped;
                    refined
                }
                None => evaluated,
            }
        };
        let finish_hit = |mut decision: Decision, mut evaluated: Evaluated| {
            populate_coverage(&mut evaluated.choice, &evaluated.points);
            let hit = evaluated.choice;
            if self.settings.experiment_fog_wait
                && let Some(fog) = state.map_belief.as_ref().and_then(|b| b.fog.as_ref())
            {
                let risk: f64 = evaluated
                    .points
                    .iter()
                    .map(|p| fog.risk_at(Vec2::new(p.x.into(), p.y.into())))
                    .sum();
                if risk >= 8. {
                    return decision.waiting(WaitReason::NoCandidate);
                }
            }
            if budget.is_none() && !self.settings.experiment_short_angles {
                return decision.firing(hit);
            }
            if hit.angle_degrees.fract() == 0.0 {
                return decision.firing(hit);
            }

            let wire_len = |angle| ClientCommand::SetAngle { angle }.wire_line().unwrap().len();
            let original_bytes = wire_len(hit.angle_degrees);
            let victim = hit.predicted_victim.unwrap();
            // Normalize negative zero so it costs the same as positive zero on the wire.
            let rounded = |scale: f64| {
                let scaled = hit.angle_degrees * scale;
                let nearest = scaled.round();
                let other = scaled.floor() + scaled.ceil() - nearest;
                [nearest / scale + 0.0, other / scale + 0.0]
            };
            let [whole, other_whole] = rounded(1.0);
            let [tenth, other_tenth] = rounded(10.0);
            let verify_angles = |angles: &[f64]| {
                angles.iter().enumerate().find_map(|(i, &angle)| {
                    if !running()
                        || angles[..i].contains(&angle)
                        || wire_len(angle) >= original_bytes
                        || state.is_known_shot(hit.velocity, angle)
                    {
                        return None;
                    }
                    check_refined(hit.velocity, angle, victim, None)
                        .filter(|refined| refined.choice.flight_ticks <= hit.flight_ticks)
                        .map(|refined| ShotChoice {
                            doomed_hits_skipped: hit.doomed_hits_skipped,
                            ..refined.choice
                        })
                })
            };
            if let Some(budget) = budget {
                let credit = budget.credit_at(Instant::now());
                if credit < HIT_RESERVE {
                    decision.budget_angles.tenth = verify_angles(&[tenth, other_tenth]);
                }
                if credit < PREFER_TENTHS_LEVEL {
                    decision.budget_angles.whole = verify_angles(&[whole, other_whole]);
                }
                decision.firing(hit)
            } else {
                decision.firing(verify_angles(&[whole, tenth]).unwrap_or(hit))
            }
        };
        let screen_after = if self.settings.experiment_widen || self.sparse_screen {
            0
        } else {
            16
        };
        if self.reaim_search != ReaimSearch::Full && !flex_path {
            const MAX_FLIGHT: usize = 45;
            let origin = Vec2::new(f64::from(start.x), f64::from(start.y));
            let mut short_hits = Vec::new();
            for &(victim, target) in &eligible_targets {
                let dx = target.x - origin.x;
                let dy = target.y - origin.y;
                let distance = dx.hypot(dy);
                let bearing = fractional::wire_angle((-dy).atan2(dx).to_degrees());
                for speed in [6, 10, 15, 20, 25] {
                    if !running() {
                        return decision.waiting(WaitReason::Cancelled);
                    }
                    if speed < min_velocity
                        || speed > max_velocity
                        || state.wait_ticks(speed) > 0
                        || distance > f64::from(speed) * MAX_FLIGHT as f64
                    {
                        continue;
                    }
                    let hit_at = |angle| {
                        if !running() || state.is_known_shot(speed, angle) {
                            return None;
                        }
                        evaluate_with_limit(speed, angle, MAX_FLIGHT).filter(|evaluated| {
                            evaluated.choice.predicted_victim == Some(victim)
                                && evaluated.choice.flight_ticks <= MAX_FLIGHT
                        })
                    };
                    let hit = hit_at(bearing).or_else(|| {
                        if self.reaim_search != ReaimSearch::Bracket || distance == 0.0 {
                            return None;
                        }
                        let forward = Vec2::new(dx / distance, dy / distance);
                        let angle =
                            fractional::bracket_bearing(bearing, target, forward, |angle| {
                                running()
                                    .then(|| simulate_with(speed, angle, &[], MAX_FLIGHT))
                                    .flatten()
                            })?;
                        hit_at(angle)
                    });
                    short_hits.extend(hit);
                }
            }
            if !short_hits.is_empty() {
                let mut short = decision.clone();
                if let Some(mut hit) = rank_hits(&short_hits, &mut short) {
                    if !running() {
                        return decision.waiting(WaitReason::Cancelled);
                    }
                    hit.choice.contact_before_target = contact_for_points(&hit.points);
                    hit.choice.reason = ShotReason::Hit;
                    let hit = centre_hit(hit, &mut short);
                    return finish_hit(short, hit);
                }
            }
        }
        if !flex_path
            && !map.planets.is_empty()
            && state
                .map_belief
                .as_ref()
                .and_then(|belief| belief.paths_fitted)
                .is_some_and(|paths| paths >= screen_after)
        {
            let targets = eligible_targets
                .iter()
                .map(|&(id, position)| {
                    let bounty = f64::from(state.player_bounty(id).unwrap_or(0));
                    (
                        position,
                        HIT_TICKS_PER_EFOLD * (self.settings.bounty_value * bounty).ln_1p(),
                    )
                })
                .collect::<Vec<_>>();
            let screen = screen::Screen::new(
                Vec2::new(f64::from(start.x), f64::from(start.y)),
                &targets,
                map,
                correction,
                self.world,
                self.settings.target_radius,
                flight_limit - 1,
                state.energy_outlook,
                self.settings.flight_cost_scale,
                self.settings.velocity_cost_ticks,
            );
            let thin =
                !extra.is_empty() && experiment.is_some_and(|experiment| experiment.thin_screen);
            let half;
            let (screen_coarse, screen_step) = if thin {
                // Thin only the approximate mature screen. The exact fallback keeps its grid.
                if let Some(experiment) = experiment {
                    experiment.work.thinned_screen.store(true, Relaxed);
                }
                half = coarse
                    .iter()
                    .copied()
                    .filter(|&(_, angle)| (angle + 180) % (2 * angle_step as i32) == 0)
                    .collect::<Vec<_>>();
                (half.as_slice(), 2 * angle_step as i32)
            } else {
                (coarse.as_slice(), angle_step as i32)
            };
            let screen_batch = |shots: &[ShotControl]| {
                if let Some(experiment) = experiment {
                    experiment
                        .work
                        .screened_controls
                        .fetch_add(shots.len(), Relaxed);
                }
                let assess = |&shot| (shot, screen.passage(shot, running));
                if self.pool.is_some() {
                    shots.par_iter().map(assess).collect::<Vec<_>>()
                } else {
                    shots.iter().map(assess).collect()
                }
            };
            let mut screened = screen_batch(screen_coarse);
            if !running() {
                return decision.waiting(WaitReason::Cancelled);
            }
            let neighbors = refinement_controls(
                screened.iter().map(|(shot, passage)| (*shot, passage.miss)),
                is_known,
                screen_step,
            );
            screened.extend(screen_batch(&neighbors));
            if !running() {
                return decision.waiting(WaitReason::Cancelled);
            }
            screened.retain(|(shot, _)| !is_known(*shot));
            screened.sort_by(|(shot_a, a), (shot_b, b)| {
                let qa = a.quality + score_ctx.excess_speed_cost(shot_a.0);
                let qb = b.quality + score_ctx.excess_speed_cost(shot_b.0);
                qa.total_cmp(&qb).then_with(|| shot_a.0.cmp(&shot_b.0))
            });
            let ranked = screened
                .into_iter()
                .map(|(shot, _)| shot)
                .take(32)
                .collect::<Vec<_>>();
            let mut checked = Vec::new();
            let first = if self.settings.experiment_widen && angle_step == 1 {
                ranked.len()
            } else {
                ranked.len().min(8)
            };
            for (batch_idx, batch) in [&ranked[..first], &ranked[first..]].into_iter().enumerate() {
                if batch.is_empty() {
                    continue;
                }
                let Some(results) = evaluate_batch(batch.to_vec()) else {
                    return decision.waiting(WaitReason::Cancelled);
                };
                checked.extend(results);
                let mut shortlisted = decision.clone();
                let combined;
                let pool = if extra.is_empty() {
                    checked.as_slice()
                } else {
                    let is_last_batch = batch_idx == 1 || ranked[first..].is_empty();
                    if !is_last_batch
                        && !checked.iter().any(|evaluated| race_safe(&evaluated.choice))
                    {
                        continue;
                    }
                    combined = add_extra(&checked);
                    combined.as_slice()
                };
                if let Some(mut hit) = rank_hits(pool, &mut shortlisted) {
                    hit.choice.contact_before_target = contact_for_points(&hit.points);
                    if !running() {
                        return decision.waiting(WaitReason::Cancelled);
                    }
                    hit.choice.reason = ShotReason::Hit;
                    let hit = centre_hit(hit, &mut shortlisted);
                    return finish_hit(shortlisted, hit);
                }
            }
            if !extra.is_empty() {
                let mut shortlisted = decision.clone();
                let combined = add_extra(&checked);
                if let Some(mut hit) = rank_hits(&combined, &mut shortlisted) {
                    hit.choice.contact_before_target = contact_for_points(&hit.points);
                    if !running() {
                        return decision.waiting(WaitReason::Cancelled);
                    }
                    hit.choice.reason = ShotReason::Hit;
                    let hit = centre_hit(hit, &mut shortlisted);
                    return finish_hit(shortlisted, hit);
                }
            }
        }
        let Some(coarse) = evaluate_batch(coarse) else {
            return decision.waiting(WaitReason::Cancelled);
        };
        let mut candidates = coarse.collect::<Vec<_>>();
        let refinement = refinement_controls(
            candidates.iter().map(|shot| {
                (
                    (shot.choice.velocity, shot.choice.angle_degrees as i32),
                    shot.choice.miss_distance,
                )
            }),
            is_known,
            angle_step as i32,
        );
        let Some(refinement) = evaluate_batch(refinement) else {
            return decision.waiting(WaitReason::Cancelled);
        };
        candidates.extend(refinement);
        if !extra.is_empty() {
            candidates = add_extra(&candidates);
        }
        if candidates.is_empty() {
            return decision.waiting(WaitReason::NoCandidate);
        }

        // Deliberately repeating an already-observed shot supplies no new field information,
        // so rank only candidates with unknown outcomes when any exist. If every legal
        // candidate is known, fall back to the full pool rather than skipping the shot.
        let mut pool = candidates;
        if pool.iter().any(|candidate| {
            !state.is_known_shot(candidate.choice.velocity, candidate.choice.angle_degrees)
        }) {
            pool.retain(|candidate| {
                !state.is_known_shot(candidate.choice.velocity, candidate.choice.angle_degrees)
            });
        }

        if let Some(mut best_hit) = rank_hits(&pool, &mut decision) {
            best_hit.choice.contact_before_target = contact_for_points(&best_hit.points);
            best_hit.choice.reason = ShotReason::Hit;
            let best_hit = centre_hit(best_hit, &mut decision);
            return finish_hit(decision, best_hit);
        }
        if decision.wait_reason.is_some() {
            return decision;
        }

        if flex_path {
            return decision.waiting(WaitReason::FlexRestriction);
        }

        let need_probes = self.settings.information_threshold.is_finite();
        let mut coverage_populated = false;
        let populate_pool_coverage = |pool: &mut [Evaluated]| {
            if self.pool.is_some() {
                pool.par_iter_mut().for_each(|evaluated| {
                    populate_coverage(&mut evaluated.choice, &evaluated.points)
                });
            } else {
                for evaluated in pool {
                    populate_coverage(&mut evaluated.choice, &evaluated.points);
                }
            }
        };

        // Score first and only check the candidates that could win. Reverse the input to
        // preserve max_by's last-wins tie order for information shots.
        if need_probes {
            populate_pool_coverage(&mut pool);
            coverage_populated = true;
            let mut probes: Vec<_> = pool
                .iter()
                .rev()
                .filter(|candidate| {
                    candidate.choice.miss_distance < 1.0e9
                        && candidate.choice.information_score >= self.settings.information_threshold
                })
                .collect();
            probes.sort_by(|left, right| {
                (right.choice.information_score / f64::from(right.choice.velocity))
                    .total_cmp(&(left.choice.information_score / f64::from(left.choice.velocity)))
            });
            for probe in probes {
                if !running() {
                    return decision.waiting(WaitReason::Cancelled);
                }
                if !contact_for_points(&probe.points) {
                    let mut choice = probe.choice;
                    choice.reason = ShotReason::Information;
                    return decision.firing(choice);
                }
            }
        }

        // A cheap shot without a predicted hit rarely hits. Save energy until a hit is
        // predicted or there is enough energy for a fallback approach.
        if energy < APPROACH_MIN_ENERGY {
            return decision.waiting(WaitReason::LowEnergy);
        }
        if !coverage_populated {
            populate_pool_coverage(&mut pool);
        }
        pool.sort_by(|left, right| {
            (left.choice.miss_distance
                + self.settings.coverage_penalty * left.choice.covered_fraction)
                .total_cmp(
                    &(right.choice.miss_distance
                        + self.settings.coverage_penalty * right.choice.covered_fraction),
                )
                .then_with(|| left.choice.velocity.cmp(&right.choice.velocity))
        });
        let mut fallback = None;
        for shot in &pool {
            if !running() {
                return decision.waiting(WaitReason::Cancelled);
            }
            if !contact_for_points(&shot.points) {
                fallback = Some(shot.choice);
                break;
            }
        }
        let Some(seed) = fallback.or_else(|| {
            pool.first().map(|shot| ShotChoice {
                contact_before_target: true,
                ..shot.choice
            })
        }) else {
            return decision.waiting(WaitReason::NoCandidate);
        };

        let mut confirm = |velocity, angle, victim, observed_tick: Option<f64>| {
            if !running() || state.is_known_shot(velocity, angle) {
                return None;
            }
            decision.candidates += 1;
            let refined = check_refined(velocity, angle, victim, observed_tick)?;
            decision.hits += 1;
            decision.top_hits.push(hit_summary(
                &refined.choice,
                victim,
                &self.settings,
                &kills,
                state.clock_ms.map(|now| impact_ms(&refined.choice, now)),
            ));
            Some(refined)
        };
        if seed.velocity >= fractional::MIN_SPEED
            && seed.miss_distance <= fractional::MAX_APPROACH_DISTANCE
            && let Some((angle, victim)) = fractional::centered_angle(
                seed.angle_degrees,
                own_id,
                &eligible_targets,
                flight_limit,
                |angle, samples| {
                    running()
                        .then(|| simulate_with(seed.velocity, angle, &[], samples))
                        .flatten()
                },
            )
            && let Some(refined) = confirm(seed.velocity, angle, victim, None)
        {
            return finish_hit(decision, refined);
        }
        if let Some(now_ms) = state.clock_ms
            && let Some(miss) = state.recent_own_paths.recent_miss(
                now_ms,
                max_velocity,
                own_id,
                &eligible_targets,
                self.settings.target_radius,
            )
            && let Some(angle) = miss.corrected_angle(|angle, samples| {
                running()
                    .then(|| simulate_with(miss.velocity, angle, &[], samples))
                    .flatten()
            })
            && let Some(refined) = confirm(miss.velocity, angle, miss.victim, Some(miss.tick))
        {
            decision.observed_retry = Some(ObservedRetry {
                original_angle_degrees: miss.angle,
                finished_ms: miss.finished_ms,
                passage_tick: miss.tick,
            });
            return finish_hit(decision, refined);
        }
        if !running() {
            return decision.waiting(WaitReason::Cancelled);
        }
        decision.firing(seed)
    }
}

#[derive(Clone)]
struct Evaluated {
    choice: ShotChoice,
    points: Vec<Point>,
}

type ShotControl = (i32, i32);

fn refinement_controls(
    coarse: impl Iterator<Item = (ShotControl, f64)>,
    is_known: impl Fn(ShotControl) -> bool,
    angle_step: i32,
) -> Vec<ShotControl> {
    let mut seeds = coarse.collect::<Vec<_>>();
    let mut sampled = seeds.iter().map(|(shot, _)| *shot).collect::<BTreeSet<_>>();
    if seeds.iter().any(|(shot, _)| !is_known(*shot)) {
        seeds.retain(|(shot, _)| !is_known(*shot));
    }
    seeds.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut seed_counts = BTreeMap::new();
    let mut refinement = Vec::new();
    for ((speed, angle), _) in seeds
        .into_iter()
        .filter(|((_, angle), _)| {
            let count = seed_counts.entry(*angle).or_insert(0);
            *count += 1;
            *count <= 2
        })
        .take(12)
    {
        for angle in angle - angle_step + 1..angle + angle_step {
            let shot = (speed, (angle + 180).rem_euclid(360) - 180);
            if sampled.insert(shot) {
                refinement.push(shot);
            }
        }
    }
    refinement
}

/// Distance and fractional segment index at the closest target passage.
fn closest_path_passage(target: &Vec2, points: &[Point], target_radius: f64) -> (f64, f64) {
    let (distance, index, fraction) = closest_segment_passage(target, points);
    (
        distance,
        first_circle_entry(target, target_radius, points).unwrap_or(index as f64 + fraction),
    )
}

fn closest_segment_passage(target: &Vec2, points: &[Point]) -> (f64, usize, f64) {
    let mut best_dist_sq = f64::INFINITY;
    let mut best_index = 0;
    let mut best_fraction = 0.0;
    for (index, segment) in points.windows(2).enumerate() {
        let sx = f64::from(segment[0].x);
        let sy = f64::from(segment[0].y);
        let dx = f64::from(segment[1].x) - sx;
        let dy = f64::from(segment[1].y) - sy;
        let len_sq = dx * dx + dy * dy;
        let ox = target.x - sx;
        let oy = target.y - sy;
        let fraction = if len_sq == 0.0 {
            0.0
        } else {
            ((ox * dx + oy * dy) / len_sq).clamp(0.0, 1.0)
        };
        let rx = ox - fraction * dx;
        let ry = oy - fraction * dy;
        let dist_sq = rx * rx + ry * ry;
        if dist_sq < best_dist_sq {
            best_dist_sq = dist_sq;
            best_index = index;
            best_fraction = fraction;
        }
    }
    (best_dist_sq.sqrt(), best_index, best_fraction)
}

fn closest_segment_distance_sq(target: &Vec2, points: &[Point]) -> f64 {
    let mut best_dist_sq = f64::INFINITY;
    for segment in points.windows(2) {
        let sx = f64::from(segment[0].x);
        let sy = f64::from(segment[0].y);
        let dx = f64::from(segment[1].x) - sx;
        let dy = f64::from(segment[1].y) - sy;
        let len_sq = dx * dx + dy * dy;
        let ox = target.x - sx;
        let oy = target.y - sy;
        let fraction = if len_sq == 0.0 {
            0.0
        } else {
            ((ox * dx + oy * dy) / len_sq).clamp(0.0, 1.0)
        };
        let rx = ox - fraction * dx;
        let ry = oy - fraction * dy;
        let dist_sq = rx * rx + ry * ry;
        if dist_sq < best_dist_sq {
            best_dist_sq = dist_sq;
        }
    }
    best_dist_sq
}

fn first_circle_entry(center: &Vec2, radius: f64, points: &[Point]) -> Option<f64> {
    points.windows(2).enumerate().find_map(|(index, segment)| {
        let x = f64::from(segment[0].x) - center.x;
        let y = f64::from(segment[0].y) - center.y;
        let dx = f64::from(segment[1].x) - f64::from(segment[0].x);
        let dy = f64::from(segment[1].y) - f64::from(segment[0].y);
        let c = x * x + y * y - radius * radius;
        if c <= 0.0 {
            return Some(index as f64);
        }
        let a = dx * dx + dy * dy;
        let b = x * dx + y * dy;
        let discriminant = b * b - a * c;
        if a == 0.0 || discriminant < 0.0 {
            return None;
        }
        let fraction = (-b - discriminant.sqrt()) / a;
        (0.0..=1.0)
            .contains(&fraction)
            .then_some(index as f64 + fraction)
    })
}

fn contact_before_target(planet: &crate::protocol::Planet, points: &[Point], passage: f64) -> bool {
    first_circle_entry(&Vec2::new(planet.x, planet.y), planet.radius, points)
        .is_some_and(|entry| entry < passage)
}

/// Live decision context modulating energy conservation, long-flight eviction hazard,
/// and round-end deadline preference during hit ranking.
#[derive(Clone, Copy, Debug)]
struct ScoreContext {
    conserve_energy: bool,
    round_time_left_ms: Option<i64>,
    ms_per_tick: f64,
}

impl Default for ScoreContext {
    fn default() -> Self {
        Self {
            conserve_energy: true,
            round_time_left_ms: None,
            ms_per_tick: 1000.0 / DEFAULT_STEP_RATE,
        }
    }
}

impl ScoreContext {
    fn new(own_doom: Option<f64>, round_time_left_ms: Option<i64>, ms_per_tick: f64) -> Self {
        let doomed_soon = own_doom.is_some_and(|doom| doom >= OWN_DOOM_SPEND_THRESHOLD);
        let round_ending =
            round_time_left_ms.is_some_and(|rem| rem > 0 && rem <= ROUND_END_SPEND_MS);
        Self {
            conserve_energy: !doomed_soon && !round_ending,
            round_time_left_ms,
            ms_per_tick,
        }
    }

    fn excess_speed_cost(self, velocity: i32) -> f64 {
        if !self.conserve_energy {
            return 0.0;
        }
        EXCESS_SPEED_TICKS * f64::from((velocity - EXCESS_SPEED_THRESHOLD).max(0))
    }

    fn flight_and_speed_penalty(
        self,
        velocity: i32,
        flight_ticks: usize,
        wait_ticks: usize,
    ) -> f64 {
        let excess_speed = self.excess_speed_cost(velocity);
        let slot_hazard =
            SLOT_HAZARD_SLOPE * flight_ticks.saturating_sub(SLOT_HAZARD_START_TICKS) as f64;
        let round_end = match self.round_time_left_ms {
            Some(rem) if rem > 0 => {
                let arrival_ms =
                    FIRE_LATENCY_MS + (wait_ticks + flight_ticks) as f64 * self.ms_per_tick;
                if arrival_ms > rem as f64 + ROUND_END_GRACE_MS {
                    ROUND_END_OVERSHOOT_TICKS
                } else {
                    0.0
                }
            }
            _ => 0.0,
        };
        excess_speed + slot_hazard + round_end
    }
}

/// Hit ranking score, lower is better. Map error grows along the path, so shorter flights hit
/// far more often than central but long ones (capture 55: 5 of 7 under 30 ticks, 1 of 32 over
/// 100): flight time, with the impact offset as a small penalty. The score reads as
/// -HIT_TICKS_PER_EFOLD * ln(hit chance), so a kill worth (1 + energy_value * gain) kills (the
/// killer gains half the victim's energy) earns HIT_TICKS_PER_EFOLD * ln(that), as does a
/// kill worth (1 + bounty_value * bounty) points. Flight time and launch energy each have a
/// separate weight, leaving the impact and reward terms in the same units.
fn hit_score(choice: &ShotChoice, settings: &TargetingSettings) -> f64 {
    hit_score_with_context(choice, settings, ScoreContext::default())
}

fn hit_score_with_context(
    choice: &ShotChoice,
    settings: &TargetingSettings,
    context: ScoreContext,
) -> f64 {
    MISS_DISTANCE_TICKS * choice.miss_distance
        + settings.velocity_cost_ticks * f64::from(choice.velocity)
        + time_and_reward_score_with_context(choice, settings, context)
}

/// The flight and wait time costs and kill-value terms of the ranking scores; `hit_score` adds
/// the impact offset and launch energy, the hit model rerank its probability instead.
fn time_and_reward_score_with_context(
    choice: &ShotChoice,
    settings: &TargetingSettings,
    context: ScoreContext,
) -> f64 {
    let gain = choice.victim_energy.unwrap_or(SPAWN_ENERGY) / 2.0;
    let bounty = f64::from(choice.victim_bounty.unwrap_or(0));
    settings.flight_cost_scale * (choice.wait_ticks + choice.flight_ticks) as f64
        + context.flight_and_speed_penalty(choice.velocity, choice.flight_ticks, choice.wait_ticks)
        - HIT_TICKS_PER_EFOLD
            * ((settings.energy_value * gain).ln_1p() + (settings.bounty_value * bounty).ln_1p())
}

/// The inferred energy of `victim` at `impact_ms`, plus half the energy of each player whose
/// first predicted death before then is by the victim's own in-flight shot (the killer's gain;
/// a player already killed by someone else, or killed twice, pays once at most). Only other
/// players' shots can be the victim's, so with own-only forecasts this is the plain ledger.
fn victim_energy_at(
    state: &BotState,
    kills: &[PredictedKill],
    victim: u32,
    impact_ms: f64,
) -> Option<f64> {
    let energy = state.player_energy(victim, impact_ms as i64)?;
    let mut first_deaths = BTreeMap::<u32, &PredictedKill>::new();
    for kill in kills.iter().filter(|kill| kill.impact_ms < impact_ms) {
        first_deaths
            .entry(kill.victim)
            .and_modify(|first| {
                if kill.impact_ms < first.impact_ms {
                    *first = kill;
                }
            })
            .or_insert(kill);
    }
    let gain = first_deaths
        .values()
        .filter(|kill| kill.shooter == victim && kill.victim != victim)
        .filter_map(|kill| state.player_energy(kill.victim, kill.impact_ms as i64))
        .map(|energy| energy / 2.0)
        .sum::<f64>();
    Some((energy + gain).min(crate::players::ENERGY_LIMIT.max(energy)))
}

/// Rank by `hit_score`, using lower launch energy to break ties.
fn compare_hit_quality(
    left: &ShotChoice,
    right: &ShotChoice,
    settings: &TargetingSettings,
) -> Ordering {
    compare_hit_quality_with_context(left, right, settings, ScoreContext::default())
}

fn compare_hit_quality_with_context(
    left: &ShotChoice,
    right: &ShotChoice,
    settings: &TargetingSettings,
    context: ScoreContext,
) -> Ordering {
    hit_score_with_context(left, settings, context)
        .total_cmp(&hit_score_with_context(right, settings, context))
        .then_with(|| left.velocity.cmp(&right.velocity))
}

fn hit_summary(
    hit: &ShotChoice,
    victim: u32,
    settings: &TargetingSettings,
    kills: &[PredictedKill],
    deadline: Option<f64>,
) -> HitSummary {
    hit_summary_with_context(
        hit,
        victim,
        settings,
        ScoreContext::default(),
        kills,
        deadline,
    )
}

fn hit_summary_with_context(
    hit: &ShotChoice,
    victim: u32,
    settings: &TargetingSettings,
    context: ScoreContext,
    kills: &[PredictedKill],
    deadline: Option<f64>,
) -> HitSummary {
    HitSummary {
        velocity: hit.velocity,
        angle_degrees: hit.angle_degrees,
        victim,
        flight_ticks: hit.flight_ticks,
        wait_ticks: hit.wait_ticks,
        miss_distance: hit.miss_distance,
        score: hit_score_with_context(hit, settings, context),
        victim_doom: hit.victim_doom,
        victim_energy: hit.victim_energy,
        victim_bounty: hit.victim_bounty,
        doomed_by: kills
            .iter()
            .filter(|kill| kill.victim == victim && deadline.is_some_and(|at| kill.impact_ms < at))
            .copied()
            .collect(),
        model_probability: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_fallback_hits_a_target_between_integer_angles() {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        let angle = 0.5f64.to_radians();
        state.set_player_position(
            2,
            Point {
                x: (100.0 + 1200.0 * angle.cos()) as f32,
                y: (100.0 - 1200.0 * angle.sin()) as f32,
            },
        );

        let shot = TargetingPolicy::default().choose(&state, 16.0).unwrap();
        assert_eq!(shot.reason, ShotReason::Hit);
        assert_eq!(shot.predicted_victim, Some(2));
        assert!((shot.angle_degrees - 0.5).abs() < 0.002, "{shot:?}");
    }

    /// Own player at (100, 100) and players `(id, degrees, distance)` along straight lines
    /// (empty map).
    fn straight_line_state(players: &[(u32, f64, f64)]) -> BotState {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        for &(id, degrees, distance) in players {
            let angle = degrees.to_radians();
            state.set_player_position(
                id,
                Point {
                    x: (100.0 + distance * angle.cos()) as f32,
                    y: (100.0 - distance * angle.sin()) as f32,
                },
            );
        }
        state
    }

    #[test]
    fn fog_experiment_waits_on_exposed_hits_but_allows_short_ones() {
        use crate::estimator::{FogModel, unseen_fog};
        let trial = TargetingPolicy::new(TargetingSettings {
            experiment_fog_wait: true,
            ..Default::default()
        });
        let mut b = MapBelief::new(PlanetMap { planets: vec![] }, None);
        b.set_fog(unseen_fog(&[], &[], FogModel::DEFAULT), 0);
        for (distance, expected) in [(50., true), (1200., false)] {
            let mut state = straight_line_state(&[(2, 0., distance)]);
            assert!(trial.choose(&state, 10.).is_some());
            state.set_map_belief(Some(b.clone()));
            assert!(
                TargetingPolicy::default()
                    .choose(&state, 10.)
                    .unwrap()
                    .predicted_hit
            );
            assert_eq!(trial.choose(&state, 10.).is_some(), expected);
        }
    }

    #[test]
    fn widening_replaces_only_hits_at_least_ninety_ticks_away() {
        let trial = TargetingPolicy::new(TargetingSettings {
            experiment_widen: true,
            ..Default::default()
        });
        for (ticks, step) in [(89_i32, 5), (90, 1)] {
            let state = straight_line_state(&[(2, 0., f64::from(ticks * 10))]);
            let count = |angle_step_degrees| {
                TargetingPolicy::new(TargetingSettings {
                    angle_step_degrees,
                    ..Default::default()
                })
                .decide(&state, 10.)
                .candidates
            };
            let actual = trial.decide(&state, 10.);
            assert_eq!(
                actual.choice.as_ref().unwrap().flight_ticks,
                ticks as usize + 1
            );
            assert_ne!(count(1), count(5));
            assert_eq!(actual.candidates, count(step));
        }
    }

    #[test]
    fn orbit_waits_on_a_mature_map_but_allows_a_direct_opening() {
        let mut state = straight_line_state(&[(2, 0.0, 100.0)]);
        let policy = TargetingPolicy::new(TargetingSettings {
            flex: FlexRules {
                orbit: true,
                ..FlexRules::default()
            },
            ..TargetingSettings::default()
        });
        let mut belief = MapBelief::new(
            PlanetMap {
                planets: vec![crate::protocol::Planet {
                    x: 25.0,
                    y: 25.0,
                    radius: 25.0,
                    mass: 0.0,
                }],
            },
            None,
        );
        belief.paths_fitted = Some(flex::MIN_FITTED_PATHS - 1);
        state.set_map_belief(Some(belief.clone()));
        assert!(policy.choose(&state, 10.0).unwrap().predicted_hit);
        belief.paths_fitted = Some(flex::MIN_FITTED_PATHS);
        state.set_map_belief(Some(belief));
        assert_eq!(
            policy.decide(&state, 10.0).wait_reason,
            Some(WaitReason::FlexRestriction)
        );
    }

    #[test]
    fn single_projectile_ignores_debris_and_releases_after_finish() {
        let mut state = straight_line_state(&[(2, 0.0, 100.0)]);
        let policy = TargetingPolicy::new(TargetingSettings {
            flex: FlexRules {
                single_projectile: true,
                fixed_speed: true,
                ..FlexRules::default()
            },
            ..TargetingSettings::default()
        });
        begin(&mut state, 1, 180.5, 3.0, 1);
        assert!(policy.choose(&state, 9.0).is_none());
        assert_eq!(
            policy.choose(&state, 16.0).unwrap().velocity,
            flex::FIXED_SPEED
        );
        begin(&mut state, 1, 180.0, 10.0, 2);
        assert_eq!(
            policy.decide(&state, 16.0).wait_reason,
            Some(WaitReason::FlexRestriction)
        );
        state.observe(&ServerEvent::ShotFin {
            player_id: 1,
            angle: 180.0,
            velocity: 10.0,
            points: vec![Point { x: 100.0, y: 100.0 }, Point { x: 90.0, y: 100.0 }],
        });
        assert_eq!(
            policy.choose(&state, 16.0).unwrap().velocity,
            flex::FIXED_SPEED
        );
    }

    #[test]
    fn all_flex_rules_allow_one_followup_but_never_a_third_projectile() {
        let mut state = straight_line_state(&[(2, 0.0, 100.0)]);
        begin(&mut state, 1, 180.0, 10.0, 1);
        assert!(!state.flex_projectile_limit_reached(FlexRules::ALL));
        begin(&mut state, 1, 170.0, 10.0, 2);
        assert!(state.flex_projectile_limit_reached(FlexRules::ALL));
    }

    fn centring_policy(centre_hits: bool) -> TargetingPolicy {
        TargetingPolicy::new(TargetingSettings {
            centre_hits,
            ..TargetingSettings::default()
        })
    }

    #[test]
    fn centring_moves_a_predicted_hit_to_the_victims_centre_only_when_switched_on() {
        // 0 degrees passes 3.8 units from the victim: an integer-angle hit near the edge.
        let state = straight_line_state(&[(2, 0.2, 1100.0)]);

        let off = centring_policy(false).decide(&state, 16.0);
        let shot = off.choice.unwrap();
        assert_eq!((shot.angle_degrees, shot.predicted_victim), (0.0, Some(2)));
        assert_eq!(off.centring, None);

        let on = centring_policy(true).decide(&state, 16.0);
        let shot = on.choice.unwrap();
        assert_eq!(shot.reason, ShotReason::Hit);
        assert_eq!(shot.predicted_victim, Some(2));
        assert!((shot.angle_degrees - 0.2).abs() < 0.01, "{shot:?}");
        assert!(shot.miss_distance < 0.5, "{shot:?}");
        let centring = on.centring.unwrap();
        assert!(centring.kept);
        assert_eq!(centring.from_angle_degrees, 0.0);
        assert_eq!(centring.to_angle_degrees, Some(shot.angle_degrees));
        assert_eq!(centring.angle_change_degrees, Some(shot.angle_degrees));
    }

    #[test]
    fn short_angles_keep_the_same_victim_without_landing_later() {
        let full = TargetingPolicy::default();
        let short = TargetingPolicy::new(TargetingSettings {
            experiment_short_angles: true,
            ..TargetingSettings::default()
        });
        // A whole degree still hits the first placement. For the second, it misses by
        // about eight units, so the shorter shot needs a tenth of a degree.
        for (bearing, expected) in [(0.2, 0.0), (0.42, 0.4)] {
            let state = straight_line_state(&[(2, bearing, 1100.0)]);
            let baseline = full.choose(&state, 16.0).unwrap();
            let treatment = short.choose(&state, 16.0).unwrap();
            assert_ne!(baseline.angle_degrees, expected);
            assert_eq!(treatment.angle_degrees, expected);
            assert_eq!(treatment.predicted_victim, baseline.predicted_victim);
            assert_eq!(treatment.velocity, baseline.velocity);
            assert!(treatment.flight_ticks <= baseline.flight_ticks);
        }
    }

    #[test]
    fn budget_alternative_is_only_used_when_the_full_angle_cannot_be_sent() {
        let state = straight_line_state(&[(2, 0.2, 1100.0)]);
        let policy = TargetingPolicy::default();
        let original = policy.choose(&state, 16.0).unwrap();
        assert_eq!(original.angle_degrees, 0.2);

        let now = std::time::Instant::now();
        let full = crate::rate_limit::CommandPlanner::new(now);
        let mut tight = full.clone();
        tight.budget().set_step_rate(0.001, now);
        // Seven bytes fit "v NN\n0\n", but cannot carry the original angle.
        assert!(tight.budget().try_spend(505, 0.0, now));
        let choose = |planner| {
            policy.choose_with_start(&state, 16.0, Some(planner), || true, || {}, None, None)
        };
        assert_eq!(choose(&full).budget_angles, BudgetAngles::default());
        let decision = choose(&tight);
        assert_eq!(decision.choice, Some(original));
        let compact = decision.choice_for_budget(&tight).unwrap();
        assert_eq!(compact.angle_degrees, 0.0);
        assert_eq!(compact.velocity, original.velocity);
        assert_eq!(compact.predicted_victim, original.predicted_victim);
        assert!(compact.flight_ticks <= original.flight_ticks);
        assert_eq!(decision.choice_for_budget(&full), Some(original));

        let mut enough_for_full = full.clone();
        enough_for_full.budget().set_step_rate(0.001, now);
        assert!(enough_for_full.budget().try_spend(489, 0.0, now));
        // This rounded shot grazes the victim. Keep it as an emergency option only.
        assert_eq!(decision.choice_for_budget(&enough_for_full), Some(original));

        let mut too_tight = tight.clone();
        assert!(too_tight.budget().try_spend(1, 0.0, now));
        assert_eq!(decision.choice_for_budget(&too_tight), Some(original));

        let commands = tight
            .shot(
                f64::from(compact.velocity),
                compact.angle_degrees,
                crate::rate_limit::Priority::Hit,
                now,
            )
            .unwrap()
            .unwrap();
        assert_eq!(commands[1].wire_line().unwrap(), "0\n");
        assert_eq!(tight.budget().level(now), 0.0);
    }

    #[test]
    fn budget_pressure_prepares_before_it_shortens_and_then_prefers_whole_angles() {
        let state = straight_line_state(&[(2, 0.22, 240.0)]);
        let policy = TargetingPolicy::default();
        let original = policy.choose(&state, 16.0).unwrap();
        assert_eq!(original.angle_degrees, 0.22);

        let now = Instant::now();
        let with_credit = |credit: usize| {
            let mut planner = CommandPlanner::new(now);
            planner.budget().set_step_rate(0.001, now);
            assert!(planner.budget().try_spend(512 - credit, 0.0, now));
            planner
        };
        let early = with_credit(95);
        let decision =
            policy.choose_with_start(&state, 16.0, Some(&early), || true, || {}, None, None);
        assert_eq!(decision.budget_angles.tenth.unwrap().angle_degrees, 0.2);
        assert!(decision.budget_angles.whole.is_none());
        assert_eq!(decision.choice_for_budget(&early), Some(original));

        let moderate = with_credit(47);
        let decision =
            policy.choose_with_start(&state, 16.0, Some(&moderate), || true, || {}, None, None);
        assert_eq!(
            decision.choice_for_budget(&moderate).unwrap().angle_degrees,
            0.2
        );

        let severe = with_credit(23);
        assert_eq!(
            decision.choice_for_budget(&severe).unwrap().angle_degrees,
            0.0
        );
    }

    #[test]
    fn a_centred_angle_that_hits_another_player_first_fires_the_ranked_angle() {
        // The centred line (0.2 degrees) passes 3.5 units from player 3 at distance 1000; the
        // integer lines pass it by 7 units or more.
        let state = straight_line_state(&[(2, 0.2, 1100.0), (3, 0.4, 1000.0)]);

        let decision = centring_policy(true).decide(&state, 16.0);
        let shot = decision.choice.unwrap();
        assert_eq!((shot.angle_degrees, shot.predicted_victim), (0.0, Some(2)));
        let centring = decision.centring.unwrap();
        assert!(!centring.kept);
        assert!(
            centring
                .to_angle_degrees
                .is_some_and(|angle| (angle - 0.2).abs() < 0.01),
            "{centring:?}"
        );
    }

    #[test]
    fn a_measured_close_miss_seeds_an_exact_fractional_hit() {
        // Capture 124, decision 558. Ordinary search skipped a narrow hit window
        // in the speed-10 route observed at finish 546.
        #[derive(serde::Deserialize)]
        struct Fixture {
            planets: Vec<crate::protocol::Planet>,
            path: Vec<Point>,
        }
        let fixture: Fixture =
            serde_json::from_str(include_str!("../tests/fixtures/targeting-capture-124.json"))
                .unwrap();
        let mut state = BotState::default();
        state.observe_at(&ServerEvent::OwnId { player_id: 1 }, 0);
        for (player_id, x, y) in [
            (1, fixture.path[0].x, fixture.path[0].y),
            (0, 574.0936, 47.312733),
        ] {
            state.observe_at(&ServerEvent::PlayerPosition { player_id, x, y }, 0);
        }
        state.observe_at(
            &ServerEvent::ShotBegin {
                player_id: 1,
                angle: 157.0,
                velocity: 10.0,
            },
            1_000,
        );
        state.observe_at(
            &ServerEvent::ShotFin {
                player_id: 1,
                angle: 157.0,
                velocity: 10.0,
                points: fixture.path,
            },
            7_000,
        );
        state.set_map_belief(Some(MapBelief::new(
            PlanetMap {
                planets: fixture.planets,
            },
            None,
        )));
        state.set_clock_ms(10_498);
        let policy = TargetingPolicy::new(TargetingSettings {
            angle_step_degrees: 8,
            ..TargetingSettings::default()
        });
        let choose = |state: &BotState| {
            let mut snapshot = state.snapshot_for_aim();
            snapshot.set_map_belief(state.map_belief.clone());
            policy.choose(&snapshot, 16.406).expect("fallback or retry")
        };
        let shot = choose(&state);
        assert_eq!(
            (shot.velocity, shot.angle_degrees, shot.predicted_victim),
            (10, 157.013, Some(0))
        );

        // A player moving away and back still invalidates the original encounter.
        for x in [600.0, 574.0936] {
            state.observe_at(
                &ServerEvent::PlayerPosition {
                    player_id: 0,
                    x,
                    y: 47.312733,
                },
                10_500,
            );
        }
        let shot = choose(&state);
        assert_ne!((shot.velocity, shot.angle_degrees), (10, 157.013));
    }

    fn flat_field_state() -> BotState {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.observe(&ServerEvent::PlayerPosition {
            player_id: 1,
            x: 100.0,
            y: 100.0,
        });
        state.observe(&ServerEvent::PlayerPosition {
            player_id: 2,
            x: 500.0,
            y: 100.0,
        });
        state
    }

    #[test]
    fn settled_map_aim_has_bounded_work_with_a_long_impact_history() {
        use crate::simulation::TARGETING_SUBSTEPS;
        use contact_grid::IMPACT_CHECKS;

        let mut state = flat_field_state();
        state.set_player_position(2, Point { x: 330.0, y: 100.0 });
        begin(&mut state, 2, 0.0, 5.0, 1_000);
        state.set_clock_ms(1_040);
        let map = PlanetMap {
            planets: vec![crate::protocol::Planet {
                x: 420.0,
                y: 440.0,
                radius: 35.0,
                mass: 10_000.0,
            }],
        };
        // Serial policy so the test-only thread-local counters see the entire decision. The
        // budget covers the search; centring the chosen hit (P8) adds its own checks.
        let policy = TargetingPolicy::new(TargetingSettings {
            max_simulation_ticks: 32,
            centre_hits: false,
            ..TargetingSettings::default()
        });
        let energy = 14.0;
        let mut aim = |remote_impacts| {
            let mut contacts: Vec<_> = (0..remote_impacts)
                .map(|i| Point {
                    x: 900.0 + (i % 64) as f32 * 7.0,
                    y: 500.0 + (i / 64) as f32 * 7.0,
                })
                .collect();
            // Insert the on-route contact last so a linear scan cannot find it first.
            contacts.push(Point { x: 155.0, y: 100.0 });
            let mut belief = MapBelief::new(map.clone(), None);
            belief.set_contact_points(contacts);
            state.set_map_belief(Some(belief));
            TARGETING_SUBSTEPS.set(0);
            IMPACT_CHECKS.set(0);
            let shot = policy.choose(&state, energy).expect("a short hit exists");
            (shot, TARGETING_SUBSTEPS.get(), IMPACT_CHECKS.get())
        };
        let (short, short_substeps, short_checks) = aim(0);
        let (long, long_substeps, long_checks) = aim(4_096);

        assert_eq!(short, long);
        assert_eq!(long.reason, ShotReason::Hit);
        assert_eq!(long.predicted_victim, Some(2));
        assert!((2.0..=energy).contains(&f64::from(long.velocity)));
        assert!(long.flight_ticks <= 22);
        assert!(long.contact_before_target);

        // Initial baseline: 490,710 physics substeps and two exact impact checks in each case.
        // Use upper bounds so faster implementations can pass with the same valid hit.
        assert!(
            short_substeps > 0 && long_substeps > 0,
            "no substeps counted"
        );
        assert!(
            short_substeps.max(long_substeps) <= 491_000,
            "substep budget exceeded: short={short_substeps}, long={long_substeps}"
        );
        assert!(
            (1..=short_checks).contains(&long_checks) && short_checks <= 2,
            "impact check budget exceeded: short={short_checks}, long={long_checks}"
        );

        let trajectory = simulate_corrected_targeting_shot(
            &map,
            None,
            &ShotObservation {
                player_id: 1,
                angle_degrees: long.angle_degrees,
                velocity: f64::from(long.velocity),
                points: vec![Point { x: 100.0, y: 100.0 }],
            },
            WorldParameters::default(),
            22,
            &[(1, Vec2::new(100.0, 100.0)), (2, Vec2::new(330.0, 100.0))],
            4.0,
        )
        .unwrap();
        assert_eq!(trajectory.termination, Termination::PlayerCollision(2));
    }

    #[test]
    fn debris_is_kept_out_of_known_shots_during_flight_and_after_completion() {
        let mut state = flat_field_state();
        let launch = state.player_positions()[&1].clone();
        for angle in [0.125, 15.0] {
            state.observe(&ServerEvent::ShotBegin {
                player_id: 1,
                angle,
                velocity: 3.0,
            });
        }
        assert!(!state.is_known_shot(3, 0.125));
        assert!(state.is_known_shot(3, 15.0));

        for angle in [0.125, 15.0] {
            state.observe(&ServerEvent::ShotFin {
                player_id: 1,
                angle,
                velocity: 3.0,
                points: vec![launch.clone()],
            });
        }
        let mut snapshot = state.diagnostic_snapshot();
        let deliberate = serde_json::json!({
            "launch": launch,
            "velocity": 3.0,
            "angle_degrees": 15.0
        });
        assert_eq!(snapshot["in_flight"], serde_json::json!([]));
        assert_eq!(snapshot["known_shots"], serde_json::json!([deliberate]));

        snapshot["known_shots"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "launch": launch,
                "velocity": 3.0,
                "angle_degrees": 0.125
            }));
        let restored = BotState::from_diagnostic_snapshot(&snapshot).unwrap();
        assert!(restored.is_known_shot(3, 15.0));
        assert_eq!(
            restored.diagnostic_snapshot()["known_shots"],
            serde_json::json!([deliberate])
        );
    }

    #[test]
    fn diagnostic_snapshot_restores_targeting_history() {
        let mut state = flat_field_state();
        state.observe(&observed_shot((100.0, 100.0), 3.0, 15));
        state.observe(&observed_shot((100.0, 100.0), 7.0, -14.375));
        state.observe(&ServerEvent::ShotBegin {
            player_id: 2,
            angle: -30.0,
            velocity: 4.0,
        });
        let snapshot = state.diagnostic_snapshot();
        let restored = BotState::from_diagnostic_snapshot(&snapshot).unwrap();

        assert_eq!(restored.own_id, state.own_id);
        assert_eq!(restored.player_positions, state.player_positions);
        assert_eq!(restored.known_shots.ordered, state.known_shots.ordered);
        assert!(restored.is_known_shot(7, -14.375));
        assert!(!restored.is_known_shot(7, -14.376));
        assert_eq!(restored.covered_cells, state.covered_cells);
        assert_eq!(restored.in_flight, state.in_flight);
        assert_eq!(
            restored.observed_spawn_locations(),
            state.observed_spawn_locations()
        );
    }

    #[test]
    fn spawn_positions_accumulate_as_a_deduplicated_incomplete_map_set() {
        let mut state = BotState::default();
        for (player_id, x, y) in [
            (1, 100.0, 200.0),
            (2, 100.0, 200.0),
            (1, 350.0, 420.0),
            (3, 620.0, 140.0),
        ] {
            state.observe(&ServerEvent::PlayerPosition { player_id, x, y });
        }

        assert_eq!(
            state.observed_spawn_locations(),
            vec![
                Point { x: 100.0, y: 200.0 },
                Point { x: 350.0, y: 420.0 },
                Point { x: 620.0, y: 140.0 },
            ],
            "reused sites deduplicate while newly reported sites extend the map-scoped set"
        );
        let diagnostic = state.diagnostic_snapshot();
        assert_eq!(diagnostic["spawn_locations_complete"], false);
        assert_eq!(diagnostic["new_spawn_locations_possible"], true);
        assert_eq!(
            diagnostic["observed_spawn_locations"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
    }

    #[test]
    fn synthetic_player_positions_do_not_become_spawn_evidence() {
        let mut state = BotState::default();
        state.set_player_position(2, Point { x: 500.0, y: 300.0 });

        assert_eq!(
            state.player_positions().get(&2),
            Some(&Point { x: 500.0, y: 300.0 })
        );
        assert!(state.observed_spawn_locations().is_empty());
    }

    #[test]
    fn map_epoch_keeps_own_fresh_position_and_discards_other_stale_positions() {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.observe(&ServerEvent::PlayerPosition {
            player_id: 1,
            x: 100.0,
            y: 100.0,
        });
        state.observe(&ServerEvent::PlayerPosition {
            player_id: 1,
            x: 300.0,
            y: 300.0,
        });
        state.observe(&ServerEvent::PlayerPosition {
            player_id: 2,
            x: 500.0,
            y: 500.0,
        });
        // During reinitialize, this player's fresh position is sent immediately before
        // its Planets event, while other players' stored positions may still be stale.
        state.observe(&ServerEvent::PlayerPosition {
            player_id: 1,
            x: 300.0,
            y: 300.0,
        });

        state.observe(&ServerEvent::Planets { planets: vec![] });

        assert_eq!(
            state.observed_spawn_locations(),
            vec![Point { x: 300.0, y: 300.0 }],
            "retain the own position just refreshed for this boundary, not other stale map positions"
        );
    }

    #[test]
    fn legacy_diagnostic_snapshot_has_no_spawn_locations_but_allows_new_ones() {
        let snapshot = serde_json::json!({
            "own_id": 1,
            "player_positions": {},
            "known_shots": [],
            "covered_cells": [],
            "in_flight": []
        });
        let restored = BotState::from_diagnostic_snapshot(&snapshot).unwrap();

        assert!(restored.observed_spawn_locations().is_empty());
        assert_eq!(
            restored.diagnostic_snapshot()["spawn_locations_complete"],
            false
        );
    }

    #[test]
    fn hit_ranking_prefers_short_flights_over_central_long_ones() {
        let settings = TargetingSettings::default();
        let central_long = ShotChoice {
            flight_ticks: 120,
            miss_distance: 0.0,
            velocity: 3,
            ..test_choice()
        };
        let grazing_short = ShotChoice {
            flight_ticks: 40,
            miss_distance: 3.5,
            velocity: 9,
            ..test_choice()
        };
        assert_eq!(
            compare_hit_quality(&grazing_short, &central_long, &settings),
            Ordering::Less
        );

        // At equal flight time the more central impact wins, then the cheaper shot.
        let central_short = ShotChoice {
            miss_distance: 0.5,
            ..grazing_short
        };
        assert_eq!(
            compare_hit_quality(&central_short, &grazing_short, &settings),
            Ordering::Less
        );
        assert_eq!(
            compare_hit_quality(
                &ShotChoice {
                    velocity: 4,
                    ..central_short
                },
                &central_short,
                &settings,
            ),
            Ordering::Less
        );
    }

    #[test]
    fn hit_ranking_weighs_waiting_for_energy_like_flight_time() {
        let settings = TargetingSettings::default();
        let outlook = EnergyOutlook {
            energy: 6.0,
            per_step: 4.0 / 60.0,
        };
        let cheap_now = ShotChoice {
            velocity: 5,
            flight_ticks: 70,
            wait_ticks: outlook.wait_ticks(5),
            ..test_choice()
        };
        // 9 energy is 45 steps away: 45 + 30 beats 70 + 0 only without the wait.
        let better_later = ShotChoice {
            velocity: 9,
            flight_ticks: 30,
            wait_ticks: outlook.wait_ticks(9),
            ..test_choice()
        };
        assert_eq!(cheap_now.wait_ticks, 0);
        assert_eq!(better_later.wait_ticks, 45);
        assert_eq!(
            compare_hit_quality(&cheap_now, &better_later, &settings),
            Ordering::Less
        );
        // 8 energy (30 steps) for a 30-tick flight: worth waiting for.
        let soon = ShotChoice {
            velocity: 8,
            wait_ticks: outlook.wait_ticks(8),
            ..better_later
        };
        assert_eq!(soon.wait_ticks, 30);
        assert_eq!(
            compare_hit_quality(&soon, &cheap_now, &settings),
            Ordering::Less
        );
    }

    #[test]
    fn the_policy_searches_ahead_and_records_the_wait_of_its_choice() {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 300.0 });
        state.set_player_position(2, Point { x: 400.0, y: 300.0 });
        let policy = TargetingPolicy::default();
        state.set_clock_ms(0);
        // Searched with 14 energy while 10 is available now.
        state.set_energy_outlook(Some(EnergyOutlook {
            energy: 10.0,
            per_step: 4.0 / 60.0,
        }));
        let shot = policy.choose(&state, 14.0).expect("a straight hit exists");
        let expected = (f64::from(shot.velocity) - 10.0).max(0.0) * 15.0;
        assert!((shot.wait_ticks as f64 - expected).abs() <= 1.0);
        let decision = policy.decide(&state, 14.0);
        assert_eq!(decision.top_hits[0].wait_ticks, shot.wait_ticks);
    }

    #[test]
    fn a_fast_game_refuses_the_long_flights_a_calm_one_takes() {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 300.0 });
        state.set_player_position(2, Point { x: 700.0, y: 300.0 });
        let policy = TargetingPolicy::default();
        state.set_clock_ms(60_000);
        state.step_rate = Some(60.0);
        // 600 units at speed 5 take 120 ticks.
        let calm = policy.decide(&state, 5.0);
        assert_eq!(calm.flight_limit_ticks, Some(180));
        assert!(calm.choice.is_some_and(|shot| shot.predicted_hit));
        let place = Point { x: 0.0, y: 0.0 };
        for death in 0..100 {
            for player in [1, 2] {
                state.players.shot_finished(3, Some(&place));
                state
                    .players
                    .repositioned(player, Some(&place), death * 1200 - 60_000);
            }
        }
        // Both players live 1.2 s: 1.25 lifetimes are 90 ticks.
        let fast = policy.decide(&state, 5.0);
        assert!((85..=100).contains(&fast.flight_limit_ticks.unwrap()));
        assert!(!fast.choice.is_some_and(|shot| shot.predicted_hit));
        assert!(
            policy
                .decide(&state, 14.0)
                .choice
                .is_some_and(|shot| shot.predicted_hit)
        );
    }

    #[test]
    fn impact_bounty_counts_elapsed_steps_and_wait_but_not_the_launch_sample() {
        let mut state = two_target_state();
        state.set_clock_ms(1000);
        state.start_new_map();
        state.forecast_best();
        assert_eq!(state.players.bounty_at(2, 1033, 0), Some(0));
        state.set_round_play_ms(Some(60_000));
        state.forecast_best();
        let victim = Point { x: 100.0, y: 400.0 };
        state.players.shot_finished(2, Some(&victim));
        state.players.repositioned(3, Some(&victim), 1033);
        // Two elapsed ticks, four ticks of launch allowance and nine
        // flight steps put us one tick before the first refresh at 16.
        let mut shot = ShotChoice {
            flight_ticks: 10,
            ..test_choice()
        };
        assert_eq!(state.impact_bounty(2, &shot, 1033), Some(0));
        shot.wait_ticks = 1;
        assert_eq!(state.impact_bounty(2, &shot, 1033), Some(1));
    }

    fn test_choice() -> ShotChoice {
        ShotChoice {
            velocity: 1,
            angle_degrees: 0.0,
            miss_distance: 0.0,
            information_score: 0.0,
            uncertainty_available: false,
            covered_fraction: 0.0,
            contact_before_target: false,
            reason: ShotReason::Hit,
            predicted_hit: true,
            predicted_victim: Some(2),
            flight_ticks: 30,
            wait_ticks: 0,
            victim_doom: None,
            doomed_hits_skipped: 0,
            victim_energy: None,
            victim_bounty: None,
        }
    }

    fn observed_shot(
        launch: (f32, f32),
        velocity: f64,
        angle_degrees: impl Into<f64>,
    ) -> ServerEvent {
        ServerEvent::ShotFin {
            player_id: 9,
            angle: angle_degrees.into(),
            velocity,
            points: vec![Point {
                x: launch.0,
                y: launch.1,
            }],
        }
    }

    #[test]
    fn an_aim_uses_its_launch_and_records_the_dispatch_history() {
        let mut state = flat_field_state();
        let launch = state.player_positions()[&1].clone();
        state.observe(&observed_shot((launch.x, launch.y), 8.0, 4));
        state.observe(&ServerEvent::ShotFin {
            player_id: 9,
            angle: 4.0,
            velocity: 8.0,
            points: vec![
                Point { x: 300.0, y: 400.0 },
                Point { x: 341.0, y: 400.0 },
                Point { x: 361.0, y: 400.0 },
            ],
        });
        let prefix = state.history_prefix();
        let snapshot = state.snapshot_for_aim();

        state.observe(&observed_shot((launch.x, launch.y), 8.0, 5));
        state.observe(&ServerEvent::ShotFin {
            player_id: 9,
            angle: 180.0,
            velocity: 8.0,
            points: vec![
                Point { x: 300.0, y: 400.0 },
                Point { x: 281.0, y: 400.0 },
                Point { x: 261.0, y: 400.0 },
            ],
        });
        assert!(snapshot.is_known_shot(8, 4));
        assert!(!snapshot.is_known_shot(8, 5));
        assert!(state.is_known_shot(8, 5));
        let recorded = state.decision_history(prefix, &[]).unwrap();
        assert_eq!(
            recorded
                .known_shots
                .iter()
                .map(|shot| (&shot.launch, shot.angle_degrees))
                .collect::<Vec<_>>(),
            vec![(&launch, 4.0), (&Point { x: 300.0, y: 400.0 }, 4.0)]
        );
        assert_eq!(recorded.covered_cells, &[(16, 20), (17, 20)]);
        assert_eq!(state.coverage_history, [(16, 20), (17, 20), (14, 20)]);
        state.start_new_map();
        assert!(state.decision_history(prefix, &[]).is_none());
        assert!(state.coverage_history.is_empty());
    }

    #[test]
    fn an_early_target_entry_precedes_a_later_obstacle_and_closer_passage() {
        let points = vec![
            Point { x: 0.0, y: 3.0 },
            Point { x: 20.0, y: 3.0 },
            Point { x: 30.0, y: 3.0 },
            Point { x: 10.0, y: 0.0 },
        ];
        let target = Vec2::new(10.0, 0.0);
        let planet = crate::protocol::Planet {
            x: 25.0,
            y: 3.0,
            radius: 2.0,
            mass: 1.0,
        };
        let (_, passage) = closest_path_passage(&target, &points, 4.0);
        assert!(
            !contact_before_target(&planet, &points, passage),
            "a later planet cannot undo an earlier hit"
        );
    }

    #[test]
    fn a_live_estimator_gets_most_of_the_available_compute_workers() {
        assert_eq!(live_compute_workers(1, 8, true), (1, 1));
        assert_eq!(live_compute_workers(2, 8, true), (1, 1));
        assert_eq!(live_compute_workers(10, 8, true), (3, 6));
        assert_eq!(live_compute_workers(10, 1, true), (2, 7));
        assert_eq!(live_compute_workers(10, 8, false), (9, 0));
    }

    #[test]
    fn mature_targeting_verifies_a_shortlist_before_full_search() {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        state.set_player_position(2, Point { x: 450.0, y: 100.0 });
        let mut belief = MapBelief::new(
            PlanetMap {
                planets: vec![crate::protocol::Planet {
                    x: 900.0,
                    y: 650.0,
                    radius: 30.0,
                    mass: 2700.0,
                }],
            },
            None,
        );
        belief.paths_fitted = Some(96);
        state.set_map_belief(Some(belief));
        let decision = TargetingPolicy::default().decide(&state, 25.0);
        assert_eq!(decision.choice.unwrap().predicted_victim, Some(2));
        assert!(decision.candidates <= 8, "{decision:?}");

        // The target is beyond this horizon. The shortlist must fall through to the
        // ordinary approach policy with the same result and diagnostics.
        let short_search = TargetingPolicy::new(TargetingSettings {
            max_simulation_ticks: 10,
            ..TargetingSettings::default()
        });
        let with_screen = short_search.decide(&state, 25.0);
        state.map_belief.as_mut().unwrap().paths_fitted = None;
        assert_eq!(with_screen, short_search.decide(&state, 25.0));
    }

    #[test]
    fn mature_screen_weighs_wait_ticks_so_affordable_hits_are_not_crowded_out() {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        state.set_player_position(2, Point { x: 450.0, y: 100.0 });
        let mut belief = MapBelief::new(
            PlanetMap {
                planets: vec![crate::protocol::Planet {
                    x: 900.0,
                    y: 650.0,
                    radius: 30.0,
                    mass: 2700.0,
                }],
            },
            None,
        );
        belief.paths_fitted = Some(96);
        state.set_map_belief(Some(belief));
        // Current energy is 8 (wait_ticks == 0 for speed <= 8), while searching up to 30
        // (speeds 20..=30 have wait_ticks = 180..=330 and would fill the top-8 without wait_ticks).
        state.set_energy_outlook(Some(EnergyOutlook {
            energy: 8.0,
            per_step: 4.0 / 60.0,
        }));
        let decision = TargetingPolicy::default().decide(&state, 30.0);
        let choice = decision.choice.expect("a hit exists");
        assert_eq!(choice.predicted_victim, Some(2));
        assert!(
            choice.velocity <= 12,
            "screen must include affordable low-wait shots in top-8 shortlist, got {choice:?}"
        );
    }

    #[test]
    fn bounded_parallel_targeting_preserves_the_serial_decision() {
        // Centring and opponent forecasts record wall times, which differ between runs.
        let settings = TargetingSettings {
            information_threshold: 5.0,
            centre_hits: false,
            opponent_forecast: false,
            ..TargetingSettings::default()
        };
        let mut state = two_target_state();
        state.set_clock_ms(100);
        let serial = TargetingPolicy::new(settings);
        let expected = [2.0, 8.0, 20.0].map(|energy| serial.decide(&state, energy));
        for workers in [1, 3] {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(workers)
                .thread_name(|index| format!("targeting-test-{index}"))
                .build()
                .unwrap();
            let parallel = TargetingPolicy::new(settings).with_pool(Arc::new(pool));
            assert_eq!(
                [2.0, 8.0, 20.0].map(|energy| {
                    parallel.choose_with_check(&state, energy, || {
                        assert!(
                            std::thread::current()
                                .name()
                                .is_some_and(|name| name.starts_with("targeting-test-"))
                        );
                        true
                    })
                }),
                expected
            );
        }
    }

    #[test]
    fn targeting_search_stops_when_cancelled() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let state = flat_field_state();
        let calls = AtomicUsize::new(0);
        let choice = TargetingPolicy::default()
            .choose_with_check(&state, 50.0, || calls.fetch_add(1, Ordering::Relaxed) < 9);
        assert_eq!(choice.choice, None);
        assert_eq!(choice.wait_reason, Some(WaitReason::Cancelled));
        assert_eq!(calls.into_inner(), 10);
    }

    #[test]
    fn policy_refines_angles_between_coarse_samples() {
        let mut state = flat_field_state();
        state.observe(&ServerEvent::PlayerPosition {
            player_id: 2,
            x: 300.0,
            y: 89.5,
        });
        let choice = TargetingPolicy::default().choose(&state, 2.0).unwrap();
        assert_eq!(choice.reason, ShotReason::Hit);
        assert!((2.0..=4.0).contains(&choice.angle_degrees));
    }

    #[test]
    fn only_the_first_blind_duel_shot_saves_energy() {
        let policy = TargetingPolicy::default();
        let speed = |state: &BotState| policy.choose(state, 20.).unwrap().velocity;
        let mut state = flat_field_state();
        assert_eq!(speed(&state), 10);
        begin(&mut state, 1, 90., 10., 1000);
        assert!(speed(&state.snapshot_for_aim()) > 10);
        state.observe(&ServerEvent::ShotFin {
            player_id: 1,
            angle: 90.,
            velocity: 10.,
            // Even a single recorded point counts as a launch without coverage.
            points: vec![Point { x: 100., y: 100. }],
        });
        assert!(speed(&state.snapshot_for_aim()) > 10);
        state.start_new_map();
        assert_eq!(speed(&state), 10);
        state.set_map_belief(Some(MapBelief::new(PlanetMap { planets: vec![] }, None)));
        assert!(speed(&state) > 10);
        let mut observed = flat_field_state();
        observed.observe(&ServerEvent::ShotFin {
            player_id: 2,
            angle: 90.,
            velocity: 10.,
            points: vec![
                Point { x: 500., y: 100. },
                Point { x: 500., y: 90. },
                Point { x: 500., y: 80. },
            ],
        });
        assert!(speed(&observed.snapshot_for_aim()) > 10);
    }

    #[test]
    fn blind_probe_can_fall_short_and_yields_to_a_larger_roster() {
        let mut state = flat_field_state();
        state.set_player_position(2, Point { x: 1960., y: 920. });
        let policy = TargetingPolicy::default();
        let probe = policy
            .choose(&state, 20.)
            .expect("probe beyond the search horizon");
        assert!(!probe.predicted_hit);
        assert!(probe.velocity <= 10);
        state.set_player_position(3, Point { x: 300., y: 100. });
        assert!(policy.choose(&state, 20.).unwrap().velocity > 10);
    }

    #[test]
    fn flex_duel_uses_its_own_speed_rules() {
        let policy = TargetingPolicy::new(TargetingSettings {
            flex: FlexRules {
                single_projectile: true,
                ..Default::default()
            },
            ..Default::default()
        });
        assert!(policy.choose(&flat_field_state(), 20.).unwrap().velocity > 10);
    }

    #[test]
    fn policy_uses_available_energy_to_reach_a_distant_player() {
        let mut state = flat_field_state();
        state.observe(&ServerEvent::PlayerPosition {
            player_id: 2,
            x: 1700.0,
            y: 100.0,
        });
        let choice = TargetingPolicy::default().choose(&state, 9.0).unwrap();
        assert_eq!(choice.reason, ShotReason::Hit);
        assert_eq!(choice.velocity, 9);
    }

    #[test]
    fn policy_avoids_repeating_a_known_shot_from_the_same_launch_point() {
        let mut state = flat_field_state();
        let policy = TargetingPolicy::default();

        // Flat field, straight line at the target: the fastest legal shot lands soonest.
        let baseline = policy.choose(&state, 8.0).expect("baseline choice");
        assert_eq!(baseline.reason, ShotReason::Hit);
        assert_eq!(baseline.angle_degrees, 0.0);
        assert_eq!(baseline.velocity, 8);

        state.observe(&observed_shot(
            (100.0, 100.0),
            f64::from(baseline.velocity),
            baseline.angle_degrees,
        ));
        let next = policy.choose(&state, 8.0).expect("next choice");
        assert_eq!(next.reason, ShotReason::Hit);
        assert_eq!(next.angle_degrees, 0.0);
        assert!(next.velocity < baseline.velocity);

        // The same inputs observed from a different launch point do not constrain this one.
        let mut other_start_state = flat_field_state();
        other_start_state.observe(&observed_shot((900.0, 900.0), 3.0, 0));
        let unaffected = policy
            .choose(&other_start_state, 8.0)
            .expect("unaffected choice");
        assert_eq!(
            (unaffected.velocity, unaffected.angle_degrees),
            (baseline.velocity, baseline.angle_degrees)
        );
    }

    #[test]
    fn policy_avoids_repeating_a_shot_still_in_flight() {
        let mut state = flat_field_state();
        let policy = TargetingPolicy::default();
        let baseline = policy.choose(&state, 8.0).expect("baseline choice");
        assert_eq!(baseline.reason, ShotReason::Hit);
        assert_eq!(baseline.velocity, 8);

        // The bot fired and the shot is in the air; before it lands, the next energy
        // response must produce a different choice.
        state.observe(&ServerEvent::ShotBegin {
            player_id: 1,
            angle: f64::from(baseline.angle_degrees),
            velocity: f64::from(baseline.velocity),
        });
        let next = policy.choose(&state, 8.0).expect("in-flight-aware choice");
        assert_ne!(
            (next.velocity, next.angle_degrees),
            (baseline.velocity, baseline.angle_degrees)
        );

        // Another player's in-flight shot from elsewhere does not constrain this bot.
        let mut other_state = flat_field_state();
        other_state.observe(&ServerEvent::PlayerPosition {
            player_id: 2,
            x: 500.0,
            y: 100.0,
        });
        other_state.observe(&ServerEvent::ShotBegin {
            player_id: 2,
            angle: f64::from(baseline.angle_degrees),
            velocity: f64::from(baseline.velocity),
        });
        let unaffected = policy.choose(&other_state, 8.0).expect("unaffected choice");
        assert_eq!(
            (unaffected.velocity, unaffected.angle_degrees),
            (baseline.velocity, baseline.angle_degrees)
        );

        // When the in-flight shot finishes it stays excluded as a completed shot.
        state.observe(&ServerEvent::ShotFin {
            player_id: 1,
            angle: f64::from(baseline.angle_degrees),
            velocity: f64::from(baseline.velocity),
            points: vec![Point { x: 100.0, y: 100.0 }, Point { x: 200.0, y: 100.0 }],
        });
        let after = policy.choose(&state, 8.0).expect("completed-aware choice");
        assert_ne!(
            (after.velocity, after.angle_degrees),
            (baseline.velocity, baseline.angle_degrees)
        );
    }

    #[test]
    fn map_change_forgets_completed_and_in_flight_shots() {
        // Old-map paths must not exclude shots when a new map reuses a launch position.
        let mut state = flat_field_state();
        state.observe(&observed_shot((100.0, 100.0), 3.0, 0));
        state.observe(&ServerEvent::ShotBegin {
            player_id: 1,
            angle: 10.0,
            velocity: 4.0,
        });
        assert!(state.is_known_shot(3, 0));
        assert!(state.is_known_shot(4, 10));

        state.observe(&ServerEvent::Planets { planets: vec![] });

        assert!(!state.is_known_shot(3, 0));
        assert!(!state.is_known_shot(4, 10));
    }

    #[test]
    fn respawn_forgets_the_previous_lifes_shots() {
        let mut state = flat_field_state();
        state.observe(&observed_shot((100.0, 100.0), 3.0, 0));
        state.observe(&ServerEvent::ShotBegin {
            player_id: 1,
            angle: 10.0,
            velocity: 4.0,
        });
        assert!(state.is_known_shot(3, 0));
        assert!(state.is_known_shot(4, 10));

        state.observe(&ServerEvent::PlayerPosition {
            player_id: 1,
            x: 700.0,
            y: 300.0,
        });
        assert!(!state.is_known_shot(3, 0));
        assert!(!state.is_known_shot(4, 10));
        // The old life's shot survives the death and finishes later: it stays out of this life.
        state.observe(&ServerEvent::ShotFin {
            player_id: 1,
            angle: 10.0,
            velocity: 4.0,
            points: vec![Point { x: 100.0, y: 100.0 }, Point { x: 150.0, y: 100.0 }],
        });
        assert!(!state.is_known_shot(4, 10));
        assert_eq!(
            state.known_shots.ordered.len(),
            2,
            "the map history keeps both"
        );

        // An opponent's respawn keeps our life's shots.
        state.observe(&observed_shot((700.0, 300.0), 5.0, 20));
        state.observe(&ServerEvent::PlayerPosition {
            player_id: 2,
            x: 520.0,
            y: 100.0,
        });
        assert!(state.is_known_shot(5, 20));
    }

    #[test]
    fn policy_falls_back_to_known_shots_when_every_candidate_is_known() {
        let mut state = flat_field_state();
        state.observe(&ServerEvent::PlayerPosition {
            player_id: 2,
            x: 300.0,
            y: 100.0,
        });
        for angle in -180..=180 {
            state.observe(&observed_shot((100.0, 100.0), 2.0, angle));
        }
        let policy = TargetingPolicy::default();

        // Energy 2 allows only velocity 2; every angle is known, so the unfiltered best
        // (the straight hit) is still fired rather than skipping the shot.
        let choice = policy.choose(&state, 2.0).expect("fallback choice");
        assert_eq!((choice.velocity, choice.angle_degrees), (2, 0.0));
        assert_eq!(choice.reason, ShotReason::Hit);
    }

    #[test]
    fn policy_waits_for_energy_when_no_hit_is_predicted() {
        // Two ticks reach no target, so no candidate is a predicted hit.
        let policy = TargetingPolicy::new(TargetingSettings {
            max_simulation_ticks: 2,
            ..TargetingSettings::default()
        });
        let state = flat_field_state();

        assert_eq!(policy.choose(&state, APPROACH_MIN_ENERGY - 0.1), None);
        let choice = policy
            .choose(&state, APPROACH_MIN_ENERGY)
            .expect("enough energy for an approach shot");
        assert_eq!(choice.reason, ShotReason::Approach);
    }

    fn begin(state: &mut BotState, player_id: u32, angle: f64, velocity: f64, now_ms: i64) {
        state.observe_at(
            &ServerEvent::ShotBegin {
                player_id,
                angle,
                velocity,
            },
            now_ms,
        );
    }

    #[test]
    fn in_flight_shots_carry_begin_times_and_free_reused_slots() {
        let mut state = flat_field_state();
        for k in 0..SHOT_SLOTS as i64 {
            begin(&mut state, 2, k as f64, 5.0, 1_000 + k);
        }
        assert_eq!(state.in_flight.len(), SHOT_SLOTS as usize);
        assert_eq!(state.in_flight[0].begun_ms, Some(1_000));
        assert_eq!(
            state.in_flight[0].launch,
            Some(Point { x: 500.0, y: 100.0 })
        );
        // The 17th shot reuses the slot of the first, which the server drops without ShotFin.
        begin(&mut state, 2, 99.0, 5.0, 2_000);
        assert_eq!(state.in_flight.len(), SHOT_SLOTS as usize);
        assert!(state.in_flight.iter().all(|shot| shot.angle_degrees != 0.0));
        // Another player's shots keep their own slots.
        begin(&mut state, 1, 0.0, 5.0, 2_000);
        assert_eq!(state.in_flight.len(), SHOT_SLOTS as usize + 1);

        // A finished shot leaves the list and measures the server step rate.
        assert_eq!(state.step_rate(), DEFAULT_STEP_RATE);
        let points = vec![Point { x: 100.0, y: 100.0 }; 61];
        state.observe_at(
            &ServerEvent::ShotFin {
                player_id: 1,
                angle: 0.0,
                velocity: 5.0,
                points,
            },
            4_000,
        );
        assert_eq!(state.in_flight.len(), SHOT_SLOTS as usize);
        assert!((state.step_rate() - 30.0).abs() < 1e-9);
    }

    #[test]
    fn one_stalled_flight_moves_the_step_rate_by_at_most_one_percent() {
        let mut state = flat_field_state();
        state.measure_step_rate(121, 2_000);
        assert_eq!(state.step_rate(), 60.0);
        // 60 steps that arrive a second late.
        state.measure_step_rate(61, 2_000);
        assert!((state.step_rate() - 59.4).abs() < 1e-9);
        // A server that really slows down is still followed.
        for _ in 0..40 {
            state.measure_step_rate(101, 2_000);
        }
        assert!((state.step_rate() - 50.0).abs() < 0.5);
    }

    #[test]
    fn own_death_bursts_overwrite_the_oldest_slots_across_respawns() {
        let mut state = flat_field_state();
        for angle in 0..16 {
            begin(&mut state, 1, f64::from(angle), 8.0, i64::from(angle));
        }
        // A completed shot leaves a hole, but its launch still counts in the ring.
        state.observe_at(
            &ServerEvent::ShotFin {
                player_id: 1,
                angle: 13.0,
                velocity: 8.0,
                points: vec![Point { x: 100.0, y: 100.0 }],
            },
            20,
        );
        begin(&mut state, 2, 180.0, 20.0, 30);
        begin(&mut state, 2, 190.0, 20.0, 40);
        begin(&mut state, 2, 195.0, 20.0, 50);

        for (death, expected) in [(0, &[10.0, 11.0, 12.0, 14.0, 15.0][..]), (1, &[][..])] {
            let before = state.player_positions()[&1].clone();
            let now = 1_000 + i64::from(death) * 500;
            state.observe_at(
                &ServerEvent::ShotFin {
                    player_id: 2,
                    angle: 180.0 + f64::from(death) * 10.0,
                    velocity: 20.0,
                    points: vec![Point { x: 500.0, y: 100.0 }, before.clone()],
                },
                now,
            );
            for debris in 0..10 {
                begin(
                    &mut state,
                    1,
                    f64::from(death * 10 + debris) + 0.125,
                    3.0,
                    now,
                );
            }
            state.observe_at(
                &ServerEvent::PlayerPosition {
                    player_id: 1,
                    x: before.x,
                    y: before.y + 220.0,
                },
                now,
            );
            let mut live_own_deliberate: Vec<_> = state
                .in_flight
                .iter()
                .filter(|shot| shot.player_id == 1 && shot.velocity == 8.0)
                .map(|shot| shot.angle_degrees)
                .collect();
            live_own_deliberate.sort_by(f64::total_cmp);
            assert_eq!(live_own_deliberate, expected);
            assert!(
                state
                    .in_flight
                    .iter()
                    .any(|shot| shot.player_id == 2 && shot.angle_degrees == 195.0)
            );
        }
    }

    /// Own player 1 at (100, 100), opponents 2 at (500, 100) and 3 at (100, 400), flat field.
    fn two_target_state() -> BotState {
        let mut state = flat_field_state();
        state.observe_at(
            &ServerEvent::PlayerPosition {
                player_id: 3,
                x: 100.0,
                y: 400.0,
            },
            0,
        );
        state
    }

    #[test]
    fn cached_candidate_competes_under_the_ordinary_opponent_forecast() {
        let policy = TargetingPolicy::default().with_prepared_route_samples(145);
        let mut state = two_target_state();
        state.set_player_position(2, Point { x: 100.0, y: 700.0 });
        let routes = policy.prepare_route_controls(&state, [(3, 8, -90_000)]);
        assert_eq!(routes.len(), 1);
        let (seeded, _) = policy.decide_with_cached_candidates(&state, 8.0, &routes, false, false);
        let (reused, work) =
            policy.decide_with_cached_candidates(&state, 8.0, &routes, true, false);
        assert_eq!(seeded.choice, reused.choice);
        assert_eq!(reused.choice.unwrap().predicted_victim, Some(3));
        assert!(work.reused_paths > 0);

        begin(&mut state, 2, 90.0, 30.0, 0);
        state.set_clock_ms(10);
        let ordinary = policy.decide(&state, 8.0);
        let (reused, work) =
            policy.decide_with_cached_candidates(&state, 8.0, &routes, true, false);
        assert_eq!(work.safe_wave_candidates, 0);
        assert_eq!(ordinary.choice, reused.choice);
        assert_eq!(ordinary.wait_reason, reused.wait_reason);
        assert!(
            reused
                .opponent_forecast
                .unwrap()
                .kills
                .iter()
                .any(|kill| kill.victim == 3)
        );
    }

    #[test]
    fn policy_skips_the_target_of_its_slower_shot_and_fires_at_another_player() {
        let policy = TargetingPolicy::default();
        let mut state = two_target_state();
        let baseline = policy.choose(&state, 8.0).expect("baseline");
        assert_eq!(baseline.predicted_victim, Some(3));

        // Our speed-3 shot takes about 100 ticks. A fresh speed-8 shot could
        // overtake it or hit the other player. Only the other player is eligible.
        begin(&mut state, 1, -90.0, 3.0, 0);
        state.set_clock_ms(100);
        assert!(baseline.flight_ticks < 50);
        assert_eq!(
            policy.choose(&state, 8.0).unwrap().predicted_victim,
            Some(2)
        );
        state.observe(&ServerEvent::PlayerLeave { player_id: 2 });

        let held = policy.decide(&state, 8.0);
        assert_eq!(held.choice, None);
        assert_eq!(held.wait_reason, Some(WaitReason::OwnHitPending));

        state.set_player_position(3, Point { x: 200.0, y: 400.0 });
        assert!(policy.choose(&state, 8.0).is_some());
    }

    fn own_only_policy() -> TargetingPolicy {
        TargetingPolicy::new(TargetingSettings {
            opponent_forecast: false,
            ..TargetingSettings::default()
        })
    }

    #[test]
    fn own_only_forecasts_ignore_another_players_projectile() {
        let policy = own_only_policy();
        let mut state = flat_field_state();
        state.observe_at(
            &ServerEvent::PlayerPosition {
                player_id: 9,
                x: 500.0,
                y: 700.0,
            },
            0,
        );
        state.set_clock_ms(1_500);
        let baseline = policy.choose(&state, 8.0).unwrap();
        assert_eq!(baseline.predicted_victim, Some(2));

        // Player 9's shot is still in flight and would reach player 2 before our shot.
        begin(&mut state, 9, 90.0, 7.0, 0);
        state.set_clock_ms(1_500);
        let shot = policy.choose(&state, 8.0).unwrap();
        assert_eq!(shot.predicted_victim, Some(2));
        assert_eq!(shot.velocity, baseline.velocity);
        assert_eq!(shot.angle_degrees, baseline.angle_degrees);
    }

    #[test]
    fn opponent_forecast_skips_a_victim_another_shot_kills_first() {
        let forecasting = TargetingPolicy::new(TargetingSettings {
            opponent_forecast: true,
            ..TargetingSettings::default()
        });
        let mut state = flat_field_state();
        state.set_player_position(9, Point { x: 500.0, y: 700.0 });
        // Player 9 shoots straight up at player 2, 7 units per tick: impact after 86 ticks
        // (about 2.8 s at 30.5 steps per second).
        begin(&mut state, 9, 90.0, 7.0, 0);
        // At 0.1 s our 8-unit shot reaches player 2 first: we win the race.
        state.set_clock_ms(100);
        assert_eq!(
            forecasting.choose(&state, 8.0).unwrap().predicted_victim,
            Some(2)
        );

        // At 1.5 s the slow shot lands before ours would: aim at player 9 instead.
        state.set_clock_ms(1_500);
        let decision = forecasting.decide(&state, 8.0);
        assert_eq!(decision.choice.unwrap().predicted_victim, Some(9));
        let forecast = decision.opponent_forecast.as_ref().unwrap();
        assert_eq!((forecast.shots, forecast.kills.len()), (1, 1));
        assert!(forecast.doomed_skips > 0);
        let json = decision.diagnostic_json()["opponent_forecast"].clone();
        for key in ["shots", "micros", "kills", "doomed_skips", "energy_gains"] {
            assert!(json.get(key).is_some(), "{key}");
        }
        // The switch off keeps the own-only forecast.
        let plain = own_only_policy().decide(&state, 8.0);
        assert_eq!(plain.choice.unwrap().predicted_victim, Some(2));
        assert_eq!(plain.opponent_forecast, None);

        // Player 2's return shot also lands before any shot we could fire at player 9.
        begin(&mut state, 2, -90.0, 30.0, 1_400);
        let decision = forecasting.decide(&state, 8.0);
        assert_eq!(decision.choice, None);
        assert_eq!(decision.wait_reason, Some(WaitReason::AllHitsDoomed));
    }

    #[test]
    fn opponent_forecast_adds_the_victims_earlier_kill_to_its_energy_at_impact() {
        let mut state = flat_field_state();
        state.set_player_position(9, Point { x: 500.0, y: 700.0 });
        state.observe_at(&ServerEvent::Planets { planets: vec![] }, 1_000);
        // Player 2 shoots down at player 9: 40 ticks, landing well before our shot at player 2.
        begin(&mut state, 2, -90.0, 15.0, 1_000);
        state.set_clock_ms(1_000);
        let forecasting = TargetingPolicy::new(TargetingSettings {
            opponent_forecast: true,
            ..TargetingSettings::default()
        });
        let decision = forecasting.decide(&state, 8.0);
        let forecast = decision.opponent_forecast.unwrap();
        assert_eq!(forecast.kills.len(), 1);
        let kill = forecast.kills[0];
        assert_eq!((kill.shooter, kill.victim), (2, 9));
        assert!(forecast.energy_gains > 0);
        let gained = decision.choice.unwrap();
        let plain = own_only_policy().choose(&state, 8.0).unwrap();
        assert_eq!(gained.predicted_victim, Some(2));
        assert_eq!(plain.predicted_victim, Some(2));
        let half = state.player_energy(9, kill.impact_ms as i64).unwrap() / 2.0;
        let added = gained.victim_energy.unwrap() - plain.victim_energy.unwrap();
        assert!((added - half).abs() < 1e-9, "{added} vs {half}");
    }

    #[test]
    fn a_victims_energy_gain_counts_each_death_once_and_only_for_its_first_killer() {
        let mut state = flat_field_state();
        state.set_player_position(9, Point { x: 500.0, y: 700.0 });
        state.observe_at(&ServerEvent::Planets { planets: vec![] }, 1_000);
        let kill = |shooter, impact_ms| PredictedKill {
            shooter,
            angle_degrees: 0.0,
            velocity: 10.0,
            begun_ms: 1_000,
            victim: 9,
            impact_ms,
            flight_ticks: 30,
            probability: 0.5,
        };
        let plain = state.player_energy(2, 2_000).unwrap();
        let half = state.player_energy(9, 1_500).unwrap() / 2.0;
        // Two predicted kills of the same life by player 2 pay once.
        let twice = [kill(2, 1_500.0), kill(2, 1_600.0)];
        let gained = victim_energy_at(&state, &twice, 2, 2_000.0).unwrap();
        assert!(
            (gained - plain - half).abs() < 1e-9,
            "{gained} vs {plain} + {half}"
        );
        // Player 9 dies to someone else first: player 2 gains nothing.
        let raced = [kill(2, 1_500.0), kill(1, 1_200.0)];
        assert_eq!(victim_energy_at(&state, &raced, 2, 2_000.0), Some(plain));
    }

    #[test]
    fn decisions_record_the_round_time_left_after_a_full_observed_map() {
        let mut state = flat_field_state();
        state.set_clock_ms(1_000);
        let policy = TargetingPolicy::default();
        // Joined mid-map: no estimate.
        assert_eq!(policy.decide(&state, 8.0).round_time_left_ms, None);
        // A full map observed from its boundary at 0 to its last finished shot at 50 s, then
        // the next map starts at 60 s.
        state.observe_at(&ServerEvent::Planets { planets: vec![] }, 0);
        state.observe_at(&observed_shot((900.0, 900.0), 3.0, 15), 50_000);
        state.observe_at(&ServerEvent::Planets { planets: vec![] }, 60_000);
        state.set_clock_ms(100_000);
        assert_eq!(policy.decide(&state, 8.0).round_time_left_ms, Some(10_000));
    }

    #[test]
    fn without_a_predicted_hit_a_probe_crosses_unobserved_space() {
        // At 2 energy the opponent 400 units away is out of reach: no hit is predicted.
        let state = flat_field_state();
        let probing = TargetingPolicy::new(TargetingSettings {
            information_threshold: 5.0,
            ..TargetingSettings::default()
        });
        let probe = probing.decide(&state, 2.0).choice.expect("a probe");
        assert_eq!(probe.reason, ShotReason::Information);
        assert!(probe.information_score >= 5.0);
        // Off by default: wait for energy instead.
        assert_eq!(
            TargetingPolicy::default().decide(&state, 2.0).wait_reason,
            Some(WaitReason::LowEnergy)
        );
        // Space already crossed by observed paths offers nothing new.
        let mut covered = state.clone();
        covered.covered_cells = (-30..80)
            .flat_map(|x| (-30..80).map(move |y| (x, y)))
            .collect();
        assert_eq!(
            probing.decide(&covered, 2.0).wait_reason,
            Some(WaitReason::LowEnergy)
        );
    }

    #[test]
    fn hit_ranking_can_value_the_round_leaders_bounty() {
        let mut state = two_target_state();
        state.observe_at(&ServerEvent::Planets { planets: vec![] }, 1_000);
        // Player 2 kills player 3, who respawns a little farther away: 2 leads the round.
        state.observe_at(
            &ServerEvent::ShotFin {
                player_id: 2,
                angle: 0.0,
                velocity: 5.0,
                points: vec![Point { x: 300.0, y: 400.0 }, Point { x: 102.0, y: 400.0 }],
            },
            1_500,
        );
        state.observe_at(
            &ServerEvent::PlayerPosition {
                player_id: 3,
                x: 100.0,
                y: 450.0,
            },
            1_500,
        );
        assert_eq!(state.player_bounty(2), Some(1));
        let plain = TargetingPolicy::new(TargetingSettings {
            bounty_value: 0.0,
            ..TargetingSettings::default()
        })
        .choose(&state, 8.0)
        .unwrap();
        assert_eq!(plain.predicted_victim, Some(3), "player 3 is still nearer");
        let valued = TargetingPolicy::default().choose(&state, 8.0).unwrap();
        assert_eq!(
            (valued.predicted_victim, valued.victim_bounty),
            (Some(2), Some(1))
        );
    }

    #[test]
    fn hit_ranking_values_the_energy_a_kill_transfers() {
        let mut state = two_target_state();
        state.observe_at(&ServerEvent::Planets { planets: vec![] }, 1_000);
        // Player 3 (nearer) spends most of its energy; player 2 keeps its 20.
        begin(&mut state, 3, 0.0, 15.0, 1_000);
        state.set_clock_ms(1_000);
        assert_eq!(state.player_energy(3, 1_000), Some(5.0));
        let plain = TargetingPolicy::default().choose(&state, 8.0).unwrap();
        assert_eq!(plain.predicted_victim, Some(3));
        let valued = TargetingPolicy::new(TargetingSettings {
            energy_value: 0.06,
            ..TargetingSettings::default()
        })
        .choose(&state, 8.0)
        .unwrap();
        assert_eq!(valued.predicted_victim, Some(2));
        // 20 plus the regeneration until our impact.
        assert!((20.0..26.0).contains(&valued.victim_energy.unwrap()));
    }

    #[test]
    fn the_model_ranker_reorders_the_shortlist_and_falls_back_without_features() {
        let mut state = two_target_state();
        state.set_clock_ms(1_000);
        let mut belief = MapBelief::new(PlanetMap { planets: vec![] }, None);
        belief.paths_fitted = Some(40);
        belief.residual_model = Some(ResidualModel {
            scale: 0.8,
            length: 150.0,
            white: 0.1,
            total_planets: None,
        });
        state.set_map_belief(Some(belief.clone()));
        let decide = |state: &BotState, ranker| {
            TargetingPolicy::default()
                .with_recorded_hits(usize::MAX)
                .with_ranker(ranker)
                .decide(state, 30.0)
        };
        let heuristic = decide(&state, Ranker::Heuristic);
        let reranked = decide(&state, Ranker::Model);
        assert_eq!(heuristic.rerank, None);
        let rerank = reranked.rerank.unwrap();
        let model = hit_model::HitModel::frozen();
        assert!(rerank.applied);
        assert!(heuristic.hits > model.shortlist);
        assert_eq!(rerank.shortlist, model.shortlist);

        // The shortlist is the heuristic's prefix in model-score order; the rest keep their order.
        let key = |hit: &HitSummary| (hit.velocity, hit.angle_degrees.to_bits(), hit.victim);
        let (short, rest) = reranked.top_hits.split_at(model.shortlist);
        let mut prefix: Vec<_> = heuristic.top_hits[..model.shortlist]
            .iter()
            .map(key)
            .collect();
        let mut reordered: Vec<_> = short.iter().map(key).collect();
        prefix.sort();
        reordered.sort();
        assert_eq!(prefix, reordered);
        assert_eq!(
            rest.iter().map(key).collect::<Vec<_>>(),
            heuristic.top_hits[model.shortlist..]
                .iter()
                .map(key)
                .collect::<Vec<_>>()
        );
        let settings = TargetingSettings::default();
        let score_ctx = ScoreContext::default();
        let scores: Vec<f64> = short
            .iter()
            .map(|hit| {
                let probability = hit.model_probability.unwrap();
                (hit.wait_ticks + hit.flight_ticks) as f64
                    + score_ctx.flight_and_speed_penalty(
                        hit.velocity,
                        hit.flight_ticks,
                        hit.wait_ticks,
                    )
                    - HIT_TICKS_PER_EFOLD * probability.max(model.probability_floor).ln()
            })
            .collect();
        assert!(scores.windows(2).all(|pair| pair[0] <= pair[1]));
        assert!(rest.iter().all(|hit| hit.model_probability.is_none()));
        let choice = reranked.choice.unwrap();
        assert_eq!(
            (choice.velocity, choice.angle_degrees),
            (short[0].velocity, short[0].angle_degrees)
        );
        assert_eq!(rerank.chosen_probability, short[0].model_probability);

        // The rerank sorts whatever order it gets: the shortlist reversed comes back the same.
        let mut reversed: Vec<ShotChoice> = short
            .iter()
            .rev()
            .map(|hit| ShotChoice {
                velocity: hit.velocity,
                angle_degrees: hit.angle_degrees,
                predicted_victim: Some(hit.victim),
                flight_ticks: hit.flight_ticks,
                wait_ticks: hit.wait_ticks,
                miss_distance: hit.miss_distance,
                ..test_choice()
            })
            .collect();
        let players = state
            .player_positions()
            .iter()
            .map(|(&id, p)| (id, Vec2::new(f64::from(p.x), f64::from(p.y))))
            .collect::<Vec<_>>();
        let context = hit_model::Context {
            map: &PlanetMap { planets: vec![] },
            correction: None,
            world: WorldParameters::default(),
            own: 1,
            launch: &state.player_positions()[&1],
            roster: &players,
            covered: &BTreeSet::new(),
            max_samples: settings.max_simulation_ticks,
            target_radius: settings.target_radius,
            noise_scale: 0.8,
            paths_fitted: 40,
        };
        let (again, probabilities) = model.rerank(&mut reversed, &context, |hit| {
            time_and_reward_score_with_context(hit, &settings, score_ctx)
        });
        assert!(again.applied);
        assert_eq!(
            reversed
                .iter()
                .map(|hit| (
                    hit.velocity,
                    hit.angle_degrees.to_bits(),
                    hit.predicted_victim.unwrap()
                ))
                .collect::<Vec<_>>(),
            short.iter().map(key).collect::<Vec<_>>()
        );
        assert_eq!(
            probabilities.into_iter().map(Some).collect::<Vec<_>>(),
            short
                .iter()
                .map(|hit| hit.model_probability)
                .collect::<Vec<_>>()
        );

        // Without the belief's residual model the features are unavailable: heuristic order.
        belief.residual_model = None;
        state.set_map_belief(Some(belief));
        let fallback = decide(&state, Ranker::Model);
        assert!(!fallback.rerank.unwrap().applied);
        assert_eq!(fallback.choice, heuristic.choice);
        assert_eq!(fallback.top_hits, heuristic.top_hits);
    }

    #[test]
    fn the_model_ranker_composes_with_centring_and_opponent_forecasts() {
        let mut state = two_target_state();
        state.set_clock_ms(1_000);
        let mut belief = MapBelief::new(PlanetMap { planets: vec![] }, None);
        belief.paths_fitted = Some(40);
        belief.residual_model = Some(ResidualModel {
            scale: 0.8,
            length: 150.0,
            white: 0.1,
            total_planets: None,
        });
        state.set_map_belief(Some(belief));
        let decision = TargetingPolicy::new(TargetingSettings {
            centre_hits: true,
            opponent_forecast: true,
            ..TargetingSettings::default()
        })
        .with_ranker(Ranker::Model)
        .decide(&state, 30.0);
        assert!(decision.rerank.unwrap().applied);
        assert!(decision.opponent_forecast.is_some());
        // Centring starts from the hit the rerank put first.
        let centring = decision.centring.unwrap();
        assert_eq!(
            centring.from_angle_degrees,
            decision.top_hits[0].angle_degrees
        );
        assert_eq!(
            decision.choice.unwrap().velocity,
            decision.top_hits[0].velocity
        );
    }

    #[test]
    fn flight_paths_cache_matches_fresh_opponent_forecast_across_decisions_and_belief_changes() {
        let mut state = BotState::default();
        state.observe_at(&ServerEvent::OwnId { player_id: 1 }, 1_000);
        state.observe_at(
            &ServerEvent::PlayerPosition {
                player_id: 1,
                x: 100.0,
                y: 100.0,
            },
            1_000,
        );
        state.observe_at(
            &ServerEvent::PlayerPosition {
                player_id: 2,
                x: 300.0,
                y: 100.0,
            },
            1_000,
        );
        state.observe_at(
            &ServerEvent::PlayerPosition {
                player_id: 3,
                x: 100.0,
                y: 260.0,
            },
            1_000,
        );
        state.observe_at(
            &ServerEvent::ShotBegin {
                player_id: 3,
                angle: 38.6598,
                velocity: 10.0,
            },
            1_000,
        );
        // Add a debris burst from player 3 to confirm debris is cached too.
        state.observe_at(
            &ServerEvent::ShotBegin {
                player_id: 3,
                angle: 0.125,
                velocity: 3.0,
            },
            1_020,
        );
        state.set_map_belief(Some(MapBelief::new(
            PlanetMap {
                planets: vec![crate::protocol::Planet {
                    x: 500.0,
                    y: 400.0,
                    radius: 25.0,
                    mass: 2000.0,
                }],
            },
            None,
        )));
        let policy = TargetingPolicy::new(TargetingSettings {
            opponent_forecast: true,
            ..TargetingSettings::default()
        });
        let mut cache = FlightPaths::default();
        for clock in [1_050, 1_150, 1_250] {
            state.set_clock_ms(clock);
            let fresh = policy.decide(&state, 20.0);
            let cached = policy.decide_with_flight_paths(&state, 20.0, &mut cache);
            assert_eq!(cached.choice, fresh.choice);
            assert_eq!(cached.wait_reason, fresh.wait_reason);
            assert_eq!(cached.own_doom, fresh.own_doom);
            let cf = cached.opponent_forecast.as_ref().unwrap();
            let ff = fresh.opponent_forecast.as_ref().unwrap();
            assert_eq!(cf.shots, ff.shots);
            assert_eq!(cf.kills, ff.kills);
            assert_eq!(cf.doomed_skips, ff.doomed_skips);
            assert_eq!(cf.energy_gains, ff.energy_gains);
            assert_eq!(cache.len(), 2);
        }

        // Changing the belief invalidates cached flight paths and still matches fresh exactly.
        state.set_map_belief(Some(MapBelief::new(
            PlanetMap {
                planets: vec![crate::protocol::Planet {
                    x: 200.0,
                    y: 180.0,
                    radius: 22.0,
                    mass: 3000.0,
                }],
            },
            None,
        )));
        state.set_clock_ms(1_300);
        let fresh = policy.decide(&state, 20.0);
        let cached = policy.decide_with_flight_paths(&state, 20.0, &mut cache);
        assert_eq!(cached.choice, fresh.choice);
        assert_eq!(
            cached.opponent_forecast.as_ref().unwrap().kills,
            fresh.opponent_forecast.as_ref().unwrap().kills
        );
        assert_eq!(
            cached.opponent_forecast.as_ref().unwrap().doomed_skips,
            fresh.opponent_forecast.as_ref().unwrap().doomed_skips
        );
    }

    #[test]
    fn excess_speed_curb_conserves_energy_except_when_doomed_or_round_ending() {
        let mut state = straight_line_state(&[(2, 0.0, 260.0)]);
        state.set_map_belief(Some(MapBelief::new(PlanetMap { planets: vec![] }, None)));
        state.set_clock_ms(1_000);
        let policy = TargetingPolicy::default();
        let normal = policy.choose(&state, 35.0).unwrap();
        assert!(
            normal.velocity <= 16,
            "normal state should curb high-speed dump, got v={}",
            normal.velocity
        );

        // Imminent lethal shot at us: disable energy conservation and shoot fast before dying.
        let mut doomed = state.clone();
        doomed.set_player_position(3, Point { x: 100.0, y: 200.0 });
        begin(&mut doomed, 3, 90.0, 10.0, 1_000);
        doomed.set_clock_ms(1_000);
        let fast_doomed = policy.choose(&doomed, 35.0).unwrap();
        assert!(
            fast_doomed.velocity > normal.velocity,
            "doomed state should spend energy freely: doomed v={} vs normal v={}",
            fast_doomed.velocity,
            normal.velocity
        );

        // Final 2 seconds of round: disable energy conservation and spend before the buzzer.
        let mut ending = state;
        ending.observe_at(&ServerEvent::Planets { planets: vec![] }, 0);
        ending.observe_at(&observed_shot((900.0, 900.0), 3.0, 15), 40_000);
        ending.observe_at(&ServerEvent::Planets { planets: vec![] }, 50_000);
        ending.set_map_belief(Some(MapBelief::new(PlanetMap { planets: vec![] }, None)));
        ending.set_player_position(1, Point { x: 100.0, y: 100.0 });
        ending.set_player_position(2, Point { x: 360.0, y: 100.0 });
        ending.set_clock_ms(88_000); // 2_000 ms left
        let fast_ending = policy.choose(&ending, 35.0).unwrap();
        assert!(
            fast_ending.velocity > normal.velocity,
            "round-ending state should spend energy freely: ending v={} vs normal v={}",
            fast_ending.velocity,
            normal.velocity
        );
    }

    #[test]
    fn round_end_deadline_prefers_a_shot_that_arrives_before_the_buzzer() {
        let mut state = straight_line_state(&[(2, 0.0, 720.0)]);
        state.observe_at(&ServerEvent::Planets { planets: vec![] }, 0);
        state.observe_at(&observed_shot((900.0, 900.0), 3.0, 15), 40_000);
        state.observe_at(&ServerEvent::Planets { planets: vec![] }, 50_000);
        state.set_map_belief(Some(MapBelief::new(PlanetMap { planets: vec![] }, None)));
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        state.set_player_position(2, Point { x: 820.0, y: 100.0 });
        // 1,600 ms left (~49 ticks at default 30.5 step/s): v=10 takes 72 ticks (>2,360ms, misses buzzer),
        // while v=20 takes 36 ticks (~1,180ms, lands before buzzer).
        state.set_clock_ms(88_400);
        let shot = TargetingPolicy::default().choose(&state, 25.0).unwrap();
        assert!(
            shot.velocity >= 16 && shot.flight_ticks <= 50,
            "expected a shot arriving before round end, got {shot:?}"
        );
    }

    #[test]
    fn doomed_hits_do_not_crowd_out_live_hits_from_the_model_shortlist() {
        let mut state = straight_line_state(&[(2, 0.0, 200.0), (3, 180.0, 600.0)]);
        // Put player 4 directly below player 2 so its shot kills player 2 in 5 ticks.
        state.set_player_position(4, Point { x: 300.0, y: 200.0 });
        begin(&mut state, 4, 90.0, 20.0, 1_000);
        state.set_clock_ms(1_010);
        let mut belief = MapBelief::new(PlanetMap { planets: vec![] }, None);
        belief.paths_fitted = Some(40);
        belief.residual_model = Some(ResidualModel {
            scale: 0.8,
            length: 150.0,
            white: 0.1,
            total_planets: None,
        });
        state.set_map_belief(Some(belief));
        let decision = TargetingPolicy::default()
            .with_ranker(Ranker::Model)
            .decide(&state, 20.0);
        let victim = decision.choice.unwrap().predicted_victim;
        assert_ne!(victim, Some(2), "doomed victim 2 must be skipped");
        let rerank = decision.rerank.unwrap();
        assert!(rerank.applied);
        assert!(
            rerank.chosen_probability.is_some(),
            "live target must be scored by the model shortlist even when a closer target is doomed"
        );
    }
}

mod prepared;
pub(crate) use prepared::VERIFICATION_AGE as ROUTE_VERIFICATION_AGE;
pub use prepared::{PreparedRoute, VerificationTiming, VerifiedRoutes};
#[test]
fn direct_reaim_uses_a_rounded_bearing_for_a_short_clear_hit() {
    let mut state = BotState::default();
    state.observe(&ServerEvent::OwnId { player_id: 1 });
    state.set_player_position(1, Point { x: 100.0, y: 100.0 });
    state.set_player_position(2, Point { x: 200.0, y: 115.0 });
    let decision = TargetingPolicy::new(TargetingSettings {
        reaim_search: ReaimSearch::Bearing,
        ..TargetingSettings::default()
    })
    .decide(&state, 10.0);
    let shot = decision.choice.expect("clear short shot");
    assert_eq!(shot.predicted_victim, Some(2));
    assert!((shot.angle_degrees + 8.531).abs() <= 0.001);
}
