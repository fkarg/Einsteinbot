//! Shots in flight: whom they will hit and when, and the doomed-target race rule.
//!
//! NewtonWars announces a shot with `ShotBegin` (shooter, angle, velocity) and streams no
//! positions until `ShotFin`. A shot launched from a known position is simulated on the current
//! map belief to predict whom it kills and when. Targeting uses that to avoid aiming at a player
//! another shot (ours included) will kill before our shot arrives.

use crate::estimator::ResidualCorrection;
use crate::map::{PlanetMap, Vec2};
use crate::players::is_debris;
use crate::protocol::{Planet, Point};
use crate::simulation::{
    ProjectilePath, ShotObservation, WorldParameters, simulate_first_future_hit,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// Server steps per second (one path point per step) until measured from this connection's
/// begin/finish pairs. Local servers run about 30.5 (captures 53-58); upstream nominally 60.
pub const DEFAULT_STEP_RATE: f64 = 30.5;
/// Shot slots per player on the server (`numShots`, default 16): the 17th shot of a player
/// reuses the slot of its 16th-last one, which silently drops that shot if still in flight.
pub const SHOT_SLOTS: u64 = 16;
// A path stores 25 f64 positions per tick by default. Fall back for very long horizons
// rather than retaining their entire history in the worker cache.
const MAX_CACHED_SAMPLES: usize = 600;
/// Delay from a targeting decision to our shot's launch (commands, one server step).
pub const FIRE_LATENCY_MS: f64 = 60.0;

/// A shot that began but has not finished yet.
#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct InFlightShot {
    pub player_id: u32,
    /// The shooter's tracked position when the begin event arrived (`None` when unknown).
    pub launch: Option<Point>,
    pub velocity: f64,
    pub angle_degrees: f64,
    /// Local receive time of `ShotBegin` (unix ms); `None` for shots observed without a clock.
    #[serde(default)]
    pub begun_ms: Option<i64>,
    /// The shooter's begin count when this shot began (slot reuse, see `SHOT_SLOTS`).
    #[serde(default)]
    pub ordinal: u64,
}

/// A player an in-flight shot is predicted to kill.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct PredictedKill {
    pub shooter: u32,
    /// The in-flight shot (with `shooter`, its identity in `ShotBegin`).
    pub angle_degrees: f64,
    pub velocity: f64,
    pub begun_ms: i64,
    pub victim: u32,
    /// Predicted impact time (unix ms, local clock).
    pub impact_ms: f64,
    /// Predicted ticks from launch to impact.
    pub flight_ticks: usize,
    /// Heuristic chance that the prediction comes true (`kill_probability`).
    pub probability: f64,
}

/// Chance that a shot our map predicts to hit really kills, by predicted flight ticks: map error
/// grows along the path. Recalibrated (P24) on captures 53 and 55-68 (54 duplicates 53/55;
/// 69-71 held out): in-flight shots predicted to hit on the recorded belief, outcome from the
/// recorded events; pooled 0-39 ticks 268 of 375, 40-59 145 of 253, 60-79 68 of 185, 80-99
/// 37 of 146, 100-119 12 of 115, 120+ 10 of 191 (held out: 0.78, 0.65, 0.50, 0.35, 0.21,
/// 0.05). A heuristic, not a calibrated posterior.
pub fn kill_probability(flight_ticks: usize) -> f64 {
    match flight_ticks {
        0..=39 => 0.72,
        40..=59 => 0.57,
        60..=79 => 0.37,
        80..=99 => 0.25,
        100..=119 => 0.1,
        _ => 0.05,
    }
}

/// Gravity integration depends on the launch, not on the receiving bot's clock
/// or the server slot that currently holds the projectile.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct FlightKey {
    launch: [u32; 2],
    angle: u64,
    velocity: u64,
}

impl FlightKey {
    fn of_any(shot: &InFlightShot) -> Option<Self> {
        let launch = shot.launch.as_ref()?;
        Some(Self {
            launch: [launch.x.to_bits(), launch.y.to_bits()],
            angle: shot.angle_degrees.to_bits(),
            velocity: shot.velocity.to_bits(),
        })
    }

    fn of_deliberate(shot: &InFlightShot) -> Option<Self> {
        if is_debris(shot.angle_degrees, shot.velocity) {
            return None;
        }
        Self::of_any(shot)
    }
}

#[derive(Clone)]
struct FlightField {
    planets: Vec<Planet>,
    correction: Option<ResidualCorrection>,
    world: WorldParameters,
}

impl FlightField {
    fn matches(
        &self,
        map: &PlanetMap,
        correction: Option<&ResidualCorrection>,
        world: WorldParameters,
    ) -> bool {
        self.world == world
            && self.planets == map.planets
            && match (self.correction.as_ref(), correction) {
                (None, None) => true,
                (Some(a), Some(b)) => a.same_field(b),
                _ => false,
            }
    }
}

/// Exact paths for one physics publication, cached across targeting decisions.
#[derive(Clone, Default)]
pub struct FlightPaths {
    field: Option<FlightField>,
    paths: BTreeMap<FlightKey, Arc<ProjectilePath>>,
}

impl FlightPaths {
    pub fn clear(&mut self) {
        self.field = None;
        self.paths.clear();
    }

    pub fn len(&self) -> usize {
        self.paths.len()
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    fn get(&self, shot: &InFlightShot) -> Option<&ProjectilePath> {
        self.paths.get(&FlightKey::of_any(shot)?).map(Arc::as_ref)
    }

    fn sync_field(
        &mut self,
        map: &PlanetMap,
        correction: Option<&ResidualCorrection>,
        world: WorldParameters,
    ) {
        if let Some(field) = &mut self.field
            && field.matches(map, correction, world)
        {
            if let (Some(stored), Some(incoming)) = (&mut field.correction, correction)
                && !stored.ptr_eq(incoming)
            {
                *stored = incoming.clone();
            }
            return;
        }
        self.paths.clear();
        self.field = Some(FlightField {
            planets: map.planets.clone(),
            correction: correction.cloned(),
            world,
        });
    }

    /// Synchronize the cache to `(map, correction, world)` and prune shots no longer in flight.
    pub(crate) fn prepare_for(
        &mut self,
        map: &PlanetMap,
        correction: Option<&ResidualCorrection>,
        world: WorldParameters,
        active_shots: &[InFlightShot],
    ) {
        self.sync_field(map, correction, world);
        if self.paths.is_empty() {
            return;
        }
        if active_shots.is_empty() {
            self.paths.clear();
            return;
        }
        let active: BTreeSet<_> = active_shots.iter().filter_map(FlightKey::of_any).collect();
        self.paths.retain(|key, _| active.contains(key));
    }

    /// Predict future kills for `shots`, pruning to `active_shots` and reusing cached paths.
    #[allow(clippy::too_many_arguments)]
    pub fn predict_kills(
        &mut self,
        map: &PlanetMap,
        correction: Option<&ResidualCorrection>,
        active_shots: &[InFlightShot],
        shots: &[InFlightShot],
        players: &[(u32, Vec2)],
        now_ms: i64,
        step_rate: f64,
        world: WorldParameters,
        horizon_ticks: usize,
        player_radius: f64,
    ) -> Vec<PredictedKill> {
        self.prepare_for(map, correction, world, active_shots);
        predict_kills_cached(
            map,
            correction,
            shots,
            players,
            now_ms,
            step_rate,
            world,
            |_| horizon_ticks,
            player_radius,
            self,
        )
    }

    /// Fill a short batch from the current deliberate launches, favouring the newest.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn refresh(
        &mut self,
        shots: &[InFlightShot],
        map: &PlanetMap,
        correction: Option<&ResidualCorrection>,
        now_ms: i64,
        step_rate: f64,
        world: WorldParameters,
        horizon_ticks: usize,
        max_paths: usize,
    ) {
        self.sync_field(map, correction, world);
        let active: BTreeSet<_> = shots.iter().filter_map(FlightKey::of_deliberate).collect();
        self.paths.retain(|key, _| active.contains(key));
        let ms_per_tick = 1000.0 / step_rate;
        let mut built = 0;
        for shot in shots.iter().rev() {
            let (Some(key), Some(launch), Some(begun_ms)) =
                (FlightKey::of_deliberate(shot), &shot.launch, shot.begun_ms)
            else {
                continue;
            };
            let elapsed = ((now_ms - begun_ms).max(0) as f64 / ms_per_tick).floor() as usize;
            let needed = (elapsed + horizon_ticks + 2).min(2000);
            if self.paths.get(&key).is_some_and(|path| path.covers(needed)) {
                continue;
            }
            if needed > MAX_CACHED_SAMPLES {
                continue;
            }
            let samples = (needed + (step_rate * 0.5).ceil() as usize).min(MAX_CACHED_SAMPLES);
            if let Some(path) = ProjectilePath::integrate(
                map,
                correction,
                &observation(shot, launch.clone()),
                world,
                samples,
                &[],
                0.0,
            ) {
                self.paths.insert(key, Arc::new(path));
            }
            built += 1;
            if built == max_paths {
                break;
            }
        }
    }
}

fn observation(shot: &InFlightShot, launch: Point) -> ShotObservation {
    ShotObservation {
        player_id: shot.player_id,
        angle_degrees: shot.angle_degrees,
        velocity: shot.velocity,
        points: vec![launch],
    }
}

/// Predict whom each in-flight shot kills, for impacts still in the future at `now_ms`.
/// Shots with an unknown launch or begin time are skipped (they cannot be placed). Players are
/// the latest known positions; a collision the map predicts for the past did not happen, so
/// that player is ignored for the shot.
#[allow(clippy::too_many_arguments)]
pub fn predict_kills(
    map: &PlanetMap,
    correction: Option<&ResidualCorrection>,
    shots: &[InFlightShot],
    players: &[(u32, Vec2)],
    now_ms: i64,
    step_rate: f64,
    world: WorldParameters,
    horizon_ticks: usize,
    player_radius: f64,
) -> Vec<PredictedKill> {
    predict_kills_with_paths(
        map,
        correction,
        shots,
        players,
        now_ms,
        step_rate,
        world,
        |_| horizon_ticks,
        player_radius,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn predict_kills_with_paths(
    map: &PlanetMap,
    correction: Option<&ResidualCorrection>,
    shots: &[InFlightShot],
    players: &[(u32, Vec2)],
    now_ms: i64,
    step_rate: f64,
    world: WorldParameters,
    horizon_ticks: impl Fn(&InFlightShot) -> usize + Sync,
    player_radius: f64,
    paths: Option<&FlightPaths>,
) -> Vec<PredictedKill> {
    let ms_per_tick = 1000.0 / step_rate;
    let predict_one = |shot: &InFlightShot| -> Option<PredictedKill> {
        let launch = shot.launch.as_ref()?;
        let begun_ms = shot.begun_ms?;
        let elapsed_ticks = ((now_ms - begun_ms).max(0) as f64 / ms_per_tick).floor() as usize;
        let max_samples = (elapsed_ticks + horizon_ticks(shot) + 2).min(2000);
        let cached = paths
            .and_then(|paths| paths.get(shot))
            .filter(|path| path.covers(max_samples));
        let (victim, flight_ticks) = match cached {
            Some(path) => path.first_future_hit(
                shot.player_id,
                players,
                player_radius,
                max_samples,
                begun_ms,
                now_ms,
                ms_per_tick,
            )?,
            None => simulate_first_future_hit(
                map,
                correction,
                shot.player_id,
                launch,
                shot.velocity,
                shot.angle_degrees,
                world,
                max_samples,
                players,
                player_radius,
                begun_ms,
                now_ms,
                ms_per_tick,
            )?,
        };
        let impact_ms = begun_ms as f64 + flight_ticks as f64 * ms_per_tick;
        Some(PredictedKill {
            shooter: shot.player_id,
            angle_degrees: shot.angle_degrees,
            velocity: shot.velocity,
            begun_ms,
            victim,
            impact_ms,
            flight_ticks,
            probability: kill_probability(flight_ticks),
        })
    };
    shots.iter().filter_map(predict_one).collect()
}

/// Predict future kills while populating and reusing `cache` for both deliberate and debris shots.
#[allow(clippy::too_many_arguments)]
pub(crate) fn predict_kills_cached(
    map: &PlanetMap,
    correction: Option<&ResidualCorrection>,
    shots: &[InFlightShot],
    players: &[(u32, Vec2)],
    now_ms: i64,
    step_rate: f64,
    world: WorldParameters,
    horizon_ticks: impl Fn(&InFlightShot) -> usize,
    player_radius: f64,
    cache: &mut FlightPaths,
) -> Vec<PredictedKill> {
    if shots.is_empty() || players.is_empty() {
        return Vec::new();
    }
    cache.sync_field(map, correction, world);
    let ms_per_tick = 1000.0 / step_rate;
    shots
        .iter()
        .filter_map(|shot| {
            let launch = shot.launch.as_ref()?;
            let begun_ms = shot.begun_ms?;
            if !players.iter().any(|&(id, _)| id == shot.player_id) {
                return None;
            }
            let elapsed_ticks = ((now_ms - begun_ms).max(0) as f64 / ms_per_tick).floor() as usize;
            let max_samples = (elapsed_ticks + horizon_ticks(shot) + 2).min(2000);
            let key = FlightKey::of_any(shot)?;
            if max_samples <= MAX_CACHED_SAMPLES {
                match cache.paths.get_mut(&key) {
                    Some(path) if path.covers(max_samples) => {}
                    Some(path) => {
                        let _ = Arc::make_mut(path).extend(map, correction, world, max_samples);
                    }
                    None => {
                        if let Some(path) = ProjectilePath::integrate(
                            map,
                            correction,
                            &observation(shot, launch.clone()),
                            world,
                            max_samples,
                            &[],
                            0.0,
                        ) {
                            cache.paths.insert(key, Arc::new(path));
                        }
                    }
                }
            }
            let (victim, flight_ticks) = match cache
                .paths
                .get(&key)
                .filter(|path| path.covers(max_samples))
            {
                Some(path) => path.first_future_hit(
                    shot.player_id,
                    players,
                    player_radius,
                    max_samples,
                    begun_ms,
                    now_ms,
                    ms_per_tick,
                )?,
                None => simulate_first_future_hit(
                    map,
                    correction,
                    shot.player_id,
                    launch,
                    shot.velocity,
                    shot.angle_degrees,
                    world,
                    max_samples,
                    players,
                    player_radius,
                    begun_ms,
                    now_ms,
                    ms_per_tick,
                )?,
            };
            let impact_ms = begun_ms as f64 + flight_ticks as f64 * ms_per_tick;
            Some(PredictedKill {
                shooter: shot.player_id,
                angle_degrees: shot.angle_degrees,
                velocity: shot.velocity,
                begun_ms,
                victim,
                impact_ms,
                flight_ticks,
                probability: kill_probability(flight_ticks),
            })
        })
        .collect()
}

/// Chance that `victim` is killed by one of `kills` before `our_impact_ms` (the race rule:
/// kills predicted after our impact do not count). Independent shots combine as
/// 1 - prod(1 - p).
pub fn doom_probability(kills: &[PredictedKill], victim: u32, our_impact_ms: f64) -> f64 {
    1.0 - kills
        .iter()
        .filter(|kill| kill.victim == victim && kill.impact_ms < our_impact_ms)
        .map(|kill| 1.0 - kill.probability)
        .product::<f64>()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kill(victim: u32, impact_ms: f64, probability: f64) -> PredictedKill {
        PredictedKill {
            shooter: 7,
            angle_degrees: 0.0,
            velocity: 5.0,
            begun_ms: 0,
            victim,
            impact_ms,
            flight_ticks: 30,
            probability,
        }
    }

    #[test]
    fn a_victim_is_doomed_only_by_kills_that_land_before_our_shot() {
        let kills = [kill(2, 1_000.0, 0.8), kill(3, 500.0, 0.6)];
        // Our shot lands after the in-flight one: the target will already be gone.
        assert!((doom_probability(&kills, 2, 1_200.0) - 0.8).abs() < 1e-12);
        // Our shot lands first: we win the race and the target is not doomed for us.
        assert_eq!(doom_probability(&kills, 2, 900.0), 0.0);
        // Other victims' threats do not count.
        assert_eq!(doom_probability(&[kill(3, 500.0, 0.6)], 2, 2_000.0), 0.0);
        // Two independent threats combine.
        let both = [kill(2, 100.0, 0.5), kill(2, 200.0, 0.5)];
        assert!((doom_probability(&both, 2, 1_000.0) - 0.75).abs() < 1e-12);
    }

    fn straight_shot(begun_ms: Option<i64>) -> InFlightShot {
        InFlightShot {
            player_id: 1,
            launch: Some(Point { x: 100.0, y: 100.0 }),
            velocity: 10.0,
            angle_degrees: 0.0,
            begun_ms,
            ordinal: 1,
        }
    }

    #[test]
    fn debris_does_not_use_the_flight_cache_budget_but_can_still_threaten_a_player() {
        let map = PlanetMap { planets: vec![] };
        let world = WorldParameters::default();
        let deliberate = InFlightShot {
            velocity: 3.0,
            ..straight_shot(Some(0))
        };
        let debris = InFlightShot {
            angle_degrees: 0.125,
            ordinal: 2,
            ..deliberate.clone()
        };
        let shots = [deliberate, debris];
        let mut paths = FlightPaths::default();
        paths.refresh(&shots, &map, None, 0, 30.0, world, 70, 1);
        // The newer debris would take the only slot in this batch.
        assert!(paths.get(&shots[0]).is_some());
        assert_eq!(paths.paths.len(), 1);
        let players = [(1, Vec2::new(100.0, 100.0)), (2, Vec2::new(310.0, 100.0))];
        let predict = |paths| {
            predict_kills_with_paths(
                &map,
                None,
                &shots,
                &players,
                0,
                30.0,
                world,
                |_| 70,
                4.0,
                paths,
            )
        };
        let kills = predict(Some(&paths));
        assert_eq!(kills, predict(None));
        assert_eq!(
            kills
                .iter()
                .map(|kill| (kill.angle_degrees, kill.victim))
                .collect::<Vec<_>>(),
            [(0.0, 2), (0.125, 2)]
        );
    }

    #[test]
    fn cached_paths_match_fresh_prediction_across_clocks_rosters_and_missing_shots() {
        let map = PlanetMap { planets: vec![] };
        let world = WorldParameters::default();
        let mut shots = vec![straight_shot(Some(0))];
        let mut paths = FlightPaths::default();
        paths.refresh(&shots, &map, None, 0, 30.0, world, 70, 4);
        assert!(paths.get(&shots[0]).unwrap().covers(70));
        // The same launch announced on a different connection has a different
        // clock and slot counter, but can reuse the physical trajectory.
        let mut same_launch = shots[0].clone();
        same_launch.begun_ms = Some(18);
        same_launch.ordinal = 41;
        assert!(paths.get(&same_launch).is_some());
        let mut newer = straight_shot(Some(50));
        newer.ordinal = 2;
        newer.velocity = 12.0;
        shots.push(newer);
        let src = (1, Vec2::new(100.0, 100.0));
        let moved = (1, Vec2::new(205.0, 104.0));
        let near = (3, Vec2::new(150.0, 100.0));
        let far = (2, Vec2::new(300.0, 100.0));
        for players in [[src, near, far], [near, moved, far], [far, moved, near]] {
            for (now, rate, horizon) in [
                (0, 30.0, 3),
                (200, 30.0, 40),
                (300, 30.0, 40),
                (1_500, 60.0, 97),
            ] {
                let predict = |paths| {
                    predict_kills_with_paths(
                        &map,
                        None,
                        &shots,
                        &players,
                        now,
                        rate,
                        world,
                        |_| horizon,
                        4.0,
                        paths,
                    )
                };
                assert_eq!(
                    predict(Some(&paths)),
                    predict(None),
                    "{players:?} {now} {rate}"
                );
            }
        }
        let race = predict_kills_with_paths(
            &map,
            None,
            &shots,
            &[src, near, far],
            300,
            30.0,
            world,
            |_| 40,
            4.0,
            Some(&paths),
        );
        assert_eq!(
            race.iter().map(|shot| shot.victim).collect::<Vec<_>>(),
            [2, 2]
        );
    }

    #[test]
    fn an_in_flight_shot_is_predicted_to_kill_the_player_on_its_path_at_its_impact_time() {
        let players = [(1, Vec2::new(100.0, 100.0)), (2, Vec2::new(300.0, 100.0))];
        let empty = PlanetMap { planets: vec![] };
        let predict = |shot: InFlightShot, now_ms: i64| {
            predict_kills(
                &empty,
                None,
                &[shot],
                &players,
                now_ms,
                30.0,
                WorldParameters::default(),
                180,
                4.0,
            )
        };
        // 10 units per tick, the player's disk starts 196 units out: impact at tick 20.
        let kills = predict(straight_shot(Some(0)), 100);
        assert_eq!(kills.len(), 1);
        assert_eq!((kills[0].shooter, kills[0].victim), (1, 2));
        assert_eq!(kills[0].flight_ticks, 20);
        assert!((kills[0].impact_ms - 20.0 * 1000.0 / 30.0).abs() < 1e-9);

        // A player who respawned onto the part already flown does not stop the prediction.
        let respawned = [
            (1, Vec2::new(100.0, 100.0)),
            (3, Vec2::new(150.0, 100.0)),
            (2, Vec2::new(300.0, 100.0)),
        ];
        let kills = predict_kills(
            &empty,
            None,
            &[straight_shot(Some(0))],
            &respawned,
            300,
            30.0,
            WorldParameters::default(),
            180,
            4.0,
        );
        assert_eq!(
            kills.iter().map(|kill| kill.victim).collect::<Vec<_>>(),
            [2]
        );

        // After the predicted impact the shot no longer threatens anyone.
        assert!(predict(straight_shot(Some(0)), 1_000).is_empty());
        // A shot without a begin time cannot be placed in time.
        assert!(predict(straight_shot(None), 100).is_empty());
    }

    #[test]
    fn predict_kills_cached_matches_fresh_across_deliberate_debris_and_belief_changes() {
        let map_a = PlanetMap {
            planets: vec![crate::protocol::Planet {
                x: 350.0,
                y: 220.0,
                radius: 24.0,
                mass: 1800.0,
            }],
        };
        let map_b = PlanetMap {
            planets: vec![crate::protocol::Planet {
                x: 350.0,
                y: 160.0,
                radius: 24.0,
                mass: 2400.0,
            }],
        };
        let world = WorldParameters::default();
        let shots = vec![
            InFlightShot {
                player_id: 1,
                launch: Some(Point { x: 100.0, y: 100.0 }),
                velocity: 10.0,
                angle_degrees: 0.0,
                begun_ms: Some(1_000),
                ordinal: 1,
            },
            InFlightShot {
                player_id: 2,
                launch: Some(Point { x: 500.0, y: 100.0 }),
                velocity: 3.0,
                angle_degrees: -179.875,
                begun_ms: Some(1_050),
                ordinal: 2,
            },
            InFlightShot {
                player_id: 2,
                launch: Some(Point { x: 500.0, y: 100.0 }),
                velocity: 3.0,
                angle_degrees: 15.125,
                begun_ms: Some(1_050),
                ordinal: 3,
            },
        ];
        let mut cache = FlightPaths::default();
        for (now_ms, players) in [
            (
                1_100,
                vec![
                    (1, Vec2::new(100.0, 100.0)),
                    (2, Vec2::new(500.0, 100.0)),
                    (3, Vec2::new(280.0, 100.0)),
                ],
            ),
            (
                1_300,
                vec![
                    (1, Vec2::new(100.0, 100.0)),
                    (2, Vec2::new(500.0, 100.0)),
                    (3, Vec2::new(260.0, 100.0)),
                ],
            ),
            (
                1_600,
                vec![
                    (1, Vec2::new(100.0, 100.0)),
                    (2, Vec2::new(500.0, 100.0)),
                    (3, Vec2::new(400.0, 100.0)),
                ],
            ),
        ] {
            cache.prepare_for(&map_a, None, world, &shots);
            let cached = predict_kills_cached(
                &map_a,
                None,
                &shots,
                &players,
                now_ms,
                30.5,
                world,
                |_| 180,
                4.0,
                &mut cache,
            );
            let fresh = predict_kills(
                &map_a, None, &shots, &players, now_ms, 30.5, world, 180, 4.0,
            );
            assert_eq!(cached, fresh);
            assert_eq!(cache.len(), 3, "deliberate and debris shots stay cached");
        }

        // Pruning drops finished shots cleanly.
        cache.prepare_for(&map_a, None, world, &shots[..1]);
        assert_eq!(cache.len(), 1);

        // Changing planets invalidates cached paths cleanly.
        let players = vec![
            (1, Vec2::new(100.0, 100.0)),
            (2, Vec2::new(500.0, 100.0)),
            (3, Vec2::new(280.0, 100.0)),
        ];
        cache.prepare_for(&map_b, None, world, &shots);
        assert!(cache.is_empty(), "planet map change must invalidate cache");
        let cached = predict_kills_cached(
            &map_b,
            None,
            &shots,
            &players,
            1_100,
            30.5,
            world,
            |_| 180,
            4.0,
            &mut cache,
        );
        let fresh = predict_kills(&map_b, None, &shots, &players, 1_100, 30.5, world, 180, 4.0);
        assert_eq!(cached, fresh);
        assert_eq!(cache.len(), 3);
    }

    #[test]
    fn incremental_path_extension_matches_fresh_integration_across_advancing_horizons() {
        let map = PlanetMap {
            planets: (0..10)
                .map(|i| crate::protocol::Planet {
                    x: 220.0 + i as f64 * 150.0,
                    y: 250.0 + (i % 3) as f64 * 220.0,
                    radius: 22.0,
                    mass: 1600.0 + i as f64 * 120.0,
                })
                .collect(),
        };
        let world = WorldParameters::default();
        let shots = vec![
            InFlightShot {
                player_id: 1,
                launch: Some(Point { x: 100.0, y: 120.0 }),
                velocity: 6.0,
                angle_degrees: -15.0,
                begun_ms: Some(1_000),
                ordinal: 1,
            },
            InFlightShot {
                player_id: 2,
                launch: Some(Point { x: 800.0, y: 500.0 }),
                velocity: 3.0,
                angle_degrees: 42.125,
                begun_ms: Some(1_000),
                ordinal: 2,
            },
        ];
        let players = vec![
            (1, Vec2::new(100.0, 120.0)),
            (2, Vec2::new(800.0, 500.0)),
            (3, Vec2::new(500.0, 300.0)),
        ];
        let mut cache = FlightPaths::default();
        // Repeatedly advance `now_ms` so `max_samples` grows past the initial integration horizon,
        // exercising `ProjectilePath::extend` on both deliberate and debris shots.
        for now_ms in [1_100, 1_500, 2_200, 3_500, 5_000] {
            let cached = cache.predict_kills(
                &map, None, &shots, &shots, &players, now_ms, 30.5, world, 120, 4.0,
            );
            let fresh = predict_kills(&map, None, &shots, &players, now_ms, 30.5, world, 120, 4.0);
            assert_eq!(cached, fresh, "mismatch after extending at now_ms={now_ms}");
        }
        // Verify the stored extended path equals a freshly integrated path of the same length.
        for shot in &shots {
            let cached_path = cache.get(shot).expect("shot cached");
            let fresh_path = ProjectilePath::integrate(
                &map,
                None,
                &observation(shot, shot.launch.clone().unwrap()),
                world,
                ((5_000 - 1_000) as f64 / (1000.0 / 30.5)).floor() as usize + 120 + 2,
                &[],
                0.0,
            )
            .unwrap();
            assert_eq!(cached_path, &fresh_path);
        }
    }

    #[test]
    #[ignore]
    fn microbench_predict_kills_20_shot_debris_burst() {
        use crate::protocol::Planet;
        use crate::simulation::{Termination, simulate_corrected_targeting_shot};
        use std::time::Instant;

        // 20 planets representative of a real battlefield.
        let planets: Vec<Planet> = (0..20)
            .map(|i| Planet {
                x: 150.0 + ((i * 277) % 1600) as f64,
                y: 120.0 + ((i * 193) % 820) as f64,
                radius: 22.0 + (i % 5) as f64 * 3.0,
                mass: 1500.0 + (i % 7) as f64 * 500.0,
            })
            .collect();
        let map = PlanetMap { planets };
        let world = WorldParameters::default();
        let players = vec![
            (1, Vec2::new(200.0, 200.0)),
            (2, Vec2::new(600.0, 300.0)),
            (3, Vec2::new(1100.0, 450.0)),
            (4, Vec2::new(1500.0, 250.0)),
            (5, Vec2::new(900.0, 800.0)),
            (6, Vec2::new(400.0, 750.0)),
        ];
        // 20 active shots: 4 deliberate + 16 post-kill debris burst (velocity == 3.0) from player 2.
        let mut shots = Vec::new();
        for i in 0..4 {
            shots.push(InFlightShot {
                player_id: (i % 6 + 1) as u32,
                launch: Some(Point {
                    x: players[i % 6].1.x as f32,
                    y: players[i % 6].1.y as f32,
                }),
                velocity: 14.0 + i as f64 * 3.0,
                angle_degrees: -120.0 + i as f64 * 45.0,
                begun_ms: Some(1_000 + i as i64 * 120),
                ordinal: i as u64 + 1,
            });
        }
        for i in 0..16 {
            shots.push(InFlightShot {
                player_id: 2,
                launch: Some(Point { x: 600.0, y: 300.0 }),
                velocity: 3.0,
                angle_degrees: -180.0 + i as f64 * 22.5 + 0.125,
                begun_ms: Some(1_500),
                ordinal: 10 + i as u64,
            });
        }
        // Also place a respawned player right onto one debris ray's past path to trigger past-hit retry!
        let mut players = players;
        let sample_traj = simulate_corrected_targeting_shot(
            &map,
            None,
            &observation(&shots[4], shots[4].launch.clone().unwrap()),
            world,
            20,
            &players,
            4.0,
        )
        .unwrap();
        if sample_traj.points.len() > 5 {
            let p = &sample_traj.points[4];
            players.push((7, Vec2::new(f64::from(p.x), f64::from(p.y))));
        }
        let now_ms = 1_800;
        let step_rate = 30.5;
        let horizon = 180;
        let radius = 4.0;
        let ms_per_tick = 1000.0 / step_rate;

        let legacy = || -> Vec<PredictedKill> {
            shots
                .iter()
                .filter_map(|shot| {
                    let launch = shot.launch.clone()?;
                    let begun_ms = shot.begun_ms?;
                    let elapsed =
                        ((now_ms - begun_ms).max(0) as f64 / ms_per_tick).floor() as usize;
                    let max_samples = (elapsed + horizon + 2).min(2000);
                    let mut p = players.clone();
                    for _ in 0..3 {
                        let traj = simulate_corrected_targeting_shot(
                            &map,
                            None,
                            &observation(shot, launch.clone()),
                            world,
                            max_samples,
                            &p,
                            radius,
                        )
                        .ok()?;
                        let Termination::PlayerCollision(victim) = traj.termination else {
                            return None;
                        };
                        let flight_ticks = traj.points.len() - 1;
                        let impact_ms = begun_ms as f64 + flight_ticks as f64 * ms_per_tick;
                        if impact_ms > now_ms as f64 {
                            return Some(PredictedKill {
                                shooter: shot.player_id,
                                angle_degrees: shot.angle_degrees,
                                velocity: shot.velocity,
                                begun_ms,
                                victim,
                                impact_ms,
                                flight_ticks,
                                probability: kill_probability(flight_ticks),
                            });
                        }
                        if victim == shot.player_id {
                            return None;
                        }
                        p.retain(|(id, _)| *id != victim);
                    }
                    None
                })
                .collect()
        };

        let new_par = || -> Vec<PredictedKill> {
            use rayon::prelude::*;
            shots
                .par_iter()
                .filter_map(|shot| {
                    let launch = shot.launch.as_ref()?;
                    let begun_ms = shot.begun_ms?;
                    let elapsed =
                        ((now_ms - begun_ms).max(0) as f64 / ms_per_tick).floor() as usize;
                    let max_samples = (elapsed + horizon + 2).min(2000);
                    let (victim, flight_ticks) = simulate_first_future_hit(
                        &map,
                        None,
                        shot.player_id,
                        launch,
                        shot.velocity,
                        shot.angle_degrees,
                        world,
                        max_samples,
                        &players,
                        radius,
                        begun_ms,
                        now_ms,
                        ms_per_tick,
                    )?;
                    let impact_ms = begun_ms as f64 + flight_ticks as f64 * ms_per_tick;
                    Some(PredictedKill {
                        shooter: shot.player_id,
                        angle_degrees: shot.angle_degrees,
                        velocity: shot.velocity,
                        begun_ms,
                        victim,
                        impact_ms,
                        flight_ticks,
                        probability: kill_probability(flight_ticks),
                    })
                })
                .collect()
        };

        let mut cached = FlightPaths::default();
        cached.refresh(&shots, &map, None, now_ms, step_rate, world, horizon, 20);
        // Also build all-cached paths (simulating 20 deliberate shots in flight) to test AABB scan speed.
        let mut all_paths = Vec::new();
        for shot in &shots {
            if let Some(p) = ProjectilePath::integrate(
                &map,
                None,
                &observation(shot, shot.launch.clone().unwrap()),
                world,
                200,
                &[],
                0.0,
            ) {
                all_paths.push((shot, p));
            }
        }

        let r_leg = legacy();
        let r_seq = predict_kills(
            &map, None, &shots, &players, now_ms, step_rate, world, horizon, radius,
        );
        let r_par = new_par();
        let r_cac = predict_kills_with_paths(
            &map,
            None,
            &shots,
            &players,
            now_ms,
            step_rate,
            world,
            |_| horizon,
            radius,
            Some(&cached),
        );
        assert_eq!(r_leg, r_seq);
        assert_eq!(r_leg, r_par);
        assert_eq!(r_leg, r_cac);

        // Warm up rayon pool and thread-local gravity calibration.
        for _ in 0..5 {
            let _ = legacy();
            let _ = predict_kills(
                &map, None, &shots, &players, now_ms, step_rate, world, horizon, radius,
            );
            let _ = new_par();
        }

        // Interleave arms per iteration so any host load affects all arms equally.
        let iters = 100;
        let (mut leg_ns, mut seq_ns, mut cac_ns, mut par_ns, mut aabb_ns) =
            (0_u128, 0_u128, 0_u128, 0_u128, 0_u128);
        for _ in 0..iters {
            let t = Instant::now();
            std::hint::black_box(legacy());
            leg_ns += t.elapsed().as_nanos();

            let t = Instant::now();
            std::hint::black_box(predict_kills(
                &map, None, &shots, &players, now_ms, step_rate, world, horizon, radius,
            ));
            seq_ns += t.elapsed().as_nanos();

            let t = Instant::now();
            std::hint::black_box(predict_kills_with_paths(
                &map,
                None,
                &shots,
                &players,
                now_ms,
                step_rate,
                world,
                |_| horizon,
                radius,
                Some(&cached),
            ));
            cac_ns += t.elapsed().as_nanos();

            let t = Instant::now();
            std::hint::black_box(new_par());
            par_ns += t.elapsed().as_nanos();

            let t = Instant::now();
            let mut found = 0_usize;
            for (shot, path) in &all_paths {
                if path
                    .first_future_hit(
                        shot.player_id,
                        &players,
                        radius,
                        200,
                        shot.begun_ms.unwrap(),
                        now_ms,
                        ms_per_tick,
                    )
                    .is_some()
                {
                    found += 1;
                }
            }
            std::hint::black_box(found);
            aabb_ns += t.elapsed().as_nanos();
        }
        let leg_us = leg_ns as f64 / (iters as f64 * 1000.0);
        let seq_us = seq_ns as f64 / (iters as f64 * 1000.0);
        let cac_us = cac_ns as f64 / (iters as f64 * 1000.0);
        let par_us = par_ns as f64 / (iters as f64 * 1000.0);
        let aabb_20_us = aabb_ns as f64 / (iters as f64 * 1000.0);

        eprintln!(
            "MICROBENCH_20_SHOTS (4 delib + 16 debris, threads={}): legacy={leg_us:.1}us new_seq={seq_us:.1}us ({:.2}x) with_4_cached={cac_us:.1}us ({:.2}x) new_par={par_us:.1}us ({:.2}x) aabb_20_cached={aabb_20_us:.1}us ({:.1}x)",
            rayon::current_num_threads(),
            leg_us / seq_us,
            leg_us / cac_us,
            leg_us / par_us,
            leg_us / aabb_20_us,
        );
    }
}
