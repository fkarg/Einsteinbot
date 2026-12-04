//! Export the recorded geometric menu and fixed-roster oracle labels for each aim.
use crate::hit_probability::{self, Config, Draws, Menu};
use crate::{
    config::fnv1a,
    targeting::{PLAYER_RADIUS, fly},
    world,
};
use einsteinbot::coverage::path_cells;
use einsteinbot::estimator::{
    FogModel, ResidualCorrection, ResidualModel, belief_uncertainty, residual_correction,
    residual_posterior, unseen_fog,
};
use einsteinbot::map::{PlanetMap, Vec2};
use einsteinbot::protocol::{Point, ServerEvent};
use einsteinbot::simulation::{
    ShotObservation, Termination, WorldParameters, simulate_corrected_targeting_shot,
};
use einsteinbot::strategy::{BotState, TargetingSettings};
use nalgebra::DMatrix;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

const USAGE: &str = "Usage: devtool aim-rank-data CAPTURE:MAP [--path-features] \
[--hit-probability NAME=SIGMA,UNSEEN[,shape|fog|correction|posterior[,FOG]]]... [--samples N] \
[DB]";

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

#[derive(Clone, Deserialize)]
pub(super) struct Candidate {
    pub(super) velocity: i32,
    pub(super) angle_degrees: f64,
    pub(super) victim: u32,
    flight_ticks: usize,
    miss_distance: f64,
    /// The recorded ranking score (`strategy::hit_score`; absent in older captures).
    #[serde(default)]
    score: Option<f64>,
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

/// Distance within which a terminal point counts as hitting a player (radius 4 plus slack, as
/// the estimator's contact classification uses).
const LIVE_HIT_DISTANCE: f64 = 4.1;

#[derive(Deserialize)]
struct Choice {
    velocity: i32,
    angle_degrees: f64,
    predicted_victim: u32,
}

/// Per decision with a chosen hit: the choice and whether the own shot fired next with the same
/// control ended within `LIVE_HIT_DISTANCE` of the intended victim's position known then. Each
/// finished shot answers at most one decision, in order; unfired choices are left out.
fn live_outcomes(
    events: &[world::Ev],
    decisions: &[world::Decision],
) -> BTreeMap<i64, (Candidate, bool)> {
    let mut out = BTreeMap::new();
    let mut known: BTreeMap<u32, Point> = BTreeMap::new();
    let mut fins = Vec::new();
    for ev in events {
        match &ev.event {
            ServerEvent::PlayerPosition { player_id, x, y } => {
                known.insert(*player_id, Point { x: *x, y: *y });
            }
            ServerEvent::PlayerLeave { player_id } => {
                known.remove(player_id);
            }
            ServerEvent::ShotFin {
                player_id,
                angle,
                velocity,
                points,
            } => fins.push((
                ev.seq,
                *player_id,
                *angle,
                *velocity,
                points.last().cloned(),
                known.clone(),
            )),
            _ => {}
        }
    }
    let mut used = vec![false; fins.len()];
    for decision in decisions {
        let data = &decision.data;
        let (Ok(choice), Some(own)) = (
            serde_json::from_value::<Choice>(data["choice"].clone()),
            data["bot_state"]["own_id"].as_u64(),
        ) else {
            continue;
        };
        let Some(index) = fins.iter().enumerate().position(|(i, fin)| {
            !used[i]
                && fin.0 > decision.seq
                && u64::from(fin.1) == own
                && (fin.2 - choice.angle_degrees).abs() < 1e-3
                && fin.3 == f64::from(choice.velocity)
        }) else {
            continue;
        };
        used[index] = true;
        let (_, _, _, _, end, players) = &fins[index];
        let hit = match (end, players.get(&choice.predicted_victim)) {
            (Some(end), Some(victim)) => {
                (f64::from(end.x) - f64::from(victim.x))
                    .hypot(f64::from(end.y) - f64::from(victim.y))
                    <= LIVE_HIT_DISTANCE
            }
            _ => false,
        };
        out.insert(
            decision.seq,
            (
                Candidate {
                    velocity: choice.velocity,
                    angle_degrees: choice.angle_degrees,
                    victim: choice.predicted_victim,
                    flight_ticks: 0,
                    miss_distance: 0.0,
                    score: None,
                },
                hit,
            ),
        );
    }
    out
}

struct Options {
    capture: String,
    with_path: bool,
    configs: Vec<Config>,
    samples: usize,
    db: String,
}

fn options(mut args: impl Iterator<Item = String>) -> Result<Option<Options>, String> {
    let capture = args.next().ok_or(USAGE)?;
    if capture == "--help" || capture == "-h" {
        println!("{USAGE}");
        return Ok(None);
    }
    let (mut with_path, mut configs, mut samples, mut db) = (false, vec![], 256, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--path-features" => with_path = true,
            "--hit-probability" => configs.push(Config::parse(&args.next().ok_or(USAGE)?)?),
            "--samples" => {
                samples = args
                    .next()
                    .and_then(|n| n.parse::<usize>().ok())
                    .filter(|&n| n >= 16)
                    .ok_or("--samples needs an integer of at least 16")?;
            }
            _ if db.is_none() && !arg.starts_with("--") => db = Some(arg),
            _ => return Err(USAGE.into()),
        }
    }
    Ok(Some(Options {
        capture,
        with_path,
        configs,
        samples,
        db: db.unwrap_or_else(|| "einsteinbot.sqlite3".into()),
    }))
}

/// Sample counts reported: 16, 32, ... below `samples`, then `samples`.
fn checkpoints(samples: usize) -> Vec<usize> {
    let mut out: Vec<usize> = std::iter::successors(Some(16), |n| Some(n * 2))
        .take_while(|&n| n < samples)
        .collect();
    out.push(samples);
    out
}

/// The recorded `[x, y, mass]` covariance against the offline `[x, y, radius]` one: the
/// offline-to-live ratio of every standard deviation.
fn covariance_check(
    recorded: &serde_json::Value,
    xyr: &DMatrix<f64>,
    map: &PlanetMap,
) -> Option<Vec<f64>> {
    let rows: Vec<Vec<f64>> = serde_json::from_value(recorded.clone()).ok()?;
    if rows.len() != xyr.nrows() {
        return None;
    }
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            // d mass / d radius = 3 * 0.1 * r^2
            let jacobian = if i % 3 == 2 {
                0.3 * map.planets[i / 3].radius.powi(2)
            } else {
                1.0
            };
            Some(jacobian * xyr[(i, i)].sqrt() / row.get(i)?.sqrt())
        })
        .collect()
}

pub(super) fn run(args: impl Iterator<Item = String>) -> Result<(), String> {
    let Some(Options {
        capture,
        with_path,
        configs,
        samples,
        db,
    }) = options(args)?
    else {
        return Ok(());
    };
    let with_hp = !configs.is_empty();
    let checkpoints = checkpoints(samples);
    let world = world::load(&format!("capture:{capture}"), 0, &db)?;
    let paths = if with_path || with_hp {
        world.paths()
    } else {
        vec![]
    };
    // Player positions known when each path finished, as the estimator tracks them (they
    // classify the path's surface contact).
    let mut players_at: Vec<Vec<Point>> = Vec::with_capacity(paths.len());
    let mut known: BTreeMap<u32, Point> = BTreeMap::new();
    for (i, ev) in world.events.iter().enumerate() {
        while players_at.len() < paths.len() && paths[players_at.len()].0 == i {
            players_at.push(known.values().cloned().collect());
        }
        match &ev.event {
            ServerEvent::PlayerPosition { player_id, x, y } => {
                known.insert(*player_id, Point { x: *x, y: *y });
            }
            ServerEvent::PlayerLeave { player_id } => {
                known.remove(player_id);
            }
            _ => {}
        }
    }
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
    let max_ticks = TargetingSettings::default().max_simulation_ticks;
    let live = live_outcomes(&world.events, &world.decisions);
    let decisions: Vec<_> = world
        .decisions
        .par_iter()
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
            let candidates: Vec<Candidate> = candidates
                .into_iter()
                .filter(|candidate| {
                    (2..=50).contains(&candidate.velocity)
                        && f64::from(candidate.velocity) <= energy
                        && candidate.victim != own
                        && state.player_positions().contains_key(&candidate.victim)
                })
                .collect();
            if candidates.is_empty() {
                return None;
            }
            let map = PlanetMap {
                planets: serde_json::from_value(data["map_belief"]["planets"].clone()).ok()?,
            };
            let model: Option<ResidualModel> =
                serde_json::from_value(data["map_belief"]["residual_model"].clone()).ok();
            let prefix: Vec<ShotObservation> = paths
                .iter()
                .take_while(|(i, _)| world.events[*i].seq < decision.seq)
                .take(paths_fitted as usize)
                .map(|(_, obs)| obs.clone())
                .collect();
            let prefix_complete = prefix.len() == paths_fitted as usize;
            // `None`: recorded without a correction; `Some(None)`: recorded with one that could
            // not be rebuilt.
            let correction = data["map_belief"]["residual_correction"]
                .is_object()
                .then(|| {
                    model
                        .filter(|_| prefix_complete)
                        .and_then(|model| residual_correction(&map, &prefix, Some(model)).1.ok())
                });
            let covered: Option<BTreeSet<(i32, i32)>> = with_path
                .then(|| serde_json::from_value(data["bot_state"]["covered_cells"].clone()).ok())
                .flatten();
            // Hit-probability inputs: the offline Laplace covariance, the noise shape, the fog
            // and the menu's common random numbers.
            let started = Instant::now();
            let hp_inputs: Option<Result<_, &str>> = with_hp.then(|| {
                let model = model.ok_or("no_residual_model")?;
                if !prefix_complete {
                    return Err("prefix_incomplete");
                }
                if matches!(correction, Some(None)) {
                    return Err("correction_not_rebuilt");
                }
                let uncertainty =
                    belief_uncertainty(&map, &prefix, &players_at[..prefix.len()], model);
                let factor = match (&uncertainty.covariance_xyr, map.planets.is_empty()) {
                    (_, true) => None,
                    (Some(covariance), false) => {
                        Some(hit_probability::factor(covariance).ok_or("covariance_not_positive")?)
                    }
                    (None, false) => return Err("covariance_failed"),
                };
                let fog =
                    serde_json::from_value::<FogModel>(data["map_belief"]["fog_model"].clone())
                        .ok()
                        .map(|fog_model| unseen_fog(&map.planets, &prefix, fog_model));
                let draws = Draws::new(
                    layout ^ (decision.seq as u64).wrapping_mul(0x2545_f491_4f6c_dd1d),
                    samples,
                    map.planets.len(),
                    max_ticks,
                );
                let started = Instant::now();
                let posterior = residual_posterior(&map, &prefix, model);
                let posterior_ms = started.elapsed().as_secs_f64() * 1e3;
                Ok((uncertainty, factor, fog, draws, posterior, posterior_ms))
            });
            let context_ms = started.elapsed().as_secs_f64() * 1e3;
            let players: Vec<(u32, Vec2)> = state
                .player_positions()
                .iter()
                .map(|(id, p)| (*id, Vec2::new(f64::from(p.x), f64::from(p.y))))
                .collect();
            let launch = state.player_positions().get(&own)?.clone();
            let menu = match &hp_inputs {
                Some(Ok((uncertainty, factor, fog, draws, posterior, _))) => Some(Menu {
                    map: &map,
                    truth: &truth,
                    correction: correction.as_ref().and_then(Option::as_ref),
                    posterior: Some(posterior),
                    factor: factor.clone(),
                    identifiability: &uncertainty.identifiability,
                    uncertainty,
                    fog: fog.as_ref(),
                    own,
                    launch: Vec2::new(f64::from(launch.x), f64::from(launch.y)),
                    players: &players,
                    max_samples: max_ticks,
                    draws,
                }),
                _ => None,
            };
            let covariance_check = match &hp_inputs {
                Some(Ok((uncertainty, ..))) => uncertainty
                    .covariance_xyr
                    .as_ref()
                    .and_then(|xyr| covariance_check(&data["map_belief"]["covariance"], xyr, &map)),
                _ => None,
            };
            let candidates = candidates
                .par_iter()
                .filter_map(|candidate| {
                    let hit = hits_victim(
                        &truth,
                        &state,
                        own,
                        candidate.velocity,
                        candidate.angle_degrees,
                        candidate.victim,
                    )?;
                    let features = covered.as_ref().and_then(|covered| {
                        recorded_path_features(
                            &map,
                            covered,
                            correction.as_ref().and_then(Option::as_ref),
                            &state,
                            own,
                            candidate,
                        )
                    });
                    let hit_probability = menu.as_ref().map(|menu| {
                        let started = Instant::now();
                        let sampled = hit_probability::sample(
                            menu,
                            &hit_probability::Candidate {
                                velocity: f64::from(candidate.velocity),
                                angle: candidate.angle_degrees,
                                victim: candidate.victim,
                            },
                            &configs,
                            &checkpoints,
                        );
                        let ms = started.elapsed().as_secs_f64() * 1e3;
                        match sampled {
                            Ok(sampled) => json!({
                                "near_at_bound": sampled.near_at_bound,
                                "near_planets": sampled.near_planets,
                                "nominal_hit": sampled.nominal_hit,
                                "reference": sampled.reference,
                                "spread": configs
                                    .iter()
                                    .zip(&sampled.estimates)
                                    .filter_map(|(c, e)| {
                                        Some((c.name.clone(), json!(e.as_ref().ok()?.spread)))
                                    })
                                    .collect::<serde_json::Map<_, _>>(),
                                "ms": ms,
                                "configs": configs
                                    .iter()
                                    .zip(&sampled.estimates)
                                    .map(|(c, e)| {
                                        let value = match e {
                                            Ok(e) => json!(e.counts),
                                            Err(reason) => json!({"unavailable": reason}),
                                        };
                                        (c.name.clone(), value)
                                    })
                                    .collect::<serde_json::Map<_, _>>(),
                            }),
                            Err(reason) => json!({"unavailable": reason}),
                        }
                    });
                    let live_hit = live.get(&decision.seq).and_then(|(choice, outcome)| {
                        (choice.velocity == candidate.velocity
                            && choice.angle_degrees == candidate.angle_degrees
                            && choice.victim == candidate.victim)
                            .then_some(*outcome)
                    });
                    Some(json!({
                        "velocity": candidate.velocity,
                        "angle_degrees": candidate.angle_degrees,
                        "victim": candidate.victim,
                        "flight_ticks": candidate.flight_ticks.saturating_sub(1),
                        "miss_distance": candidate.miss_distance,
                        "score": candidate.score,
                        "hit": hit,
                        "path": features,
                        "hit_probability": hit_probability,
                        "live_hit": live_hit,
                    }))
                })
                .collect::<Vec<_>>();
            (!candidates.is_empty()).then(|| {
                json!({
                    "sequence": decision.seq,
                    "paths_fitted": paths_fitted,
                    "noise_scale": noise_scale,
                    "planets": map.planets.len(),
                    "hit_probability": hp_inputs.as_ref().map(|inputs| match inputs {
                        Ok((.., posterior_ms)) => json!({
                            "context_ms": context_ms,
                            "posterior_ms": posterior_ms,
                            "covariance_recorded": data["map_belief"]["covariance"].is_array(),
                            "covariance_check": covariance_check,
                        }),
                        Err(reason) => json!({"unavailable": reason}),
                    }),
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
            "hit_probability": with_hp.then(|| json!({
                "samples": checkpoints,
                "near": hit_probability::NEAR,
                "configs": configs.iter().map(|c| json!({
                    "name": c.name,
                    "sigma": c.sigma,
                    "unseen": c.unseen,
                    "fog": c.fog,
                    "source": format!("{:?}", c.source).to_lowercase(),
                })).collect::<Vec<_>>(),
            })),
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
