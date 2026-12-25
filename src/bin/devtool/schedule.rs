//! `devtool schedule`: the estimator under live timing (formerly the `SCHEDULE` mode of the
//! `diagnose_replay` test). A path arrives every `--period-ms` of wall clock; in between the
//! estimator takes slices as the live map's worker thread does, and a timer thread sets the
//! pre-emption flag at each arrival as the live map's `observe` does. Reports the publish lag
//! (path arrival to its map being published), the recall timeline, the process CPU time per path
//! and the full-row refit's work (completed, wasted, gaps between completions). Not
//! deterministic: the wall clock cuts and pre-empts the slices.
use crate::config::Config;
use crate::world;
use einsteinbot::estimator::Estimator;
use einsteinbot::field_score::score_field;
use einsteinbot::map::PlanetMap;
use einsteinbot::protocol::{Planet, ServerEvent};
use einsteinbot::simulation::{ShotObservation, WorldParameters};
use einsteinbot::strategy::MapBelief;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

fn first_field_threshold(
    timeline: impl IntoIterator<Item = (f64, Option<f64>)>,
    threshold: f64,
) -> Option<f64> {
    timeline
        .into_iter()
        .find_map(|(time, error)| error.filter(|error| *error <= threshold).map(|_| time))
}

/// The publication from which the field stays within `threshold` for the rest of the replay.
fn sustained_field_threshold(timeline: &[(f64, Option<f64>)], threshold: f64) -> Option<f64> {
    let start = timeline
        .iter()
        .rposition(|(_, error)| error.is_none_or(|error| error > threshold))
        .map_or(0, |last_miss| last_miss + 1);
    timeline.get(start).map(|(time, _)| *time)
}

/// Time-weighted mean of the error over `[0, end]`, holding each publication's error until the
/// next one and `flat` before the first (and for unscored publications).
fn time_mean_error(timeline: &[(f64, Option<f64>)], flat: f64, end: f64) -> f64 {
    let mut steps = vec![(0.0, flat)];
    steps.extend(
        timeline
            .iter()
            .map(|(time, error)| (time.min(end), error.unwrap_or(flat))),
    );
    let area: f64 = steps
        .iter()
        .zip(steps.iter().skip(1).map(|(time, _)| *time).chain([end]))
        .map(|((start, error), stop)| (stop - start) * error)
        .sum();
    area / end
}

type Publication = (f64, usize, Vec<Planet>);

fn available(publications: &[Publication], deadline: f64) -> Option<&Publication> {
    publications.iter().rev().find(|p| p.0 <= deadline)
}

fn opening_quality(
    truth: PlanetMap,
    prefix: &[ShotObservation],
    publications: Vec<(f64, Vec<Planet>)>,
    end_ms: f64,
) -> serde_json::Value {
    let publications = &publications[..publications.partition_point(|(ms, _)| *ms <= end_ms)];
    let rmse = |planets| {
        let belief = MapBelief::new(PlanetMap { planets }, None);
        score_field(&truth, &belief, prefix, WorldParameters::default())?
            .explored?
            .vector_rmse
    };
    let flat = rmse(vec![]);
    let threshold = flat.map(|error| error * 0.5);
    let timeline: Vec<_> = publications
        .iter()
        .map(|(time, planets)| (*time, rmse(planets.clone())))
        .collect();
    let reached =
        threshold.and_then(|threshold| first_field_threshold(timeline.iter().copied(), threshold));
    let sustained = threshold.and_then(|threshold| sustained_field_threshold(&timeline, threshold));
    let mean_ratio = flat
        .filter(|flat| *flat > 0.0)
        .map(|flat| time_mean_error(&timeline, flat, end_ms) / flat);
    let localized_six_ms = publications.iter().find_map(|(time, planets)| {
        let found = truth
            .planets
            .iter()
            .filter(|t| planets.iter().any(|p| (p.x - t.x).hypot(p.y - t.y) <= 2.0))
            .count();
        (found >= 6).then_some(*time)
    });
    json!({
        "coverage_paths": prefix.len(),
        "publications": publications.len(),
        "first_planet_ms": publications.iter().find(|(_, planets)| !planets.is_empty()).map(|(time, _)| time),
        "explored_flat_rmse": flat,
        "explored_rmse_threshold": threshold,
        "first_field_threshold_ms": reached,
        "sustained_field_threshold_ms": sustained,
        "mean_explored_rmse_ratio": mean_ratio,
        "first_six_localized_ms": localized_six_ms,
        "final_explored_rmse": timeline.last().and_then(|(_, error)| *error),
    })
}

/// Without pre-finish player positions the estimator cannot distinguish
/// possible surface contacts from player hits. Ignore duplicate paths and
/// earlier maps while retaining roster updates, as in deterministic eval.
pub(super) fn observe_path<'a>(
    estimator: &mut Estimator,
    preceding: impl Iterator<Item = &'a ServerEvent>,
    path: &ServerEvent,
    never: &AtomicBool,
) -> Option<MapBelief> {
    for event in preceding {
        if matches!(
            event,
            ServerEvent::PlayerPosition { .. } | ServerEvent::PlayerLeave { .. }
        ) {
            estimator.observe(event, never);
        }
    }
    estimator.observe(path, never)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_arrivals_preserve_bursts_and_reject_clock_reversal() {
        assert_eq!(
            recorded_offsets([500, 500, 531, 590].into_iter()).unwrap(),
            [0, 0, 31, 90]
        );
        assert!(recorded_offsets([500, 560, 520].into_iter()).is_err());
    }

    #[test]
    fn deadline_excludes_late_publications_and_preserves_a_lagging_prefix() {
        let feed = vec![(20., 1, vec![]), (29., 1, vec![]), (31., 3, vec![])];
        assert!(available(&feed, 19.).is_none());
        assert_eq!(available(&feed, 30.).unwrap().0, 29.);
        assert_eq!(available(&feed, 31.).unwrap().1, 3);
    }

    #[test]
    fn replay_uses_only_the_roster_before_each_path() {
        let player = |player_id, x| ServerEvent::PlayerPosition {
            player_id,
            x,
            y: 100.,
        };
        let path = ServerEvent::ShotFin {
            player_id: 1,
            angle: 0.,
            velocity: 2.,
            points: (95..=100)
                .map(|x| einsteinbot::protocol::Point {
                    x: x as f32,
                    y: 100.,
                })
                .collect(),
        };
        let mut estimator = Estimator::default();
        let never = AtomicBool::new(false);
        let events = [
            player(1, 1800.),
            player(2, 100.),
            ServerEvent::PlayerLeave { player_id: 2 },
        ];
        let belief = observe_path(&mut estimator, events.iter(), &path, &never).unwrap();
        assert_eq!(belief.unmatched_contacts, 1);
        let mut estimator = Estimator::default();
        let hit = observe_path(&mut estimator, events[..2].iter(), &path, &never).unwrap();
        assert_eq!(hit.unmatched_contacts, 0);
    }

    #[test]
    fn opening_quality_ignores_publications_after_the_last_arrival() {
        let late = (
            11.,
            vec![Planet {
                x: 100.,
                y: 100.,
                mass: 1000.,
                radius: 21.,
            }],
        );
        let result = opening_quality(
            PlanetMap { planets: vec![] },
            &[],
            vec![(10., vec![]), late],
            10.,
        );
        assert_eq!(result["publications"], 1);
        assert!(result["first_planet_ms"].is_null());
    }

    #[test]
    fn first_field_threshold_crossing_uses_publication_time() {
        assert_eq!(
            first_field_threshold(
                [
                    (20.0, None),
                    (43.0, Some(0.6)),
                    (71.0, Some(0.5)),
                    (91.0, Some(0.1))
                ],
                0.5
            ),
            Some(71.0)
        );
        assert_eq!(first_field_threshold([(70.0, Some(0.51))], 0.5), None);
    }

    #[test]
    fn sustained_field_threshold_starts_after_the_last_miss() {
        let timeline = [
            (20.0, Some(0.4)),
            (43.0, Some(0.6)),
            (71.0, Some(0.5)),
            (91.0, Some(0.1)),
        ];
        assert_eq!(sustained_field_threshold(&timeline, 0.5), Some(71.0));
        assert_eq!(sustained_field_threshold(&timeline[..2], 0.5), None);
        assert_eq!(
            sustained_field_threshold(&[(5.0, None), (9.0, Some(0.1))], 0.5),
            Some(9.0)
        );
    }

    #[test]
    fn time_mean_error_holds_each_publication_until_the_next() {
        // Flat 1.0 for 10 ms, 0.5 for 10 ms, unscored (flat) for 10 ms, 0.2 for 10 ms.
        let timeline = [(10.0, Some(0.5)), (20.0, None), (30.0, Some(0.2))];
        assert!((time_mean_error(&timeline, 1.0, 40.0) - 0.675).abs() < 1e-12);
        // A publication after the end adds nothing.
        assert_eq!(time_mean_error(&[(50.0, Some(0.0))], 1.0, 40.0), 1.0);
    }
}

// Preserve simultaneous arrivals. No estimator time is available between them.
fn recorded_offsets(times: impl Iterator<Item = i64>) -> Result<Vec<u64>, String> {
    let mut offsets = Vec::new();
    let mut first = None;
    for ts in times {
        let start = *first.get_or_insert(ts);
        let offset = ts
            .checked_sub(start)
            .and_then(|v| u64::try_from(v).ok())
            .ok_or("invalid path timestamp")?;
        if offsets.last().is_some_and(|&prev| offset < prev) {
            return Err("path timestamps run backwards".into());
        }
        offsets.push(offset);
    }
    Ok(offsets)
}

pub fn run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let (mut spec, mut config_path, mut db) =
        (String::new(), None, "einsteinbot.sqlite3".to_owned());
    let (mut paths, mut period_ms, mut threads) = (60usize, 1000u64, 0usize);
    let mut score_opening = false;
    let mut evidence = false;
    let mut drain = false;
    let mut checkpoints = Vec::new();
    let mut recorded = false;
    let mut target_lags = Vec::new();
    let mut target_oracle = false;
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--world" => spec = value()?,
            "--config" => config_path = Some(value()?),
            "--db" => db = value()?,
            "--paths" => paths = value()?.parse().map_err(|e| format!("{e}"))?,
            "--period-ms" => period_ms = value()?.parse().map_err(|e| format!("{e}"))?,
            "--threads" => threads = value()?.parse().map_err(|e| format!("{e}"))?,
            "--checkpoints" => {
                for n in value()?.split(',') {
                    checkpoints.push(n.parse::<usize>().map_err(|e| e.to_string())?);
                }
            }
            "--recorded" => recorded = true,
            "--target-oracle" => target_oracle = true,
            "--target-lags" => {
                for n in value()?.split(',') {
                    target_lags.push(n.parse::<usize>().map_err(|e| e.to_string())?);
                }
            }
            "--evidence" => evidence = true,
            "--drain" => drain = true,
            "--opening-quality" => score_opening = true,
            _ => {
                println!(
                    "Usage: devtool schedule --world SPEC [--config cfg.json] [--paths N] [--period-ms MS (1000) | --recorded] [--target-lags 0,1,2,4,8,16 [--target-oracle]] [--threads N (all cores)] [--db PATH] [--opening-quality] [--evidence] [--drain] [--checkpoints 8,12,64,112,160]\nJSON lines: one per path (publish lag, planets, recall within 2 units) and a summary (worst/p90/median lag, why slices stopped). Opening quality scores the publication timeline against a fixed first-12-path coverage region after timing. Evidence compares timed and settled prefixes with explicit oracle targeting. Drain separately times remaining ordinary work after arrivals stop."
                );
                return Ok(());
            }
        }
    }
    let config = Config::load(config_path.as_deref())?;
    if config.estimator.search.trace_birth_labels {
        return Err("trace_birth_labels is for deterministic devtool eval runs".into());
    }
    let world = world::load(&spec, paths, &db)?;
    let mut settings = config.estimator.clone();
    if threads > 0 {
        settings.threads = threads;
    }
    let mut estimator = Estimator::new(settings);
    let never = AtomicBool::new(false);
    if evidence
        && (world.truth.is_empty() || checkpoints.is_empty() || (world.is_capture() && !recorded))
    {
        return Err("--evidence needs truth, --checkpoints and --recorded for captures".into());
    }
    let shots = world.paths();
    let total = shots.len().min(paths);
    if total == 0 || (recorded && !world.is_capture()) {
        return Err("schedule needs paths and --recorded needs a capture".into());
    }
    if !target_lags.is_empty() && (!recorded || threads == 0) {
        return Err("--target-lags requires --recorded and positive --threads".into());
    }
    if target_oracle && target_lags.is_empty() {
        return Err("--target-oracle requires --target-lags".into());
    }
    let offsets = if recorded {
        recorded_offsets(shots[..total].iter().map(|(i, _)| world.events[*i].ts))?
    } else {
        (0..total).map(|i| period_ms * i as u64).collect()
    };
    let end_ms = if recorded {
        offsets[total - 1]
    } else {
        period_ms * total as u64
    };
    if score_opening && end_ms == 0 {
        return Err("opening quality requires positive duration".into());
    }
    let recall = |e: &Estimator| {
        let planets = e.belief().map_or(vec![], |b| b.map.planets.clone());
        let hit = world
            .truth
            .iter()
            .filter(|t| planets.iter().any(|p| (p.x - t.x).hypot(p.y - t.y) <= 2.0))
            .count();
        (planets.len(), hit)
    };
    // Median and largest distance of a true planet to the nearest one of the published map.
    let position_error = |e: &Estimator| {
        let planets = &e.belief()?.map.planets;
        let mut errors: Vec<f64> = (world.truth.iter())
            .map(|t| {
                (planets.iter().map(|p| (p.x - t.x).hypot(p.y - t.y))).fold(f64::INFINITY, f64::min)
            })
            .collect();
        errors.sort_by(f64::total_cmp);
        Some([*errors.get(errors.len() / 2)?, *errors.last()?])
    };
    let t0 = Instant::now();
    let cpu0 = crate::eval::cpu_seconds();
    // The live map's `observe` sets the flag when a path is queued; here a timer sets it at each
    // arrival. The worker clears it before it looks for queued work, as `live_map` does.
    let preempt = Arc::new(AtomicBool::new(false));
    let timer = {
        let preempt = Arc::clone(&preempt);
        let arrivals = offsets.clone();
        std::thread::spawn(move || {
            for &ms in &arrivals[1..] {
                let arrival = t0 + Duration::from_millis(ms);
                std::thread::sleep(arrival.saturating_duration_since(Instant::now()));
                preempt.store(true, Ordering::SeqCst);
            }
        })
    };
    let mut lags = Vec::with_capacity(total);
    // Wall-clock times of completed full-row refits, for the gaps between them.
    let mut completions = Vec::new();
    let mut completed = 0;
    let mut recovery_steps = 0;
    let mut publications = Vec::new();
    let mut timed_beliefs = Vec::new();
    let mut record = |belief: Option<MapBelief>| {
        let Some(belief) = belief else { return };
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        if evidence || !target_lags.is_empty() {
            timed_beliefs.push((ms, belief.clone()));
        }
        if score_opening || !checkpoints.is_empty() {
            publications.push((ms, belief.paths_fitted.unwrap_or(0), belief.map.planets));
        }
    };
    let mut phase_ms = std::collections::BTreeMap::new();
    let mut pending_at_arrival = 0;
    let mut record_work = |estimator: &Estimator| {
        for part in estimator.current_update_report().parts {
            *phase_ms.entry(part.part).or_insert(0.0) += part.total_ms;
        }
    };
    let mut cursor = 0;
    for (n, &(index, _)) in shots.iter().take(total).enumerate() {
        let arrival = t0 + Duration::from_millis(offsets[n]);
        loop {
            preempt.store(false, Ordering::SeqCst);
            if Instant::now() >= arrival {
                break;
            }
            let recovery = estimator.recovery_pending();
            if estimator.search_pending() || recovery {
                recovery_steps += usize::from(recovery);
                record(estimator.step_until(&never, &preempt));
                if estimator.polish_work().completed > completed {
                    completed = estimator.polish_work().completed;
                    completions.push(t0.elapsed().as_secs_f64() * 1e3);
                }
            } else {
                std::thread::sleep(arrival.saturating_duration_since(Instant::now()));
            }
        }
        if n > 0 {
            pending_at_arrival += usize::from(estimator.search_pending());
            record_work(&estimator);
        }
        // What an aim just before this arrival used.
        let error = position_error(&estimator);
        record(observe_path(
            &mut estimator,
            world.events[cursor..index].iter().map(|ev| &ev.event),
            &world.events[index].event,
            &never,
        ));
        cursor = index + 1;
        let lag = arrival.elapsed().as_secs_f64() * 1e3;
        lags.push(lag);
        let (k, hit) = recall(&estimator);
        println!(
            "{}",
            json!({"path": n + 1, "publish_lag_ms": lag, "t_ms": t0.elapsed().as_secs_f64() * 1e3, "k": k, "recall2": hit, "position_error": error, "full_refits": completions.len()})
        );
    }
    timer
        .join()
        .map_err(|_| "timer thread panicked".to_owned())?;
    let cpu_per_path_ms = (crate::eval::cpu_seconds() - cpu0) * 1e3 / total.max(1) as f64;
    let mut gaps: Vec<f64> = completions.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_by(f64::total_cmp);
    let work = estimator.polish_work();
    lags.sort_by(f64::total_cmp);
    let q = |q: f64| {
        lags.get(((lags.len() as f64 * q).ceil() as usize).saturating_sub(1))
            .copied()
    };
    let (k, hit) = recall(&estimator);
    record_work(&estimator);
    let mut summary = json!({"world": world.id, "paths": total, "period_ms": period_ms, "recovery_steps": recovery_steps,
               "pending_at_arrival": pending_at_arrival, "part_ms":phase_ms,"rays":estimator.ray_work(),"breadth":estimator.breadth_work(), "worst_publish_lag_ms": q(1.0),
               "p99_lag_ms": q(0.99), "p90_lag_ms": q(0.9), "median_lag_ms": q(0.5), "k": k, "recall2": hit, "k_true": world.truth.len(),
               "cpu_per_path_ms": cpu_per_path_ms, "polish": work, "slice_stops": estimator.slice_stops(),
               "polish_wasted_fraction": work.wasted_evaluations as f64 / work.evaluations.max(1) as f64,
               "polish_gap_ms_median": gaps.get(gaps.len() / 2), "polish_gap_ms_worst": gaps.last()});
    if recorded {
        summary["period_ms"] = serde_json::Value::Null;
        summary["recorded_ms"] = json!(end_ms);
    }
    if !target_lags.is_empty() {
        summary["target_lags"] = crate::counterfactual::report(
            &world,
            &timed_beliefs,
            &target_lags,
            threads,
            &db,
            total,
            target_oracle,
        )?;
    }
    if evidence {
        summary["evidence"] = crate::evidence::report(
            &world,
            &db,
            &config.estimator,
            &offsets,
            &timed_beliefs,
            &checkpoints,
        )?;
    }
    if drain {
        // Do not feed the extra publications into the timed opening score.
        let start = Instant::now();
        estimator.settle(&never);
        let ms = start.elapsed().as_secs_f64() * 1000.;
        let (k, hit) = recall(&estimator);
        summary["drain"] = json!({"ms":ms,"k":k,"recall2":hit,"recovery_pending":estimator.recovery_pending(),
            "slice_stops": estimator.slice_stops()});
    }
    // Score the map available immediately before the following arrival,
    // including the case where the estimator has fallen behind. Never use
    // drain publications or the final path without a full observation gap.
    if !checkpoints.is_empty() {
        let observations: Vec<_> = shots
            .iter()
            .take(total)
            .map(|(_, obs)| (*obs).clone())
            .collect();
        let mut rows = Vec::new();
        for n in checkpoints.into_iter().filter(|&n| n > 0 && n < total) {
            let deadline = offsets[n] as f64;
            let (fitted, planets) = available(&publications, deadline)
                .map_or((0, &[][..]), |(_, k, p)| (*k, p.as_slice()));
            let mut row = crate::eval::score_map(&world, planets, &observations[..n]);
            row["paths"] = json!(n);
            row["deadline_ms"] = json!(offsets[n]);
            row["paths_fitted"] = json!(fitted);
            rows.push(row);
        }
        summary["checkpoints"] = json!(rows);
    }
    if score_opening {
        let prefix: Vec<_> = shots
            .iter()
            .take(total.min(12))
            .map(|(_, observation)| (*observation).clone())
            .collect();
        summary["opening_quality"] = opening_quality(
            PlanetMap {
                planets: world.truth,
            },
            &prefix,
            publications.into_iter().map(|(t, _, p)| (t, p)).collect(),
            end_ms as f64,
        );
    }
    println!("{summary}");
    Ok(())
}
