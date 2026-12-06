//! Fixed-roster policy screen. Disclosed planets score shots only.
use crate::{targeting::BeliefRecord, world};
use einsteinbot::event_store::read_target_decision;
use einsteinbot::in_flight::InFlightShot;
use einsteinbot::map::{PlanetMap, Vec2};
use einsteinbot::protocol::{Planet, Point, ServerEvent};
use einsteinbot::simulation::{
    ShotObservation, Termination, WorldParameters, simulate_corrected_targeting_shot,
};
use einsteinbot::strategy::{BotState, MapBelief, TargetingPolicy, TargetingSettings};
use serde::Serialize;
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::time::Instant;

const EARLY_PATHS: usize = 96;
const HORIZON: usize = 600;
const FIXED_SPEED: i32 = 10;
const USAGE: &str = "Usage: devtool flex-replay CAPTURE [SAMPLES_PER_PHASE (24)] [DB]\n
  Compare available predicted flex shots and ordinary choices on early/mature recorded decisions.\n
  Reads one capture per map. Disclosed planets, when present, are only used to verify selections.

  The S-curve screen uses opposite 90-degree sweeps about distinct centres.

  Long Goodbye and Overtake are opportunities on the recorded timeline and fixed roster.

  Hit availability and oracle checks do not estimate closed-loop kills per minute.";

fn turns(points: &[Point], planet: &Planet) -> (f64, f64) {
    let relative = |p: &Point| (f64::from(p.x) - planet.x, f64::from(p.y) - planet.y);
    let (mut current, mut min, mut max) = (0.0_f64, 0.0_f64, 0.0_f64);
    let (mut forward, mut backward) = (0.0_f64, 0.0_f64);
    for pair in points.windows(2) {
        let ((ax, ay), (bx, by)) = (relative(&pair[0]), relative(&pair[1]));
        current += (ax * by - ay * bx).atan2(ax * bx + ay * by);
        forward = forward.max(current - min);
        backward = backward.max(max - current);
        min = min.min(current);
        max = max.max(current);
    }
    (forward, backward)
}

fn s_curve(turns: &[(f64, f64)]) -> bool {
    turns.iter().enumerate().any(|(i, &(forward, _))| {
        forward >= FRAC_PI_2
            && turns
                .iter()
                .enumerate()
                .any(|(j, &(_, backward))| i != j && backward >= FRAC_PI_2)
    })
}

fn blocked(start: &Point, target: &Point, planets: &[Planet]) -> bool {
    let (x, y) = (f64::from(start.x), f64::from(start.y));
    let (dx, dy) = (f64::from(target.x) - x, f64::from(target.y) - y);
    let length2 = dx * dx + dy * dy;
    length2 > 0.0
        && planets.iter().any(|p| {
            let t = (((p.x - x) * dx + (p.y - y) * dy) / length2).clamp(0.0, 1.0);
            (x + t * dx - p.x).hypot(y + t * dy - p.y) <= p.radius
        })
}

#[derive(Clone, Copy)]
struct Hit {
    velocity: i32,
    angle: f64,
    victim: u32,
    ticks: usize,
}

#[derive(Default, Serialize)]
struct Tally {
    selected: usize,
    truth_hits: Option<usize>,
    truth_rule_matches: Option<usize>,
    flight_ticks: usize,
}

const RULES: [&str; 11] = [
    "ordinary",
    "orbit_only",
    "one_in_flight",
    "orbit_and_one_in_flight",
    "blocked_loop",
    "s_curve",
    "double_orbit",
    "fixed_speed_10",
    "long_goodbye",
    "half_orbit",
    "unrestricted_expanded",
];

pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let first = args.next().ok_or(USAGE)?;
    if first == "--help" || first == "-h" {
        println!("{USAGE}");
        return Ok(());
    }
    let id = first.parse::<i64>().map_err(|_| USAGE)?;
    let per_phase = args
        .next()
        .map(|s| s.parse::<usize>())
        .transpose()
        .map_err(|_| USAGE)?
        .unwrap_or(24);
    let db = args.next().unwrap_or_else(|| "einsteinbot.sqlite3".into());
    if per_phase == 0 || args.next().is_some() {
        return Err(USAGE.into());
    }
    let db = world::open(&db)?;
    let mut statement = db.prepare(
        "SELECT sequence,timestamp_unix_ms,COALESCE(json_extract(data_json,'$.map_belief.paths_fitted'),0),
                COALESCE(json_extract(data_json,'$.map_epoch'),0)
         FROM diagnostics WHERE capture_id=?1 AND kind='target_decision'
           AND json_extract(data_json,'$.map_source')='online' ORDER BY sequence",
    ).map_err(|e| e.to_string())?;
    let rows = statement
        .query_map([id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, u32>(2)? as usize,
                r.get::<_, i64>(3)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let mut phases = [Vec::new(), Vec::new()];
    if rows.is_empty() || rows.iter().any(|r| r.3 != rows[0].3) {
        return Err("select a single-map capture with online decisions".into());
    }
    for (seq, ts, paths, _) in rows {
        phases[usize::from(paths >= EARLY_PATHS)].push((seq, ts, paths));
    }

    let mut observations = Vec::new();
    let mut truth = None;
    let mut positions = HashMap::<u32, Vec<i64>>::new();
    let capture_end: Option<i64> = db
        .query_row(
            "SELECT ended_at_unix_ms FROM captures WHERE id=?1",
            [id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    for event in world::capture_events(&db, id)? {
        match &event.event {
            ServerEvent::Planets { planets } => {
                if truth
                    .as_ref()
                    .is_some_and(|map: &PlanetMap| map.planets != *planets)
                {
                    return Err("select a capture that discloses a single map".into());
                }
                truth = Some(PlanetMap {
                    planets: planets.clone(),
                });
            }
            ServerEvent::PlayerPosition { player_id, .. } => {
                positions.entry(*player_id).or_default().push(event.ts)
            }
            event_kind => {
                if let Ok(shot) = ShotObservation::try_from(event_kind) {
                    observations.push((event.seq, shot));
                }
            }
        }
    }

    let mut report = BTreeMap::new();
    for (phase, rows) in ["early", "mature"].into_iter().zip(phases) {
        let mut tallies: BTreeMap<_, Tally> = RULES
            .into_iter()
            .map(|r| {
                (
                    r,
                    Tally {
                        truth_hits: truth.as_ref().map(|_| 0),
                        truth_rule_matches: truth.as_ref().map(|_| 0),
                        ..Tally::default()
                    },
                )
            })
            .collect();
        let (mut checked, mut occupied, mut overtake, mut residual_unavailable) = (0, 0, 0, 0);
        let mut baseline_us = Vec::new();
        let mut expanded_us = Vec::new();
        let count = per_phase.min(rows.len());
        for i in 0..count {
            let (seq, ts, paths) = rows[i * rows.len() / count];
            let data = read_target_decision(&db, id, seq).map_err(|e| e.to_string())?;
            let mut state = BotState::from_diagnostic_snapshot(&data["bot_state"])
                .map_err(|e| format!("decision {seq}: {e}"))?;
            let (Some(own), Some(energy)) = (state.own_id(), data["energy"].as_f64()) else {
                continue;
            };
            let Some(launch) = state.player_positions().get(&own).cloned() else {
                continue;
            };
            let active: Vec<InFlightShot> =
                serde_json::from_value(data["bot_state"]["in_flight"].clone())
                    .map_err(|e| format!("decision {seq}: {e}"))?;
            // This wire convention matches the server's default debris speed and fractional angles.
            let busy = active.iter().any(|s| {
                s.player_id == own && !(s.velocity == 3.0 && s.angle_degrees.fract() != 0.0)
            });
            occupied += usize::from(busy);
            let record = BeliefRecord::recorded(&data);
            let next_position = positions
                .get(&own)
                .and_then(|p| p.get(p.partition_point(|t| *t <= ts)))
                .copied();
            let prefix_end = observations.partition_point(|(s, _)| *s < seq);
            let correction = data["map_belief"]["residual_correction"].is_object();
            let belief = if correction && prefix_end >= paths {
                let paths: Vec<_> = observations[..paths]
                    .iter()
                    .map(|(_, p)| p.clone())
                    .collect();
                record.belief(&paths)
            } else {
                MapBelief::new(
                    PlanetMap {
                        planets: record.planets,
                    },
                    None,
                )
            };
            residual_unavailable += usize::from(correction && belief.residual_correction.is_none());
            state.set_map_belief(Some(belief.clone()));
            state.set_clock_ms(ts);
            let map_end = state
                .round_time_left_ms(ts)
                .map(|left| ts.saturating_add(left))
                .or(capture_end)
                .unwrap_or(i64::MAX);
            let players: Vec<_> = state
                .player_positions()
                .iter()
                .map(|(&id, p)| (id, Vec2::new(f64::from(p.x), f64::from(p.y))))
                .collect();
            let settings = TargetingSettings {
                angle_step_degrees: data["angle_step_degrees"].as_u64().unwrap_or(10) as u16,
                ..TargetingSettings::default()
            };
            let start = Instant::now();
            let ordinary = TargetingPolicy::new(settings)
                .choose(&state, energy)
                .filter(|c| c.predicted_hit)
                .and_then(|c| {
                    Some(Hit {
                        velocity: c.velocity,
                        angle: c.angle_degrees,
                        victim: c.predicted_victim?,
                        ticks: c.flight_ticks.saturating_sub(1),
                    })
                });
            baseline_us.push(start.elapsed().as_micros());
            let start = Instant::now();
            let pool = TargetingPolicy::new(TargetingSettings {
                max_simulation_ticks: HORIZON,
                angle_step_degrees: 4,
                ..settings
            })
            .with_recorded_hits(usize::MAX)
            .decide(&state, energy);
            let mut selected = [None; RULES.len()];
            selected[0] = ordinary;
            selected[2] = ordinary.filter(|_| !busy);
            let mut hits = Vec::new();
            for candidate in pool.top_hits {
                let shot = ShotObservation {
                    player_id: own,
                    velocity: f64::from(candidate.velocity),
                    angle_degrees: candidate.angle_degrees,
                    points: vec![launch.clone()],
                };
                let path = simulate_corrected_targeting_shot(
                    &belief.map,
                    belief.residual_correction.as_ref(),
                    &shot,
                    WorldParameters::default(),
                    HORIZON,
                    &players,
                    4.0,
                )?;
                if path.termination != Termination::PlayerCollision(candidate.victim)
                    || candidate.victim == own
                {
                    continue;
                }
                let hit = Hit {
                    velocity: candidate.velocity,
                    angle: candidate.angle_degrees,
                    victim: candidate.victim,
                    ticks: path.points.len() - 1,
                };
                let angles: Vec<_> = belief
                    .map
                    .planets
                    .iter()
                    .map(|p| turns(&path.points, p))
                    .collect();
                let conditions = qualification(
                    &angles,
                    &belief.map,
                    &launch,
                    &state,
                    hit,
                    ts,
                    next_position,
                    map_end,
                );
                for (j, eligible) in conditions.into_iter().enumerate() {
                    if eligible && selected[j].is_none() {
                        selected[j] = Some(hit);
                    }
                }
                hits.push(hit);
            }
            if phase == "early" || belief.map.planets.is_empty() {
                selected[1] = ordinary;
            }
            selected[3] = selected[1].filter(|_| !busy);
            overtake += usize::from(hits.iter().any(|a| {
                hits.iter().any(|b| {
                    a.victim != b.victim
                        && a.ticks as f64 > b.ticks as f64 + state.step_rate()
                        && f64::from(a.velocity + b.velocity) <= energy
                })
            }));
            expanded_us.push(start.elapsed().as_micros());
            for (j, hit) in selected.into_iter().enumerate() {
                let Some(hit) = hit else { continue };
                let tally = tallies.get_mut(RULES[j]).unwrap();
                tally.selected += 1;
                tally.flight_ticks += hit.ticks;
                if let Some(truth) = truth.as_ref() {
                    let shot = ShotObservation {
                        player_id: own,
                        velocity: f64::from(hit.velocity),
                        angle_degrees: hit.angle,
                        points: vec![launch.clone()],
                    };
                    let path = simulate_corrected_targeting_shot(
                        truth,
                        None,
                        &shot,
                        WorldParameters::default(),
                        HORIZON,
                        &players,
                        4.0,
                    )?;
                    if path.termination == Termination::PlayerCollision(hit.victim) {
                        *tally.truth_hits.as_mut().unwrap() += 1;
                        let angles: Vec<_> = truth
                            .planets
                            .iter()
                            .map(|p| turns(&path.points, p))
                            .collect();
                        let true_hit = Hit {
                            ticks: path.points.len() - 1,
                            ..hit
                        };
                        if j == 0
                            || j == 2
                            || (j <= 3 && (phase == "early" || belief.map.planets.is_empty()))
                            || qualification(
                                &angles,
                                truth,
                                &launch,
                                &state,
                                true_hit,
                                ts,
                                next_position,
                                map_end,
                            )[j]
                        {
                            *tally.truth_rule_matches.as_mut().unwrap() += 1;
                        }
                    }
                }
            }
            checked += 1;
        }
        baseline_us.sort_unstable();
        expanded_us.sort_unstable();
        report.insert(phase, json!({
            "sampled_decisions": checked, "population": rows.len(), "occupied_at_decision": occupied,
            "overtake_pair_with_one_second_gap": overtake, "missing_recorded_residual": residual_unavailable,
            "ordinary_median_us": baseline_us.get(checked / 2),
            "expanded_median_us": expanded_us.get(checked / 2), "rules": tallies,
        }));
    }
    println!(
        "{}",
        json!({
            "capture": id, "truth_available": truth.is_some(), "early_paths": EARLY_PATHS,
            "expanded_horizon": HORIZON, "phases": report,
        })
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn qualification(
    angles: &[(f64, f64)],
    map: &PlanetMap,
    launch: &Point,
    state: &BotState,
    hit: Hit,
    ts: i64,
    next_position: Option<i64>,
    map_end: i64,
) -> [bool; RULES.len()] {
    let max_turn = angles
        .iter()
        .fold(0.0_f64, |max, &(a, b)| max.max(a).max(b));
    let orbit = max_turn >= TAU;
    let impact = ts as f64 + hit.ticks as f64 * 1000.0 / state.step_rate();
    let goodbye = orbit
        && impact < map_end as f64
        && next_position.is_some_and(|next| (next as f64) < impact);
    [
        false,
        orbit,
        false,
        orbit,
        orbit && blocked(launch, &state.player_positions()[&hit.victim], &map.planets),
        s_curve(angles),
        max_turn >= 4.0 * PI,
        hit.velocity == FIXED_SPEED,
        goodbye,
        max_turn >= PI,
        true,
    ]
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    #[test]
    fn winding_keeps_direction_and_cancels_backtracking() {
        let planet = Planet {
            x: 0.0,
            y: 0.0,
            radius: 5.0,
            mass: 12.5,
        };
        let arc = |degrees: &[f64]| {
            degrees
                .iter()
                .map(|d| {
                    let (y, x) = d.to_radians().sin_cos();
                    Point {
                        x: (10.0 * x) as f32,
                        y: (10.0 * y) as f32,
                    }
                })
                .collect::<Vec<_>>()
        };
        assert!(turns(&arc(&[0., 90., 180., 270., 360.]), &planet).0 >= TAU - 1e-10);
        assert!(turns(&arc(&[0., -90., -180., -270., -360.]), &planet).1 >= TAU - 1e-10);
        let (forward, backward) = turns(&arc(&[0., 90., 180., 90., 0.]), &planet);
        assert!(forward < TAU && backward < TAU);
    }

    #[test]
    fn opposite_bends_must_belong_to_distinct_planets() {
        assert!(!s_curve(&[(2.0, 2.0)]));
        assert!(s_curve(&[(2.0, 0.0), (0.0, 2.0)]));
    }
}
