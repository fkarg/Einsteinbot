//! `devtool aim-pool-data`: re-run the current targeting search on each recorded online decision
//! and export every predicted hit it ranks (not only the recorded top five), in heuristic order,
//! with path features, the frozen-roster oracle label and whether the recorded game repositioned
//! the victim before the impact (P7 offline screen).
use crate::targeting::{PLAYER_RADIUS, fly, history, wasted};
use crate::world;
use einsteinbot::estimator::{ResidualModel, residual_correction};
use einsteinbot::in_flight::FIRE_LATENCY_MS;
use einsteinbot::map::{PlanetMap, Vec2};
use einsteinbot::simulation::{Termination, WorldParameters};
use einsteinbot::strategy::hit_model::{self, PathFeatures};
use einsteinbot::strategy::{
    BotState, EnergyOutlook, MapBelief, Ranker, TargetingPolicy, TargetingSettings,
};
use rayon::prelude::*;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};

const USAGE: &str = "Usage: devtool aim-pool-data CAPTURE[:MAP] [--rate R (4)] [--db PATH]
  JSON on stdout: per online decision, every predicted hit of the current search in heuristic
  order. The search runs at the recorded energy plus one second of regeneration (`--rate` per
  second) and ranks with the wait until each velocity is affordable, as live firing control does.
  `--ranker model` reranks with the hit model (the order is then the model's; for timing, with
  `search_us` and the `rerank` record per decision; run with RAYON_NUM_THREADS=1 for clean times).";

pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let (mut spec, mut rate, mut db) = (None, 4.0, "einsteinbot.sqlite3".to_owned());
    let mut ranker = Ranker::Heuristic;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--rate" => {
                rate = args
                    .next()
                    .and_then(|v| v.parse::<f64>().ok())
                    .filter(|r| *r > 0.0)
                    .ok_or(USAGE)?
            }
            "--db" => db = args.next().ok_or(USAGE)?,
            "--ranker" => {
                ranker = match args.next().as_deref() {
                    Some("heuristic") => Ranker::Heuristic,
                    Some("model") => Ranker::Model,
                    _ => return Err(USAGE.into()),
                }
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            _ if spec.is_none() && !arg.starts_with("--") => spec = Some(arg),
            _ => return Err(USAGE.into()),
        }
    }
    let spec = spec.ok_or(USAGE)?;
    let spec = if spec.contains(':') {
        spec
    } else {
        format!("{spec}:0")
    };
    let world = world::load_with_coverage(&format!("capture:{spec}"), 0, &db)?;
    let truth = PlanetMap {
        planets: world.truth.clone(),
    };
    let (repos, fins) = history(&world);
    let max_samples = TargetingSettings::default().max_simulation_ticks;
    // Each bot's replayed state at every decision.
    let mut states: HashMap<&str, (BotState, usize)> = HashMap::new();
    let mut cases = Vec::new();
    for decision in &world.decisions {
        let (state, cursor) = states.entry(&decision.bot).or_default();
        while *cursor < world.events.len() && world.events[*cursor].seq < decision.seq {
            let event = &world.events[*cursor];
            if event.bot.as_ref().is_none_or(|bot| *bot == decision.bot) {
                state.observe_at(&event.event, event.ts);
            }
            *cursor += 1;
        }
        if decision.data["map_source"] == "online" {
            cases.push((decision, state.clone()));
        }
    }
    let decisions: Vec<Value> = cases
        .par_iter()
        .filter_map(|(decision, state)| {
            let data = &decision.data;
            let own = state.own_id()?;
            let energy = data["energy"].as_f64()?;
            let paths_fitted = data["map_belief"]["paths_fitted"].as_u64()? as usize;
            let model: ResidualModel =
                serde_json::from_value(data["map_belief"]["residual_model"].clone()).ok()?;
            let map = PlanetMap {
                planets: serde_json::from_value(data["map_belief"]["planets"].clone()).ok()?,
            };
            let prefix: Vec<_> = fins
                .iter()
                .filter(|(seq, ..)| *seq < decision.seq)
                .take(paths_fitted)
                .map(|(.., path)| path.clone())
                .collect();
            if prefix.len() != paths_fitted {
                return None;
            }
            let mut belief = MapBelief::new(map.clone(), None);
            if data["map_belief"]["residual_correction"].is_object() {
                belief.residual_correction = residual_correction(&map, &prefix, Some(model)).1.ok();
            }
            belief.residual_model = Some(model);
            belief.paths_fitted = Some(paths_fitted);
            let correction = belief.residual_correction.clone();
            let covered: BTreeSet<(i32, i32)> =
                serde_json::from_value(data["bot_state"]["covered_cells"].clone()).ok()?;
            let mut state = state.clone();
            state.set_map_belief(Some(belief));
            state.set_clock_ms(decision.ts);
            state.set_energy_outlook(Some(EnergyOutlook {
                energy,
                per_step: rate / 60.0,
            }));
            let settings = TargetingSettings {
                angle_step_degrees: data["angle_step_degrees"].as_u64().unwrap_or(10) as u16,
                ..TargetingSettings::default()
            };
            let search_energy = (energy + rate).min(200.0);
            let started = std::time::Instant::now();
            let result = TargetingPolicy::new(settings)
                .with_recorded_hits(usize::MAX)
                .with_ranker(ranker)
                .decide(&state, search_energy);
            let search_us = started.elapsed().as_micros() as u64;
            let players: Vec<(u32, Vec2)> = state
                .player_positions()
                .iter()
                .map(|(id, p)| (*id, Vec2::new(f64::from(p.x), f64::from(p.y))))
                .collect();
            let launch = state.player_positions().get(&own)?.clone();
            let ms_per_tick = 1000.0 / state.step_rate();
            let candidates: Vec<Value> = result
                .top_hits
                .iter()
                .filter_map(|hit| {
                    let (path, _) = fly(
                        &truth,
                        &state,
                        own,
                        hit.velocity,
                        hit.angle_degrees,
                        max_samples,
                    )?;
                    let features: Option<PathFeatures> = hit_model::path_features(
                        &map,
                        correction.as_ref(),
                        WorldParameters::default(),
                        &hit_model::Shot {
                            own,
                            launch: &launch,
                            velocity: hit.velocity,
                            angle_degrees: hit.angle_degrees,
                            victim: hit.victim,
                        },
                        &players,
                        &covered,
                        max_samples,
                        PLAYER_RADIUS,
                    );
                    let fire_ms =
                        decision.ts as f64 + FIRE_LATENCY_MS + hit.wait_ticks as f64 * ms_per_tick;
                    let impact_ms = fire_ms + hit.flight_ticks as f64 * ms_per_tick;
                    Some(json!({
                        "velocity": hit.velocity,
                        "angle_degrees": hit.angle_degrees,
                        "victim": hit.victim,
                        "flight_ticks": hit.flight_ticks.saturating_sub(1),
                        "wait_ticks": hit.wait_ticks,
                        "miss_distance": hit.miss_distance,
                        "score": hit.score,
                        "victim_doom": hit.victim_doom,
                        "victim_bounty": hit.victim_bounty,
                        "victim_energy": hit.victim_energy,
                        "hit": path.termination == Termination::PlayerCollision(hit.victim),
                        "wasted": wasted(
                            &repos,
                            hit.victim,
                            own,
                            decision.ts,
                            fire_ms as i64,
                            impact_ms,
                        ),
                        "path": features,
                    }))
                })
                .collect();
            (!candidates.is_empty()).then(|| {
                json!({
                    "sequence": decision.seq,
                    "bot": decision.bot,
                    "paths_fitted": paths_fitted,
                    "noise_scale": model.scale,
                    "planets": map.planets.len(),
                    "energy": energy,
                    "search_energy": search_energy,
                    "hits": result.hits,
                    "choice": result.choice.map(|c| json!({
                        "velocity": c.velocity,
                        "angle_degrees": c.angle_degrees,
                        "victim": c.predicted_victim,
                    })),
                    "wait_reason": result.wait_reason,
                    "search_us": search_us,
                    "rerank": result.rerank,
                    "candidates": candidates,
                })
            })
        })
        .collect();
    if decisions.is_empty() {
        return Err(format!("{} has no online decisions with hits", world.id));
    }
    serde_json::to_writer(
        std::io::stdout().lock(),
        &json!({
            "schema": 2,
            "world": world.id,
            "rate": rate,
            "decisions": decisions,
        }),
    )
    .map_err(|error| error.to_string())
}
