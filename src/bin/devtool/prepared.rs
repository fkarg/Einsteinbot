//! Replay of prepared-route verification on recorded decisions: per-stage verification cost and
//! the chosen shot, one JSON line per decision. Each mature decision is replayed twice: routes
//! prepared on the decision's own belief (`same`) and on the previous mature decision's belief
//! (`changed`), both verified against the decision's state, belief and recorded energy.
use crate::targeting::{BeliefRecord, REPLAY_SAMPLES, fly};
use crate::wave;
use crate::world::{self, World};
use einsteinbot::event_store::read_target_decision;
use einsteinbot::in_flight::{FIRE_LATENCY_MS, doom_probability};
use einsteinbot::map::PlanetMap;
use einsteinbot::protocol::ServerEvent;
use einsteinbot::simulation::{ShotObservation, Termination};
use einsteinbot::strategy::{
    BotState, Decision, MapBelief, Ranker, ShotChoice, TargetingPolicy, TargetingSettings,
};
use serde_json::{Value, json};
use std::io::Write;
use std::time::Instant;

const USAGE: &str = "Usage: devtool prepared-verify [--db PATH] [--min-paths N] [--wave | --wave-horizons | --wave-diagnose | --wave-candidates] [--limit N] capture:ID[:MAP]...
  JSON lines on stdout: one per mature recorded decision and arm (same, changed).
  --wave compares Newton with the three wave checkpoints on the same captured dispatch state.
  --wave-horizons also runs the longer sample windows and the ordinary targeting control.
  --wave-diagnose compares recorded prepared choices with ordinary targeting and ablations.
  --wave-candidates runs ordinary search with cached wave candidates and a separate thin-screen arm.
  --limit N samples at most N wave cases per layout, spread across the capture.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum WaveReplay {
    SpeedRows,
    Horizons,
    Diagnose,
    Candidates,
}

pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let mut db = "einsteinbot.sqlite3".to_owned();
    let mut min_paths = 96;
    let mut specs = Vec::new();
    let mut wave_replay = None;
    let mut limit = usize::MAX;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--db" => db = args.next().ok_or(USAGE)?,
            "--wave" => wave_replay = Some(WaveReplay::SpeedRows),
            "--wave-horizons" => wave_replay = Some(WaveReplay::Horizons),
            "--wave-diagnose" => wave_replay = Some(WaveReplay::Diagnose),
            "--wave-candidates" => wave_replay = Some(WaveReplay::Candidates),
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
    if specs.is_empty() || (wave_replay.is_none() && limit != usize::MAX) {
        return Err(USAGE.into());
    }
    let mut out = std::io::stdout().lock();
    for spec in specs {
        let world = world::load(&spec, 0, &db)?;
        let lines = if let Some(replay) = wave_replay {
            replay_wave(&world, min_paths, limit, &db, replay)?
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
    replay: WaveReplay,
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
            matches!(d.data["map_source"].as_str(), Some("online" | "sparse"))
                && d.data["map_belief"]["paths_fitted"].as_u64().unwrap_or(0) >= min_paths
                && (replay != WaveReplay::Diagnose
                    || (d.data["route_search"]["selection"] == "prepared"
                        && d.data["choice"].is_object()
                        && d.data["firing"]["plan"].is_object()))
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
        let model = record.model;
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
        if matches!(replay, WaveReplay::Diagnose | WaveReplay::Candidates) {
            belief.residual_model = model;
            if let Ok(contacts) =
                serde_json::from_value(data["map_belief"]["contact_points"].clone())
            {
                belief.set_contact_points(contacts);
            }
        }
        state.set_map_belief(Some(belief));
        state.set_clock_ms(clock);
        state.set_energy_outlook(serde_json::from_value(data["firing"]["outlook"].clone()).ok());
        if replay == WaveReplay::Diagnose {
            if let Some(result) = diagnose_choice(&data, &state, &truth, settings, clock, energy) {
                lines.push(json!({
                    "world": world.id, "decision_sequence": decision.seq,
                    "paths_fitted": paths_fitted, "energy": energy, "comparison": result,
                }));
            }
            continue;
        }
        if replay == WaveReplay::Candidates {
            lines.push(json!({
                "world": world.id, "decision_sequence": decision.seq,
                "paths_fitted": paths_fitted, "energy": energy,
                "comparison": compare_candidates(&data, &state, &truth, settings, energy, index)?,
            }));
            continue;
        }
        let wave_samples: &[usize] = if replay == WaveReplay::Horizons {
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
        if replay == WaveReplay::Horizons {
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

fn diagnose_choice(
    data: &Value,
    state: &BotState,
    truth: &PlanetMap,
    mut settings: TargetingSettings,
    clock: i64,
    energy: f64,
) -> Option<Value> {
    let own = state.own_id()?;
    let emitted = &data["choice"];
    let speed = i32::try_from(emitted["velocity"].as_i64()?).ok()?;
    let angle = emitted["angle_degrees"].as_f64()?;
    let target = u32::try_from(emitted["predicted_victim"].as_u64()?).ok()?;
    let ticks = emitted["flight_ticks"].as_u64()?;
    let wait = emitted["wait_ticks"].as_u64()?;
    let deadline =
        clock as f64 + FIRE_LATENCY_MS + (ticks + wait) as f64 * 1000.0 / state.step_rate();
    let recorded = fly(truth, state, own, speed, angle, REPLAY_SAMPLES);
    if let Some(step) = data["angle_step_degrees"]
        .as_u64()
        .and_then(|v| u16::try_from(v).ok())
    {
        settings.angle_step_degrees = step;
    }
    let ordinary = TargetingPolicy::new(settings).decide(state, energy);
    let no_forecast = TargetingPolicy::new(TargetingSettings {
        opponent_forecast: false,
        ..settings
    })
    .decide(state, energy);
    let heuristic = TargetingPolicy::new(TargetingSettings {
        centre_hits: false,
        ..settings
    })
    .with_ranker(Ranker::Heuristic)
    .decide(state, energy);
    let forecast_doom = ordinary
        .opponent_forecast
        .as_ref()
        .map(|forecast| doom_probability(&forecast.kills, target, deadline));
    let samples = 145;
    let (fresh, _) = wave::prepare_with_samples(settings, state, samples, &mut |_, _| true);
    let (fresh, _) = TargetingPolicy::new(settings)
        .with_prepared_route_samples(samples)
        .verify_routes(state, energy, &fresh, true, None);
    let fresh = fresh
        .map(|routes| routes.choose(state, energy, clock))
        .unwrap_or_default();
    let score = |decision: &Decision| {
        json!({
            "choice": decision.choice.map(|choice| json!({
                "victim": choice.predicted_victim, "speed": choice.velocity, "angle": choice.angle_degrees,
                "flight_ticks": choice.flight_ticks, "wait_ticks": choice.wait_ticks,
            })),
            "oracle_hit": oracle_flight_ticks(truth, state, decision.choice).is_some(),
            "wait_reason": decision.wait_reason,
            "model_applied": decision.rerank.is_some_and(|ranker| ranker.applied),
        })
    };
    Some(json!({
        "recorded": {
            "victim": target, "speed": speed, "angle": angle, "flight_ticks": ticks, "wait_ticks": wait,
            "oracle_hit": recorded.is_some_and(|(path, _)| matches!(path.termination,
                Termination::PlayerCollision(victim) if victim != own)),
            "forecast_doom": forecast_doom,
            "would_veto": forecast_doom.is_some_and(|p| p >= settings.doom_threshold),
        },
        "ordinary": score(&ordinary),
        "ordinary_no_forecast": score(&no_forecast),
        "ordinary_heuristic_uncentred": score(&heuristic),
        "fresh_wave": score(&fresh),
    }))
}

fn compare_candidates(
    data: &Value,
    state: &BotState,
    truth: &PlanetMap,
    mut settings: TargetingSettings,
    energy: f64,
    rotation: usize,
) -> Result<Value, String> {
    if let Some(step) = data["angle_step_degrees"]
        .as_u64()
        .and_then(|v| u16::try_from(v).ok())
    {
        settings.angle_step_degrees = step;
    }
    let started = Instant::now();
    let (routes, _) = wave::prepare_with_samples(settings, state, 145, &mut |_, _| true);
    let wave_build_us = started.elapsed().as_micros();
    let policy = TargetingPolicy::new(settings);
    let mut arms = Vec::new();
    let configured = [
        ("ordinary", &[][..], false, false),
        ("seeds", routes.as_slice(), false, false),
        ("reuse", routes.as_slice(), true, false),
        ("thin", routes.as_slice(), true, true),
    ];
    for offset in 0..configured.len() {
        let (name, hints, reuse, thin) = configured[(offset + rotation) % configured.len()];
        let started = Instant::now();
        let (decision, work) =
            policy.decide_with_cached_candidates(state, energy, hints, reuse, thin);
        let search_us = started.elapsed().as_micros();
        arms.push((name, decision, work, search_us));
    }
    arms.rotate_right(rotation % configured.len());
    if arms[1].1.choice != arms[2].1.choice || arms[1].1.wait_reason != arms[2].1.wait_reason {
        return Err("path reuse changed the supplemented targeting choice".into());
    }
    Ok(json!({
        "wave_build_us": wave_build_us, "cached_routes": routes.len(),
        "arms": arms.into_iter().map(|(name, decision, work, search_us)| {
            let ticks = oracle_flight_ticks(truth, state, decision.choice);
            json!({
                "arm": name, "search_us": search_us, "work": work,
                "choice": decision.choice.map(|choice| json!({
                    "angle": choice.angle_degrees, "speed": choice.velocity,
                    "victim": choice.predicted_victim, "wait_ticks": choice.wait_ticks,
                    "flight_ticks": choice.flight_ticks,
                })),
                "oracle_hit": ticks.is_some(), "oracle_flight_ticks": ticks,
                "wait_reason": decision.wait_reason,
            })
        }).collect::<Vec<_>>(),
    }))
}
