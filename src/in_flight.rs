//! Shots in flight: whom they will hit and when, and the doomed-target race rule.
//!
//! NewtonWars announces a shot with `ShotBegin` (shooter, angle, velocity) and streams no
//! positions until `ShotFin`. A shot launched from a known position is simulated on the current
//! map belief to predict whom it kills and when. Targeting uses that to avoid aiming at a player
//! another shot (ours included) will kill before our shot arrives.

use crate::estimator::ResidualCorrection;
use crate::map::{PlanetMap, Vec2};
use crate::players::is_debris;
use crate::protocol::Point;
use crate::simulation::{
    ProjectilePath, ShotObservation, Termination, WorldParameters,
    simulate_corrected_targeting_shot,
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
// rather than retaining their entire history on the background worker.
const MAX_CACHED_SAMPLES: usize = 256;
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
    fn of(shot: &InFlightShot) -> Option<Self> {
        if is_debris(shot.angle_degrees, shot.velocity) {
            return None;
        }
        let launch = shot.launch.as_ref()?;
        Some(Self {
            launch: [launch.x.to_bits(), launch.y.to_bits()],
            angle: shot.angle_degrees.to_bits(),
            velocity: shot.velocity.to_bits(),
        })
    }
}

/// Exact paths for one physics publication, owned by the background worker.
#[derive(Clone, Default)]
pub struct FlightPaths {
    paths: BTreeMap<FlightKey, Arc<ProjectilePath>>,
}

impl FlightPaths {
    fn get(&self, shot: &InFlightShot) -> Option<&ProjectilePath> {
        self.paths.get(&FlightKey::of(shot)?).map(Arc::as_ref)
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
        let active: BTreeSet<_> = shots.iter().filter_map(FlightKey::of).collect();
        self.paths.retain(|key, _| active.contains(key));
        let ms_per_tick = 1000.0 / step_rate;
        let mut built = 0;
        for shot in shots.iter().rev() {
            let (Some(key), Some(launch), Some(begun_ms)) =
                (FlightKey::of(shot), &shot.launch, shot.begun_ms)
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
    horizon_ticks: impl Fn(&InFlightShot) -> usize,
    player_radius: f64,
    paths: Option<&FlightPaths>,
) -> Vec<PredictedKill> {
    let ms_per_tick = 1000.0 / step_rate;
    shots
        .iter()
        .filter_map(|shot| {
            let launch = shot.launch.clone()?;
            let begun_ms = shot.begun_ms?;
            let elapsed_ticks = ((now_ms - begun_ms).max(0) as f64 / ms_per_tick).floor() as usize;
            let max_samples = (elapsed_ticks + horizon_ticks(shot) + 2).min(2000);
            let cached = paths
                .and_then(|paths| paths.get(shot))
                .filter(|path| path.covers(max_samples));
            // A collision on the part of the path already flown cannot have happened (the shot
            // is still in flight): the player arrived there later, e.g. respawned. Drop that
            // player and simulate again, a few times at most.
            let mut players = players.to_vec();
            for _ in 0..3 {
                let (victim, flight_ticks) = match cached {
                    Some(path) => {
                        path.first_hit(shot.player_id, &players, player_radius, max_samples)?
                    }
                    None => {
                        let trajectory = simulate_corrected_targeting_shot(
                            map,
                            correction,
                            &observation(shot, launch.clone()),
                            world,
                            max_samples,
                            &players,
                            player_radius,
                        )
                        .ok()?;
                        let Termination::PlayerCollision(victim) = trajectory.termination else {
                            return None;
                        };
                        (victim, trajectory.points.len() - 1)
                    }
                };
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
                    // Without the shooter the simulation never leaves the source.
                    return None;
                }
                players.retain(|(id, _)| *id != victim);
            }
            None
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
}
