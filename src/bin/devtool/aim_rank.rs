//! Export the recorded geometric menu and fixed-roster oracle labels for each aim.
use crate::{
    config::fnv1a,
    targeting::{PLAYER_RADIUS, fly},
    world,
};
use einsteinbot::coverage::path_cells;
use einsteinbot::estimator::{ResidualCorrection, residual_correction};
use einsteinbot::map::{PlanetMap, Vec2};
use einsteinbot::protocol::{Point, ServerEvent};
use einsteinbot::simulation::{
    ShotObservation, Termination, WorldParameters, simulate_corrected_targeting_shot,
};
use einsteinbot::strategy::{BotState, TargetingSettings};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

const USAGE: &str = "Usage: devtool aim-rank-data CAPTURE:MAP [--path-features] [DB]";

fn hits_victim(
    truth: &PlanetMap,
    state: &BotState,
    own: u32,
    velocity: i32,
    angle: f64,
    victim: u32,
) -> Option<bool> {
    let (path, _) = fly(
        truth,
        state,
        own,
        velocity,
        angle,
        TargetingSettings::default().max_simulation_ticks,
    )?;
    Some(path.termination == Termination::PlayerCollision(victim))
}

#[derive(Deserialize)]
pub(super) struct Candidate {
    pub(super) velocity: i32,
    pub(super) angle_degrees: f64,
    pub(super) victim: u32,
    flight_ticks: usize,
    miss_distance: f64,
}

#[derive(Deserialize)]
pub(super) struct DispatchRoster {
    pub(super) own_id: u32,
    pub(super) player_positions: BTreeMap<u32, Point>,
}

impl DispatchRoster {
    pub(super) fn state(self) -> BotState {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId {
            player_id: self.own_id,
        });
        for (player, position) in self.player_positions {
            state.set_player_position(player, position);
        }
        state
    }
}

#[derive(Serialize)]
struct PathFeatures {
    minimum_clearance: f64,
    covered_fraction: f64,
    residual_rms: Option<f64>,
    planet_only_hit: bool,
}

fn path_features(
    map: &PlanetMap,
    points: &[Point],
    covered: &BTreeSet<(i32, i32)>,
    correction: Option<&ResidualCorrection>,
    planet_only_hit: bool,
) -> PathFeatures {
    let vectors: Vec<_> = points
        .iter()
        .map(|p| Vec2::new(f64::from(p.x), f64::from(p.y)))
        .collect();
    let mut minimum_clearance = 100.0_f64;
    for pair in vectors.windows(2) {
        let delta = Vec2::new(pair[1].x - pair[0].x, pair[1].y - pair[0].y);
        let length2 = delta.norm_squared();
        for planet in &map.planets {
            let offset = Vec2::new(planet.x - pair[0].x, planet.y - pair[0].y);
            let fraction = if length2 > 0.0 {
                ((offset.x * delta.x + offset.y * delta.y) / length2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let distance = (offset.x - fraction * delta.x).hypot(offset.y - fraction * delta.y);
            minimum_clearance = minimum_clearance.min(distance - planet.radius);
        }
    }
    let cells = path_cells(points);
    PathFeatures {
        minimum_clearance,
        covered_fraction: cells.intersection(covered).count() as f64 / cells.len().max(1) as f64,
        residual_rms: correction
            .filter(|_| !vectors.is_empty())
            .map(|correction| {
                (vectors
                    .iter()
                    .map(|&p| correction.at(p).norm_squared())
                    .sum::<f64>()
                    / vectors.len() as f64)
                    .sqrt()
            }),
        planet_only_hit,
    }
}

fn recorded_path_features(
    map: &PlanetMap,
    covered: &BTreeSet<(i32, i32)>,
    correction: Option<&ResidualCorrection>,
    state: &BotState,
    own: u32,
    candidate: &Candidate,
) -> Option<PathFeatures> {
    let max_samples = TargetingSettings::default().max_simulation_ticks;
    let (planet_path, players) = fly(
        map,
        state,
        own,
        candidate.velocity,
        candidate.angle_degrees,
        max_samples,
    )?;
    let planet_only_hit = planet_path.termination == Termination::PlayerCollision(candidate.victim);
    let path = if let Some(correction) = correction {
        let shot = ShotObservation {
            player_id: own,
            angle_degrees: candidate.angle_degrees,
            velocity: f64::from(candidate.velocity),
            points: vec![state.player_positions().get(&own)?.clone()],
        };
        simulate_corrected_targeting_shot(
            map,
            Some(correction),
            &shot,
            WorldParameters::default(),
            max_samples,
            &players,
            PLAYER_RADIUS,
        )
        .ok()?
    } else {
        planet_path
    };
    Some(path_features(
        map,
        &path.points,
        covered,
        correction,
        planet_only_hit,
    ))
}

pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let capture = args.next().ok_or(USAGE)?;
    if capture == "--help" || capture == "-h" {
        println!("{USAGE}");
        return Ok(());
    }
    let first = args.next();
    let with_path = first.as_deref() == Some("--path-features");
    let db =
        if with_path { args.next() } else { first }.unwrap_or_else(|| "einsteinbot.sqlite3".into());
    if args.next().is_some() {
        return Err(USAGE.into());
    }
    let world = world::load(&format!("capture:{capture}"), 0, &db)?;
    let paths = if with_path { world.paths() } else { vec![] };
    let truth = PlanetMap {
        planets: world.truth,
    };
    let mut keys: Vec<_> = truth
        .planets
        .iter()
        .map(|p| {
            [
                p.x.to_bits(),
                p.y.to_bits(),
                p.radius.to_bits(),
                p.mass.to_bits(),
            ]
        })
        .collect();
    keys.sort_unstable();
    let layout = fnv1a(
        &keys
            .iter()
            .flatten()
            .flat_map(|x| x.to_le_bytes())
            .collect::<Vec<_>>(),
    );
    let decisions: Vec<_> = world
        .decisions
        .iter()
        .filter_map(|decision| {
            let data = &decision.data;
            if data["map_source"] != "online" {
                return None;
            }
            let roster: DispatchRoster = serde_json::from_value(data["bot_state"].clone()).ok()?;
            let state = roster.state();
            let own = state.own_id()?;
            let energy = data["energy"].as_f64()?;
            let paths_fitted = data["map_belief"]["paths_fitted"].as_u64()?;
            let noise_scale = data["map_belief"]["residual_model"]["scale"].as_f64()?;
            let candidates: Vec<Candidate> =
                serde_json::from_value(data["decision"]["top_hits"].clone()).ok()?;
            let path_inputs = (|| {
                if !with_path || candidates.is_empty() {
                    return None;
                }
                let covered: BTreeSet<(i32, i32)> =
                    serde_json::from_value(data["bot_state"]["covered_cells"].clone()).ok()?;
                let map = PlanetMap {
                    planets: serde_json::from_value(data["map_belief"]["planets"].clone()).ok()?,
                };
                let correction = if data["map_belief"]["residual_correction"].is_object() {
                    let model =
                        serde_json::from_value(data["map_belief"]["residual_model"].clone())
                            .ok()?;
                    let prefix: Vec<_> = paths
                        .iter()
                        .take_while(|(i, _)| world.events[*i].seq < decision.seq)
                        .take(paths_fitted as usize)
                        .map(|(_, obs)| obs.clone())
                        .collect();
                    if prefix.len() == paths_fitted as usize {
                        residual_correction(&map, &prefix, Some(model)).1.ok()
                    } else {
                        None
                    }
                } else {
                    None
                };
                Some((map, covered, correction))
            })();
            let candidates = candidates
                .into_iter()
                .filter(|candidate| {
                    (2..=50).contains(&candidate.velocity)
                        && f64::from(candidate.velocity) <= energy
                        && candidate.victim != own
                        && state.player_positions().contains_key(&candidate.victim)
                })
                .filter_map(|candidate| {
                    let hit = hits_victim(
                        &truth,
                        &state,
                        own,
                        candidate.velocity,
                        candidate.angle_degrees,
                        candidate.victim,
                    )?;
                    let features = path_inputs.as_ref().and_then(|(map, covered, correction)| {
                        recorded_path_features(
                            map,
                            covered,
                            correction.as_ref(),
                            &state,
                            own,
                            &candidate,
                        )
                    });
                    Some(json!({
                        "velocity": candidate.velocity,
                        "angle_degrees": candidate.angle_degrees,
                        "victim": candidate.victim,
                        "flight_ticks": candidate.flight_ticks.saturating_sub(1),
                        "miss_distance": candidate.miss_distance,
                        "hit": hit,
                        "path": features,
                    }))
                })
                .collect::<Vec<_>>();
            (!candidates.is_empty()).then(|| {
                json!({
                    "sequence": decision.seq,
                    "paths_fitted": paths_fitted,
                    "noise_scale": noise_scale,
                    "candidates": candidates,
                })
            })
        })
        .collect();
    if decisions.is_empty() {
        return Err(format!(
            "{} has no supported online targeting menus",
            world.id
        ));
    }
    serde_json::to_writer(
        std::io::stdout().lock(),
        &json!({
            "schema": 1,
            "layout": format!("{layout:016x}"),
            "world": world.id,
            "decisions": decisions,
        }),
    )
    .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_features_measure_clearance_and_dispatch_coverage() {
        let map = PlanetMap {
            planets: vec![einsteinbot::protocol::Planet {
                x: 130.0,
                y: 120.0,
                radius: 5.0,
                mass: 100.0,
            }],
        };
        let points = [Point { x: 101.0, y: 100.0 }, Point { x: 160.0, y: 100.0 }];
        let features = path_features(&map, &points, &[(6, 5)].into(), None, true);
        assert_eq!(features.minimum_clearance, 15.0);
        assert_eq!(features.covered_fraction, 1.0 / 3.0);
        assert_eq!(features.residual_rms, None);
    }

    #[test]
    fn a_closer_player_is_a_miss_for_the_intended_target() {
        let map = PlanetMap { planets: vec![] };
        let roster: DispatchRoster = serde_json::from_value(json!({
            "own_id": 1,
            "player_positions": {
                "1": {"x": 100.0, "y": 100.0},
                "2": {"x": 140.0, "y": 100.0},
                "3": {"x": 120.0, "y": 100.0},
            },
        }))
        .unwrap();
        let state = roster.state();
        assert_eq!(hits_victim(&map, &state, 1, 2, 0.0, 3), Some(true));
        assert_eq!(hits_victim(&map, &state, 1, 2, 0.0, 2), Some(false));
    }
}
