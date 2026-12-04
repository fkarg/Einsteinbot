//! Replay of prepared-route verification on recorded decisions: per-stage verification cost and
//! the chosen shot, one JSON line per decision. Each mature decision is replayed twice: routes
//! prepared on the decision's own belief (`same`) and on the previous mature decision's belief
//! (`changed`), both verified against the decision's state, belief and recorded energy.
use crate::targeting::BeliefRecord;
use crate::world::{self, World};
use einsteinbot::protocol::ServerEvent;
use einsteinbot::simulation::ShotObservation;
use einsteinbot::strategy::{BotState, MapBelief, TargetingPolicy, TargetingSettings};
use serde_json::{Value, json};
use std::io::Write;
use std::time::Instant;

const USAGE: &str = "Usage: devtool prepared-verify [--db PATH] [--min-paths N] capture:ID[:MAP]...
  JSON lines on stdout: one per mature recorded decision and arm (same, changed).";

pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let mut db = "einsteinbot.sqlite3".to_owned();
    let mut min_paths = 96;
    let mut specs = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--db" => db = args.next().ok_or(USAGE)?,
            "--min-paths" => min_paths = args.next().and_then(|v| v.parse().ok()).ok_or(USAGE)?,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            _ => specs.push(arg),
        }
    }
    if specs.is_empty() {
        return Err(USAGE.into());
    }
    let mut out = std::io::stdout().lock();
    for spec in specs {
        let world = world::load(&spec, 0, &db)?;
        for line in replay(&world, min_paths) {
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
