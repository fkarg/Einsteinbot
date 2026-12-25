//! `devtool eval`: one configuration on one world at one fidelity (paths), deterministic, as a
//! metrics JSON; cached by (revision, config hash, world, fidelity, mode).
use crate::config::{Config, fnv1a};
use crate::targeting::{self, BeliefRecord, Outcome, par_map, score_once, situations, summary};
use crate::world::{self, World};
use einsteinbot::estimator::{Estimator, SearchLimit, exact_chi2, shot_position_rmse};
use einsteinbot::field_score::score_field;
use einsteinbot::map::PlanetMap;
use einsteinbot::protocol::{Planet, ServerEvent};
use einsteinbot::simulation::{ShotObservation, WorldParameters};
use einsteinbot::strategy::{MapBelief, TargetingPolicy};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

const USAGE: &str = "Usage: devtool eval --world synth:SEED[:K] | w1:SEED[:DISTANCE] | capture:ID[:MAP] [--config cfg.json] [--paths N] [--mode estimator|targeting|both] [--belief recorded|refit] [--situations N] [--checkpoints 4,8,16,32,60] [--contact-metrics] [--compare-opponent-forecast] [--threads N] [--db PATH] [--cache DIR | --no-cache] [--out metrics.json]
Deterministic: slices are never cut by the wall clock (the config's slice_ceiling_ms is ignored) and no audit runs.
Estimator metrics at each checkpoint (paths): recall within 2 and 15 units, spurious planets, chi2 ratio to the truth on the exact likelihood, field RMSE explored/unexplored/whole (flat in *_flat), prequential path RMSE; work counters.
--contact-metrics: score the first observed contact per planet and recognition by the next recorded decision, using the settled causal replay of a capture prefix.
--compare-short-angles: replay capture decisions with verified shorter angles and compare angle bytes and oracle hits.
Targeting: captures replay the recorded decisions (beliefs as recorded or refit by this config's estimator; wasted = victim killed first); synthetic worlds score --situations generated decisions at each checkpoint. Shots are scored on the true map.";

pub struct Args {
    pub world: String,
    pub config: Option<String>,
    pub paths: usize,
    pub mode: String,
    pub belief: String,
    pub situations: usize,
    pub checkpoints: Vec<usize>,
    pub contact_metrics: bool,
    /// Capture targeting replays: also replay with `opponent_forecast` off and compare (P9).
    pub compare_opponent_forecast: bool,
    pub compare_short_angles: bool,
    pub threads: usize,
    pub db: String,
    pub cache: Option<PathBuf>,
    pub out: Option<String>,
}

pub fn parse(mut args: impl Iterator<Item = String>) -> Result<Option<Args>, String> {
    let mut a = Args {
        world: String::new(),
        config: None,
        paths: 60,
        mode: "both".into(),
        belief: "refit".into(),
        situations: 16,
        checkpoints: vec![4, 8, 16, 32, 60],
        contact_metrics: false,
        compare_opponent_forecast: false,
        compare_short_angles: false,
        threads: 1,
        db: "einsteinbot.sqlite3".into(),
        cache: Some(PathBuf::from("target/devtool-cache")),
        out: None,
    };
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        let num = |v: String| v.parse::<usize>().map_err(|e| format!("{v}: {e}"));
        match arg.as_str() {
            "--world" => a.world = value()?,
            "--config" => a.config = Some(value()?),
            "--paths" => a.paths = num(value()?)?,
            "--mode" => a.mode = value()?,
            "--belief" => a.belief = value()?,
            "--situations" => a.situations = num(value()?)?,
            "--checkpoints" => {
                a.checkpoints = value()?
                    .split(',')
                    .map(|v| num(v.to_owned()))
                    .collect::<Result<_, _>>()?
            }
            "--threads" => a.threads = num(value()?)?.max(1),
            "--contact-metrics" => a.contact_metrics = true,
            "--compare-opponent-forecast" => a.compare_opponent_forecast = true,
            "--compare-short-angles" => a.compare_short_angles = true,
            "--db" => a.db = value()?,
            "--cache" => a.cache = Some(PathBuf::from(value()?)),
            "--no-cache" => a.cache = None,
            "--out" => a.out = Some(value()?),
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(None);
            }
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    if a.world.is_empty() {
        return Err(format!("--world is required\n{USAGE}"));
    }
    if !["estimator", "targeting", "both"].contains(&a.mode.as_str()) {
        return Err("--mode must be estimator, targeting or both".into());
    }
    if !["recorded", "refit"].contains(&a.belief.as_str()) {
        return Err("--belief must be recorded or refit".into());
    }
    if a.contact_metrics && (!a.world.starts_with("capture:") || a.mode == "targeting") {
        return Err("--contact-metrics requires a capture and estimator evaluation".into());
    }
    if a.compare_short_angles && (!a.world.starts_with("capture:") || a.mode == "estimator") {
        return Err("--compare-short-angles requires a capture and targeting evaluation".into());
    }
    Ok(Some(a))
}

pub fn revision() -> (String, bool) {
    (
        option_env!("EINSTEINBOT_GIT_REVISION")
            .unwrap_or("unknown")
            .to_owned(),
        option_env!("EINSTEINBOT_GIT_DIRTY").is_none_or(|d| d == "true"),
    )
}

pub fn run(args: Args) -> Result<(), String> {
    let config = Config::load(args.config.as_deref())?;
    if config.estimator.removal_after_slices.is_some() {
        return Err("early removal needs a quiet recovery control in devtool schedule".into());
    }
    let (revision, dirty) = revision();
    // A capture world depends on the database it is read from (and on its size while recording).
    let source = if args.world.starts_with("capture:") {
        let meta = std::fs::metadata(&args.db).map_err(|e| format!("{}: {e}", args.db))?;
        let path = std::fs::canonicalize(&args.db).map_err(|e| e.to_string())?;
        format!("{}@{}", path.display(), meta.len())
    } else {
        String::new()
    };
    let key = format!(
        "{revision}|{}|{}{source}|paths={}|mode={}|belief={}|situations={}|checkpoints={:?}|contact_metrics={}|compare_short_angles={}",
        config.hash(),
        args.world,
        args.paths,
        args.mode,
        args.belief,
        args.situations,
        args.checkpoints,
        args.contact_metrics,
        args.compare_short_angles
    );
    let cache_file = args
        .cache
        .as_ref()
        .filter(|_| !dirty)
        .map(|dir| dir.join(format!("{:016x}.json", fnv1a(key.as_bytes()))));
    if let Some(file) = &cache_file
        && let Ok(text) = std::fs::read_to_string(file)
        && serde_json::from_str::<Value>(&text).is_ok_and(|v| v["cache_key"] == json!(key))
    {
        return emit(&args, &text);
    }
    if dirty && args.cache.is_some() {
        eprintln!("devtool eval: uncommitted source, result not cached");
    }
    let world = world::load(&args.world, args.paths, &args.db)?;
    let metrics = evaluate(&world, &config, &args);
    let mut out = json!({
        "cache_key": key,
        "revision": revision,
        "source_changes": dirty,
        "config_hash": config.hash(),
        "config": serde_json::from_str::<Value>(&config.canonical()).unwrap(),
        "world": world.id,
        "fidelity": {"paths": args.paths},
        "mode": args.mode,
    });
    for (k, v) in metrics.as_object().unwrap() {
        out[k] = v.clone();
    }
    let text = serde_json::to_string_pretty(&out).unwrap();
    if let Some(file) = &cache_file {
        std::fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
        let tmp = file.with_extension(format!("tmp{}", std::process::id()));
        std::fs::write(&tmp, &text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, file).map_err(|e| e.to_string())?;
    }
    emit(&args, &text)
}

fn emit(args: &Args, text: &str) -> Result<(), String> {
    match &args.out {
        Some(path) => std::fs::write(path, text).map_err(|e| format!("{path}: {e}")),
        None => {
            println!("{text}");
            Ok(())
        }
    }
}

pub(crate) fn cpu_seconds() -> f64 {
    // SAFETY: getrusage only writes the struct it is given.
    unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut usage);
        let t = |v: libc::timeval| v.tv_sec as f64 + v.tv_usec as f64 * 1e-6;
        t(usage.ru_utime) + t(usage.ru_stime)
    }
}

fn distance(a: &Planet, b: &Planet) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// Recall, spurious, chi2 ratio and field errors of `planets` after the paths `obs`.
pub(super) fn score_map(world: &World, planets: &[Planet], obs: &[ShotObservation]) -> Value {
    let truth = &world.truth;
    let found = |t: &Planet, limit: f64| planets.iter().any(|p| distance(p, t) <= limit);
    let recall = |limit: f64| truth.iter().filter(|t| found(t, limit)).count();
    let spurious = planets
        .iter()
        .filter(|p| !truth.iter().any(|t| distance(p, t) <= 15.0))
        .count();
    let chi2 = |m: &[Planet]| exact_chi2(obs, m).map(|(c, _)| c);
    let ratio = chi2(planets).zip(chi2(truth)).map(|(a, b)| a / b);
    let truth_map = PlanetMap {
        planets: truth.clone(),
    };
    let w = WorldParameters::default();
    let belief = MapBelief::new(
        PlanetMap {
            planets: planets.to_vec(),
        },
        None,
    );
    let flat = MapBelief::new(PlanetMap { planets: vec![] }, None);
    let field = |b: &MapBelief| score_field(&truth_map, b, obs, w);
    let rmse =
        |s: &Option<einsteinbot::field_score::FieldStats>| s.as_ref().and_then(|s| s.vector_rmse);
    let (f, f0) = (field(&belief), field(&flat));
    json!({
        "k_true": truth.len(),
        "k": planets.len(),
        "recall2": recall(2.0),
        "recall15": recall(15.0),
        "spurious": spurious,
        "intended_recall15": world.intended.iter().filter(|&&i| found(&truth[i], 15.0)).count(),
        "chi2_ratio": ratio,
        "field_explored_rmse": f.as_ref().and_then(|f| rmse(&f.explored)),
        "field_unexplored_rmse": f.as_ref().and_then(|f| rmse(&f.unexplored)),
        "field_whole_rmse": f.as_ref().and_then(|f| rmse(&f.whole)),
        "field_explored_rmse_flat": f0.as_ref().and_then(|f| rmse(&f.explored)),
        "field_unexplored_rmse_flat": f0.as_ref().and_then(|f| rmse(&f.unexplored)),
        "field_whole_rmse_flat": f0.as_ref().and_then(|f| rmse(&f.whole)),
    })
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    (!v.is_empty()).then(|| v[v.len() / 2])
}

/// What the estimator replay leaves for scoring.
struct Replay {
    /// Belief after each distinct path (index = paths - 1).
    after_path: Vec<BeliefRecord>,
    /// Event index of each distinct path.
    path_event: Vec<usize>,
    first_unprocessed_seq: i64,
    checkpoints: Vec<Value>,
    work: Value,
}

/// The estimator on the world's events up to `paths` distinct paths, settled after every path.
fn replay(world: &World, config: &Config, args: &Args) -> Replay {
    let mut settings = config.estimator.clone();
    settings.slice_ceiling = None;
    settings.audit_enabled = false;
    settings.threads = args.threads;
    let mut estimator = Estimator::new(settings);
    let never = AtomicBool::new(false);
    let paths = world.paths();
    let last_needed = args.paths.min(paths.len());
    let mut cps: Vec<usize> = args
        .checkpoints
        .iter()
        .copied()
        .filter(|&n| n < args.paths.min(paths.len()))
        .collect();
    cps.push(args.paths.min(paths.len()));
    let world_params = WorldParameters::default();
    let (cpu0, wall0) = (cpu_seconds(), Instant::now());
    let mut out = Replay {
        after_path: vec![],
        path_event: vec![],
        first_unprocessed_seq: paths
            .get(last_needed)
            .map_or(i64::MAX, |(i, _)| world.events[*i].seq),
        checkpoints: vec![],
        work: Value::Null,
    };
    let (mut evaluations, mut slowest_ms, mut violations, mut time_cuts) = (0u64, 0.0f64, 0, 0);
    let mut part_ms: std::collections::BTreeMap<einsteinbot::estimator::Part, f64> =
        std::collections::BTreeMap::new();
    let mut part_calls: std::collections::BTreeMap<einsteinbot::estimator::Part, u64> =
        std::collections::BTreeMap::new();
    let (mut pred, mut pred_flat): (Vec<f64>, Vec<f64>) = (vec![], vec![]);
    let flat = PlanetMap { planets: vec![] };
    let mut observed: Vec<ShotObservation> = Vec::new();
    for (i, ev) in world.events.iter().enumerate() {
        if out.after_path.len() >= last_needed {
            break;
        }
        if i < world.start
            && !matches!(
                ev.event,
                ServerEvent::PlayerPosition { .. } | ServerEvent::PlayerLeave { .. }
            )
        {
            continue;
        }
        let next = out.after_path.len();
        let is_new_path = paths.get(next).is_some_and(|(j, _)| *j == i);
        if !is_new_path {
            // What the live map feed passes (no `Planets`: a fresh estimator needs no reset, and a
            // repeated identical `Planets` event inside the map must not wipe it).
            if matches!(
                ev.event,
                ServerEvent::PlayerPosition { .. } | ServerEvent::PlayerLeave { .. }
            ) {
                estimator.observe(&ev.event, &never);
            }
            continue;
        }
        let obs = &paths[next].1;
        // Prequential: the new path against the map published before it.
        let map = estimator.belief().map_or(flat.clone(), |b| b.map.clone());
        if let (Ok(Some(a)), Ok(Some(b))) = (
            shot_position_rmse(&map, obs, world_params),
            shot_position_rmse(&flat, obs, world_params),
        ) {
            pred.push(a);
            pred_flat.push(b);
        }
        let started = Instant::now();
        estimator.observe(&ev.event, &never);
        estimator.settle(&never);
        let ms = started.elapsed().as_secs_f64() * 1e3;
        observed.push(obs.clone());
        let report = estimator.current_update_report();
        evaluations += report.evaluations;
        for part in &report.parts {
            *part_ms.entry(part.part).or_insert(0.0) += part.total_ms;
            *part_calls.entry(part.part).or_insert(0) += part.calls;
        }
        violations += usize::from(!report.violations.is_empty());
        let belief = estimator.belief();
        time_cuts +=
            usize::from(belief.is_some_and(|b| b.search_limit == Some(SearchLimit::TimeBudget)));
        slowest_ms = slowest_ms.max(ms);
        let record = BeliefRecord {
            paths_fitted: belief.and_then(|b| b.paths_fitted),
            sparse: false,
            planets: belief.map_or(vec![], |b| b.map.planets.clone()),
            model: belief.and_then(|b| b.residual_model),
        };
        let n = observed.len();
        if cps.contains(&n) {
            let mut row = score_map(world, &record.planets, &observed);
            row["paths"] = json!(n);
            row["evaluations"] = json!(evaluations);
            row["cpu_s"] = json!(cpu_seconds() - cpu0);
            row["pred_rmse_median"] = json!(median(pred.clone()));
            row["pred_rmse_flat_median"] = json!(median(pred_flat.clone()));
            row["search_limit"] = json!(belief.and_then(|b| b.search_limit));
            row["count_limit_detected_at"] =
                json!(belief.and_then(|b| b.count_limit.as_ref()?.detected_at_path));
            out.checkpoints.push(row);
        }
        out.after_path.push(record);
        out.path_event.push(i);
    }
    let n = out.after_path.len().min(args.paths).max(1);
    out.work = json!({
        "paths": out.after_path.len(),
        "rays": estimator.ray_work(),
        "breadth": estimator.breadth_work(),
        "slice_stops": estimator.slice_stops(),
        "evaluations": evaluations,
        "evaluations_per_path": evaluations as f64 / n as f64,
        "part_ms": part_ms,
        "part_calls": part_calls,
        "cpu_s": cpu_seconds() - cpu0,
        "wall_s": wall0.elapsed().as_secs_f64(),
        "slowest_update_ms": slowest_ms,
        "ceiling_violations": violations,
        "time_budget_cuts": time_cuts,
        "threads": args.threads,
    });
    // Score frozen fits only after replay. Captures can supply held-out paths
    // beyond the requested fit prefix. Truncated horizons remain visible.
    if config.estimator.search.trace_birth_labels {
        let mut menus = Vec::new();
        for menu in estimator.birth_menus() {
            let n = menu.paths;
            let score = |planets: &[Planet]| {
                let mut row = score_map(world, planets, &observed[..n]);
                let map = PlanetMap {
                    planets: planets.to_vec(),
                };
                let errors: Vec<_> = paths[n..]
                    .iter()
                    .take(64)
                    .map(|(_, obs)| shot_position_rmse(&map, obs, world_params).ok().flatten())
                    .collect();
                row["errors"] = json!(errors);
                row
            };
            let labels: Vec<_> = menu
                .trials
                .iter()
                .map(|trial| {
                    trial.as_ref().map(|fit| {
                        let distance_to_truth = fit.planets.last().and_then(|p| {
                            world
                                .truth
                                .iter()
                                .map(|q| distance(p, q))
                                .min_by(f64::total_cmp)
                        });
                        json!({
                            "gain": fit.gain, "ms": fit.ms, "result": score(&fit.planets),
                            "new_dist": distance_to_truth
                        })
                    })
                })
                .collect();
            menus.push(
                json!({"n":n, "gap":menu.gap, "parent":score(&menu.parent), "labels":labels}),
            );
        }
        out.work["birth_menus"] = json!(menus);
    }
    out
}

/// Truth identifies a shared scoring cohort from endpoints. At each checkpoint the replay uses
/// no later observations, but each preceding path has had its full per-path search budget.
fn contact_metrics(world: &World, replay: &Replay, limit_seq: i64) -> Value {
    let mut seen_contact = vec![false; world.truth.len()];
    let mut rows = Vec::new();
    for (path, &event_index) in replay.path_event.iter().enumerate() {
        let event = &world.events[event_index];
        let ServerEvent::ShotFin { points, .. } = &event.event else {
            continue;
        };
        let Some(endpoint) = points.last() else {
            continue;
        };
        let Some((index, planet)) = world.truth.iter().enumerate().find(|(_, planet)| {
            (planet.x - f64::from(endpoint.x)).hypot(planet.y - f64::from(endpoint.y))
                <= planet.radius + 0.1
        }) else {
            continue;
        };
        if std::mem::replace(&mut seen_contact[index], true) {
            continue;
        }
        let matches = |record: &BeliefRecord| {
            record
                .planets
                .iter()
                .any(|candidate| (candidate.x - planet.x).hypot(candidate.y - planet.y) < 10.0)
        };
        let known_with_paths = |n: usize| {
            n.checked_sub(1)
                .and_then(|i| replay.after_path.get(i))
                .is_some_and(matches)
        };
        let next_decision = world
            .decisions
            .get(world.decisions.partition_point(|d| d.seq <= event.seq))
            .filter(|d| d.seq < limit_seq);
        let known_by_next_decision = next_decision.map(|decision| {
            known_with_paths(
                replay
                    .path_event
                    .partition_point(|&i| world.events[i].seq < decision.seq),
            )
        });
        rows.push(json!({
            "planet_index": index,
            "contact_sequence": event.seq,
            "contact_path": path + 1,
            "next_decision_sequence": next_decision.map(|d| d.seq),
            "known_before_contact": known_with_paths(path),
            "known_by_next_decision": known_by_next_decision,
            "known_at_final_path": known_with_paths(replay.after_path.len()),
        }));
    }
    json!({"first_contacts": rows})
}

fn evaluate(world: &World, config: &Config, args: &Args) -> Value {
    let wants_targeting = args.mode != "estimator";
    let refit_decisions = wants_targeting && world.is_capture() && args.belief == "refit";
    let needs_estimator =
        args.mode != "targeting" || refit_decisions || (wants_targeting && !world.is_capture());
    let replay = needs_estimator.then(|| replay(world, config, args));
    let mut out = json!({});
    if let Some(r) = &replay
        && args.mode != "targeting"
    {
        out["estimator"] = json!({"checkpoints": r.checkpoints, "work": r.work});
        if args.contact_metrics {
            out["estimator"]["contacts"] = contact_metrics(world, r, r.first_unprocessed_seq);
        }
    }
    if !wants_targeting {
        return out;
    }
    if world.is_capture() {
        // Decisions before the (paths + 1)-th distinct path.
        let paths = world.paths();
        let limit_seq = paths
            .get(args.paths)
            .map_or(i64::MAX, |(i, _)| world.events[*i].seq);
        let beliefs: Vec<Option<BeliefRecord>> = world
            .decisions
            .iter()
            .map(|d| {
                if d.seq >= limit_seq {
                    return None;
                }
                match replay.as_ref().filter(|_| args.belief == "refit") {
                    None => Some(BeliefRecord::recorded(&d.data)),
                    Some(r) => {
                        let n = r
                            .path_event
                            .iter()
                            .filter(|&&i| world.events[i].seq < d.seq)
                            .count();
                        Some(n.checked_sub(1).map_or(
                            BeliefRecord {
                                paths_fitted: None,
                                sparse: false,
                                planets: vec![],
                                model: None,
                            },
                            |k| r.after_path[k].clone(),
                        ))
                    }
                }
            })
            .collect();
        let outcomes = targeting::replay_capture(world, config.targeting, &beliefs, args.threads);
        out["targeting"] = summary(&outcomes);
        out["targeting"]["belief"] = json!(args.belief);
        if args.compare_short_angles {
            let mut short_settings = config.targeting;
            short_settings.experiment_short_angles = true;
            let short = targeting::replay_capture(world, short_settings, &beliefs, args.threads);
            out["targeting"]["short_angle_comparison"] =
                targeting::short_angle_comparison(&outcomes, &short);
            out["targeting"]["short_angles"] = summary(&short);
        }
        if args.compare_opponent_forecast && config.targeting.opponent_forecast {
            let mut own_only = config.targeting;
            own_only.opponent_forecast = false;
            let base = targeting::replay_capture(world, own_only, &beliefs, args.threads);
            out["targeting"]["opponent_forecast"] =
                targeting::forecast_comparison(&outcomes, &base);
            out["targeting"]["own_only"] = summary(&base);
        }
    } else {
        let r = replay
            .as_ref()
            .expect("synthetic targeting needs the estimator");
        let truth = PlanetMap {
            planets: world.truth.clone(),
        };
        let seed = fnv1a(world.id.as_bytes());
        let set = situations(seed, &world.truth, args.situations);
        let policy = TargetingPolicy::new(config.targeting);
        let mut all: Vec<Outcome> = Vec::new();
        let mut rows = Vec::new();
        let paths = world.paths();
        for cp in r
            .checkpoints
            .iter()
            .map(|c| c["paths"].as_u64().unwrap() as usize)
        {
            let history: Vec<ShotObservation> =
                paths[..cp].iter().map(|(_, o)| o.clone()).collect();
            let belief = r.after_path[cp - 1].belief(&history);
            let outcomes: Vec<Outcome> = par_map(set.len(), args.threads, |i| {
                let mut state = set[i].state(&history);
                state.set_map_belief(Some(belief.clone()));
                score_once(&policy, &truth, &state, set[i].energy)
            });
            let mut row = summary(&outcomes);
            row["paths"] = json!(cp);
            rows.push(row);
            all.extend(outcomes);
        }
        out["targeting"] = summary(&all);
        out["targeting"]["checkpoints"] = json!(rows);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{Decision, Ev};
    use einsteinbot::protocol::Point;

    #[test]
    fn discarded_birth_trials_score_future_paths_without_changing_the_search() {
        let args = parse(
            ["--world", "synth:7001", "--paths", "4"]
                .into_iter()
                .map(String::from),
        )
        .unwrap()
        .unwrap();
        let world = world::load(&args.world, 4, &args.db).unwrap();
        let mut config = Config::default();
        config.estimator.search.joint_refits = 1;
        let plain = replay(&world, &config, &args);
        assert!(plain.work.get("birth_menus").is_none());
        config.estimator.search.trace_birth_labels = true;
        let traced = replay(&world, &config, &args);
        assert_eq!(traced.work["evaluations"], plain.work["evaluations"]);
        for (a, b) in traced.after_path.iter().zip(&plain.after_path) {
            assert_eq!(a.planets, b.planets);
        }
        let menus = traced.work["birth_menus"].as_array().unwrap();
        assert!(
            menus
                .iter()
                .any(|m| m["labels"].as_array().unwrap().len() == 3)
        );
        let first = &menus[0];
        assert_eq!(first["n"], 1);
        assert_eq!(
            first["labels"][0]["result"]["errors"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
    }

    #[test]
    fn contact_score_uses_only_paths_before_the_recorded_decision() {
        let planet = Planet {
            x: 100.0,
            y: 120.0,
            mass: 2_700.0,
            radius: 30.0,
        };
        let shot = |seq| Ev {
            seq,
            ts: seq,
            bot: None,
            event: ServerEvent::ShotFin {
                player_id: 1,
                angle: 0.0,
                velocity: 15.0,
                points: vec![Point { x: 70.0, y: 120.0 }],
            },
        };
        let world = World {
            id: "capture:1:0".into(),
            truth: vec![planet.clone()],
            events: vec![shot(10), shot(12)],
            start: 0,
            decisions: vec![Decision {
                seq: 11,
                ts: 11,
                bot: "bot".into(),
                data: Value::Null,
            }],
            end_ts: i64::MAX,
            intended: vec![],
        };
        let replay = Replay {
            after_path: vec![
                BeliefRecord {
                    paths_fitted: None,
                    sparse: false,
                    planets: vec![],
                    model: None,
                },
                BeliefRecord {
                    paths_fitted: None,
                    sparse: false,
                    planets: vec![planet],
                    model: None,
                },
            ],
            path_event: vec![0, 1],
            first_unprocessed_seq: i64::MAX,
            checkpoints: vec![],
            work: Value::Null,
        };
        let report = contact_metrics(&world, &replay, i64::MAX);
        assert_eq!(
            report["first_contacts"],
            json!([{
                "planet_index": 0,
                "contact_sequence": 10,
                "contact_path": 1,
                "next_decision_sequence": 11,
                "known_before_contact": false,
                "known_by_next_decision": false,
                "known_at_final_path": true
            }])
        );
    }
}
