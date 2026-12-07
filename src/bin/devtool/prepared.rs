//! Replay of prepared-route verification on recorded decisions: per-stage verification cost and
//! the chosen shot, one JSON line per decision. Each mature decision is replayed twice: routes
//! prepared on the decision's own belief (`same`) and on the previous mature decision's belief
//! (`changed`), both verified against the decision's state, belief and recorded energy.
use crate::targeting::{BeliefRecord, REPLAY_SAMPLES, fly};
use crate::wave;
use crate::world::{self, World};
use einsteinbot::event_store::read_target_decision;
use einsteinbot::map::PlanetMap;
use einsteinbot::protocol::ServerEvent;
use einsteinbot::simulation::{ShotObservation, Termination};
use einsteinbot::strategy::{BotState, MapBelief, ShotChoice, TargetingPolicy, TargetingSettings};
use serde_json::{Value, json};
use std::io::Write;
use std::time::Instant;

const USAGE: &str = "Usage: devtool prepared-verify [--db PATH] [--min-paths N] [--wave | --wave-horizons] [--limit N] capture:ID[:MAP]...
  JSON lines on stdout: one per mature recorded decision and arm (same, changed).
  --wave compares Newton with the three wave checkpoints on the same captured dispatch state.
  --wave-horizons also runs the longer sample windows and the ordinary targeting control.
  --limit N samples at most N wave cases per layout, spread across the capture.";

pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let mut db = "einsteinbot.sqlite3".to_owned();
    let mut min_paths = 96;
    let mut specs = Vec::new();
    let mut compare_wave = false;
    let mut sweep_horizons = false;
    let mut limit = usize::MAX;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--db" => db = args.next().ok_or(USAGE)?,
            "--wave" => compare_wave = true,
            "--wave-horizons" => {
                compare_wave = true;
                sweep_horizons = true;
            }
            "--limit" => {
                limit = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|&n| n > 0)
                    .ok_or(USAGE)?;
            }
            "--min-paths" => min_paths = args.next().and_then(|v| v.parse().ok()).ok_or(USAGE)?,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            _ => specs.push(arg),
        }
    }
    if specs.is_empty() || (!compare_wave && limit != usize::MAX) {
        return Err(USAGE.into());
    }
    let mut out = std::io::stdout().lock();
    for spec in specs {
        let world = world::load(&spec, 0, &db)?;
        let lines = if compare_wave {
            replay_wave(&world, min_paths, limit, &db, sweep_horizons)?
        } else {
            replay(&world, min_paths)
        };
        for line in lines {
            writeln!(out, "{line}").map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn replay(world: &World, min_paths: u64) -> Vec<Value> {
    let policy = TargetingPolicy::new(TargetingSettings::default());
    let mut fins: Vec<(i64, ShotObservation)> = Vec::new();
    let mut states: std::collections::HashMap<&str, (BotState, usize)> = Default::default();
    let mut previous: Option<MapBelief> = None;
    let mut lines = Vec::new();
    for decision in &world.decisions {
        let (state, cursor) = states.entry(&decision.bot).or_default();
        while *cursor < world.events.len() && world.events[*cursor].seq < decision.seq {
            let event = &world.events[*cursor];
            if event.bot.as_ref().is_none_or(|bot| *bot == decision.bot) {
                state.observe_at(&event.event, event.ts);
            }
            if *cursor >= world.start
                && let ev @ ServerEvent::ShotFin { .. } = &event.event
                && let Ok(observation) = ShotObservation::try_from(ev)
                && !fins.iter().any(|(_, seen)| *seen == observation)
            {
                fins.push((event.seq, observation));
            }
            *cursor += 1;
        }
        let paths_fitted = decision.data["map_belief"]["paths_fitted"]
            .as_u64()
            .unwrap_or(0);
        if paths_fitted < min_paths || state.own_id().is_none() {
            continue;
        }
        let paths = fins
            .iter()
            .map(|(_, observation)| observation.clone())
            .collect::<Vec<_>>();
        let belief = BeliefRecord::recorded(&decision.data).belief(&paths);
        let energy = decision.data["energy"].as_f64().unwrap_or(0.0);
        let mut current = state.clone();
        current.set_map_belief(Some(belief.clone()));
        current.set_clock_ms(decision.ts);
        let arms = [("same", Some(belief.clone())), ("changed", previous.take())];
        for (arm, prepared_on) in arms {
            let Some(prepared_on) = prepared_on else {
                continue;
            };
            let mut source = current.clone();
            source.set_map_belief(Some(prepared_on));
            let started = Instant::now();
            let routes = policy.prepare_routes(&source);
            let prepare_us = started.elapsed().as_micros();
            let (verified, timing) =
                policy.verify_routes(&current, energy, &routes, arm == "same", None);
            let outcome = verified.map(|v| v.choose(&current, energy, decision.ts));
            let choice = outcome.as_ref().and_then(|o| o.choice);
            lines.push(json!({
                "world": world.id,
                "decision_sequence": decision.seq,
                "arm": arm,
                "paths_fitted": paths_fitted,
                "energy": energy,
                "prepare_us": prepare_us,
                "timing": timing,
                "verified": outcome.is_some(),
                "wait_reason": outcome.and_then(|o| o.wait_reason),
                "choice": choice.map(|c| json!({
                    "velocity": c.velocity,
                    "angle_degrees": c.angle_degrees,
                    "victim": c.predicted_victim,
                    "flight_ticks": c.flight_ticks,
                    "miss_distance": c.miss_distance,
                })),
            }));
        }
        previous = Some(belief);
    }
    lines
}

fn replay_wave(
    world: &World,
    min_paths: u64,
    limit: usize,
    db: &str,
    sweep_horizons: bool,
) -> Result<Vec<Value>, String> {
    let capture = world
        .id
        .split(':')
        .nth(1)
        .and_then(|id| id.parse().ok())
        .ok_or("wave verification requires a recorded capture")?;
    let db = world::open(db)?;
    let decisions: Vec<_> = world
        .decisions
        .iter()
        .filter(|d| {
            d.data["map_source"] == "online"
                && d.data["map_belief"]["paths_fitted"].as_u64().unwrap_or(0) >= min_paths
        })
        .collect();
    let paths = world.paths();
    let truth = PlanetMap {
        planets: world.truth.clone(),
    };
    let settings = TargetingSettings::default();
    let policy = TargetingPolicy::new(settings);
    let mut lines = Vec::new();
    for (index, decision) in decisions
        .iter()
        .step_by(decisions.len().div_ceil(limit).max(1))
        .enumerate()
    {
        let data = read_target_decision(&db, capture, decision.seq).map_err(|e| e.to_string())?;
        let (Ok(mut state), Some(energy), Some(paths_fitted)) = (
            BotState::from_diagnostic_snapshot(&data["bot_state"]),
            data["energy"].as_f64(),
            data["map_belief"]["paths_fitted"].as_u64(),
        ) else {
            continue;
        };
        let clock = data["bot_state"]["clock_ms"]
            .as_i64()
            .unwrap_or(decision.ts);
        let record = BeliefRecord::recorded(&data);
        let mut belief = if data["map_belief"]["residual_correction"].is_object() {
            let prefix: Vec<_> = paths
                .iter()
                .filter(|(i, _)| {
                    let event = &world.events[*i];
                    event.seq < decision.seq && event.ts <= clock
                })
                .take(paths_fitted as usize)
                .map(|(_, path)| path.clone())
                .collect();
            if prefix.len() != paths_fitted as usize {
                continue;
            }
            record.belief(&prefix)
        } else {
            MapBelief::new(
                PlanetMap {
                    planets: record.planets,
                },
                None,
            )
        };
        belief.paths_fitted = Some(paths_fitted as usize);
        state.set_map_belief(Some(belief));
        state.set_clock_ms(clock);
        state.set_energy_outlook(serde_json::from_value(data["firing"]["outlook"].clone()).ok());
        let wave_samples: &[usize] = if sweep_horizons {
            &[49, 97, 121, 145, settings.max_simulation_ticks]
        } else {
            &[49]
        };
        let arm_count = wave_samples.len() + 1;
        let mut arm_lines = Vec::with_capacity(arm_count);
        for offset in 0..arm_count {
            let arm = (offset + index) % arm_count;
            let started = Instant::now();
            let samples = arm.checked_sub(1).map(|i| wave_samples[i]);
            let mut snapshots = Vec::new();
            if let Some(samples) = samples {
                let (routes, rows) =
                    wave::prepare_with_samples(settings, &state, samples, &mut |routes, rows| {
                        snapshots.push((Some(rows), routes, started.elapsed().as_micros()));
                        true
                    });
                snapshots.push((rows, routes, started.elapsed().as_micros()));
            } else {
                let routes = policy.prepare_routes(&state);
                snapshots.push((None, routes, started.elapsed().as_micros()));
            }
            let route_policy =
                TargetingPolicy::new(settings).with_prepared_route_samples(samples.unwrap_or(49));
            let mut rows_out = Vec::with_capacity(snapshots.len());
            for (rows, routes, prepare_us) in snapshots {
                let (verified, timing) =
                    route_policy.verify_routes(&state, energy, &routes, true, None);
                let decision_taken = verified.map(|routes| routes.choose(&state, energy, clock));
                let choice = decision_taken.as_ref().and_then(|outcome| outcome.choice);
                let oracle_ticks = oracle_flight_ticks(&truth, &state, choice);
                rows_out.push(json!({
                    "world": world.id, "decision_sequence": decision.seq,
                    "arm": if samples.is_some() { "wave" } else { "newton" },
                    "wave_samples": samples, "wave_rows": rows,
                    "paths_fitted": paths_fitted, "energy": energy,
                    "prepare_us": prepare_us, "timing": timing,
                    "verified": decision_taken.is_some(),
                    "wait_reason": decision_taken.and_then(|outcome| outcome.wait_reason),
                    "oracle_hit": oracle_ticks.is_some(), "oracle_flight_ticks": oracle_ticks,
                    "choice": choice.map(replay_choice),
                }));
            }
            arm_lines.push(rows_out);
        }
        arm_lines.rotate_right(index % arm_count);
        lines.extend(arm_lines.into_iter().flatten());
        if sweep_horizons {
            let started = Instant::now();
            let choice = policy.decide(&state, energy).choice;
            let search_us = started.elapsed().as_micros();
            let oracle_ticks = oracle_flight_ticks(&truth, &state, choice);
            lines.push(json!({
                "world": world.id, "decision_sequence": decision.seq, "arm": "ordinary",
                "paths_fitted": paths_fitted, "energy": energy, "search_us": search_us,
                "oracle_hit": oracle_ticks.is_some(), "oracle_flight_ticks": oracle_ticks,
                "choice": choice.map(replay_choice),
            }));
        }
    }
    Ok(lines)
}

fn replay_choice(choice: ShotChoice) -> Value {
    json!({
        "victim": choice.predicted_victim, "speed": choice.velocity,
        "flight_ticks": choice.flight_ticks, "wait_ticks": choice.wait_ticks,
    })
}

fn oracle_flight_ticks(
    truth: &PlanetMap,
    state: &BotState,
    choice: Option<ShotChoice>,
) -> Option<usize> {
    let choice = choice?;
    let own = state.own_id()?;
    let (path, _) = fly(
        truth,
        state,
        own,
        choice.velocity,
        choice.angle_degrees,
        REPLAY_SAMPLES,
    )?;
    matches!(path.termination, Termination::PlayerCollision(victim) if victim != own)
        .then_some(path.points.len() - 1)
}
