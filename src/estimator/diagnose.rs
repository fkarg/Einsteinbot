//! Diagnosis harnesses (ignored tests that print; run with
//! `cargo test --release --lib diagnose -- --ignored --nocapture --test-threads=1`). Truth is used
//! only to score, never inside the estimator. Synthetic worlds follow the W7 generator
//! (`eval::synthetic_world`) with seeds that are not the scorecard cases; live cases are captures
//! with disclosed planets. The replayed paths carry no contacts. The replay and baseline harnesses
//! moved to `devtool eval` (P14).
//!
//! Environment: `SEEDS` (default 7001,7002,7003) and `KS` (default 24) choose the synthetic worlds,
//! `LIVE` (default 40,36,33) the live captures (`-` for none), `PATHS` (default 8) the number of
//! paths (live captures get one more), `THREADS` the thread limit.
use super::fit::{Fit, planet_at, theta_of};
use super::work::TEST_THREADS;
use super::*;
use crate::event_store::EventLog;
use crate::protocol::{Planet, RecordedEvent};
use std::collections::{HashMap, HashSet};

struct Case {
    name: String,
    truth: Vec<Planet>,
    shots: Vec<Shot>,
}

fn exact_shot(obs: ShotObservation) -> Shot {
    Shot::new(obs, None, WorldParameters::default())
}

fn synthetic(seed: u64, k: usize, paths: usize) -> Case {
    let (truth, shots) = eval::synthetic_world(seed, k, paths);
    Case {
        name: format!("synthetic seed {seed} K={k} paths={paths}"),
        truth,
        shots: shots.into_iter().map(exact_shot).collect(),
    }
}

/// The first `paths` distinct paths of the first epoch of a live capture that discloses planets.
fn live(capture: i64, paths: usize) -> Case {
    let events = EventLog::read_capture("einsteinbot.sqlite3", capture).unwrap();
    // `EPOCH=k` (opt-in): the k-th map epoch, an epoch starting where the disclosed planets
    // change (repeated identical `Planets` events stay in it). Without it, the first epoch up to
    // the next `Planets` event, as before.
    let epoch_wanted = std::env::var("EPOCH")
        .ok()
        .and_then(|v| v.parse::<usize>().ok());
    let mut epoch = 0;
    let mut truth = Vec::new();
    let mut seen: Vec<ShotObservation> = Vec::new();
    for stored in events {
        let RecordedEvent::Inbound(event) = stored.event else {
            continue;
        };
        match &event {
            ServerEvent::Planets { planets } if truth.is_empty() => truth = planets.clone(),
            ServerEvent::Planets { planets } if epoch_wanted.is_some() => {
                if *planets != truth {
                    if Some(epoch) == epoch_wanted {
                        break;
                    }
                    epoch += 1;
                    truth = planets.clone();
                    seen.clear();
                }
            }
            // Only the first map epoch.
            ServerEvent::Planets { .. } => break,
            ServerEvent::ShotFin { .. }
                if !truth.is_empty()
                    && seen.len() < paths
                    && epoch_wanted.is_none_or(|e| e == epoch) =>
            {
                let obs = ShotObservation::try_from(&event).unwrap();
                if !seen.contains(&obs) {
                    seen.push(obs);
                }
            }
            _ => {}
        }
    }
    Case {
        name: match epoch_wanted {
            Some(e) => format!("live {capture}e{e} paths={}", seen.len()),
            None => format!("live {capture} paths={}", seen.len()),
        },
        truth,
        shots: seen.into_iter().map(exact_shot).collect(),
    }
}

fn theta_of_planets(planets: &[Planet]) -> Vec<[f64; 3]> {
    planets.iter().map(theta_of).collect()
}

fn env_list(name: &str, default: &str) -> Vec<usize> {
    std::env::var(name)
        .unwrap_or_else(|_| default.into())
        .split(',')
        .filter_map(|v| v.parse().ok())
        .collect()
}

/// The cases the diagnoses run on (see the module documentation).
fn cases() -> Vec<Case> {
    if let Some(threads) = env_list("THREADS", "0").first() {
        TEST_THREADS.store(*threads, Ordering::Relaxed);
    }
    let paths = env_list("PATHS", "8")[0];
    let mut out = Vec::new();
    for k in env_list("KS", "24") {
        for seed in env_list("SEEDS", "7001,7002,7003") {
            out.push(synthetic(seed as u64, k, paths));
        }
    }
    for capture in env_list("LIVE", "40,36,33") {
        out.push(live(capture as i64, paths + 1));
    }
    out
}

fn belief_theta(estimator: &Estimator) -> Vec<[f64; 3]> {
    estimator
        .belief()
        .map(|b| theta_of_planets(&b.map.planets))
        .unwrap_or_default()
}

/// P13 check of the production likelihood (`noise.rs`): for the true map and the true map minus
/// `DROP` central planets (maps not fitted, so the residuals are honest), the model-error
/// scalars estimated by `noise::estimate` from every path's residuals, and the production
/// innovations' chi2/row and lag-1 autocorrelation along each path. Pass (from the prototype):
/// chi2/row near 1 and |lag-1| below 0.1 for both maps. `MODEL=off` uses the floor alone.
#[test]
#[ignore]
fn diagnose_matern_model_error() {
    use super::noise::{ModelError, Noise, Series, estimate, with_noise};
    let drop: usize = std::env::var("DROP")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);
    let off = std::env::var("MODEL").is_ok_and(|v| v == "off");
    let white = std::env::var("FLOOR").is_ok_and(|v| v == "white");
    let world = WorldParameters::default();
    for mut case in cases() {
        if white {
            // Every row kept, its floor treated as white (the prototype's approximation).
            for shot in &mut case.shots {
                shot.path = shot
                    .path
                    .as_ref()
                    .and_then(|p| p.thinned(&(0..p.row_count()).collect::<Vec<_>>()));
            }
        }
        let truth = theta_of_planets(&case.truth);
        let c = [
            world.battlefield_width / 2.0,
            world.battlefield_height / 2.0,
        ];
        let mut order: Vec<usize> = (0..truth.len()).collect();
        order.sort_by(|&a, &b| {
            (truth[a][0] - c[0])
                .hypot(truth[a][1] - c[1])
                .total_cmp(&(truth[b][0] - c[0]).hypot(truth[b][1] - c[1]))
        });
        let partial: Vec<[f64; 3]> = order[drop..].iter().map(|&i| truth[i]).collect();
        let cancelled = AtomicBool::new(false);
        for (label, theta) in [("true", &truth), ("missing", &partial)] {
            let planets: Vec<Planet> = theta.iter().map(|t| planet_at(*t)).collect();
            let started = Instant::now();
            let mut noise = Noise::new(ModelError::PRIOR, &planets, &case.shots, Some(24));
            let raster_ms = started.elapsed().as_secs_f64() * 1e3;
            let series: Vec<Series> = case
                .shots
                .iter()
                .filter_map(|s| s.path.as_ref())
                .map(|p| Series::new(p, &planets, &noise))
                .collect();
            let started = Instant::now();
            noise.model = if off {
                ModelError {
                    scale: 0.0,
                    ..ModelError::PRIOR
                }
            } else {
                estimate(&series, None)
            };
            let estimate_ms = started.elapsed().as_secs_f64() * 1e3;
            if label == "missing" {
                // Far rows only: rows within `rho0` of a missing planet are near-field signatures
                // left for births; they are missing in both the estimate and the score.
                let missing_planets: Vec<[f64; 3]> = truth
                    .iter()
                    .filter(|t| !partial.contains(t))
                    .copied()
                    .collect();
                let mut far_series = Vec::new();
                for p in case.shots.iter().filter_map(|s| s.path.as_ref()) {
                    let mut series = Series::new(p, &planets, &noise);
                    let near: Vec<bool> = (0..p.row_count())
                        .map(|r| {
                            let c = p.center(r);
                            missing_planets
                                .iter()
                                .any(|m| (m[0] - c[0]).hypot(m[1] - c[1]) < noise.rho0)
                        })
                        .collect();
                    series.drop_rows(&near);
                    far_series.push(series);
                }
                let model = estimate(&far_series, None);
                let (mut chi2, mut used, mut total, mut num, mut den) =
                    (0.0, 0usize, 0usize, 0.0, 0.0);
                for series in &far_series {
                    let missing = series.missing();
                    for (v, _) in series.innovations(model) {
                        for (r, x) in v.iter().enumerate() {
                            total += 1;
                            if !missing[r] {
                                used += 1;
                                chi2 += x * x;
                                den += x * x;
                                if r + 1 < v.len() && !missing[r + 1] {
                                    num += x * v[r + 1];
                                }
                            }
                        }
                    }
                }
                println!(
                    "FAR case={:?} rho0={:.1} s100={:.3} l={:.1} far_rows={used}/{total} ({:.0}%) chi2_per_row={:.3} lag1={:.3}",
                    case.name,
                    noise.rho0,
                    model.scale * 100.0,
                    model.length,
                    100.0 * used as f64 / total as f64,
                    chi2 / used.max(1) as f64,
                    num / den
                );
            }
            if std::env::var("GRID").is_ok() {
                for si in 0..9 {
                    let scale = 0.01 * 2f64.powf(si as f64 * 0.5);
                    let line: Vec<String> = (0..9)
                        .map(|li| {
                            let length = 50.0 * 2f64.powf(li as f64 * 0.5);
                            let model = ModelError {
                                scale,
                                length,
                                ..ModelError::PRIOR
                            };
                            format!(
                                "{:.0}",
                                series.iter().map(|s| s.log_likelihood(model)).sum::<f64>()
                            )
                        })
                        .collect();
                    println!(
                        "GRID map={label} s100={:.2} ll(l=50..800)={}",
                        scale * 100.0,
                        line.join(" ")
                    );
                }
            }
            let shots = with_noise(&case.shots, &noise);
            let fit = Fit::new(&shots, world, &cancelled, false, Vec::new());
            let (mut chi2, mut rows, mut num, mut den) = (0.0, 0usize, 0.0, 0.0);
            for (i, shot) in shots.iter().enumerate() {
                let Some(path) = &shot.path else { continue };
                let field = fit.field(i, path, theta);
                for axis in 0..2 {
                    let mut r = vec![0.0; path.row_count()];
                    path.residual(axis, &field[axis], &mut r);
                    for w in r.windows(2) {
                        num += w[0] * w[1];
                    }
                    let ss: f64 = r.iter().map(|v| v * v).sum();
                    den += ss;
                    chi2 += ss;
                    rows += r.len();
                }
            }
            println!(
                "MATERN case={:?} shape=prod map={label} rho0={:.1} s100={:.3} l={:.1} rows={rows} chi2_per_row={:.3} lag1={:.3} raster_ms={raster_ms:.1} estimate_ms={estimate_ms:.0}",
                case.name,
                noise.rho0,
                noise.model.scale * 100.0,
                noise.model.length,
                chi2 / rows as f64,
                num / den
            );
        }
    }
}

/// Capture `CAPTURE` (default 55), first epoch, through the full event path (`observe` on every
/// recorded inbound event, so contacts are classified with the known players; `settle` after
/// each shot): whether a published planet lies within 2 / 15 units of truth planet `PLANET`
/// (default 6, the viewer's 0-based numbering) at 16, 32, 64, 128 paths and at the end, plus the
/// shots and contacts near it.
#[test]
#[ignore]
fn diagnose_full_event_planet() {
    let capture = env_list("CAPTURE", "55")[0] as i64;
    let index = env_list("PLANET", "6")[0];
    if let Some(threads) = env_list("THREADS", "0").first() {
        TEST_THREADS.store(*threads, Ordering::Relaxed);
    }
    // `CONTACTS=0`: fits without the contact term; `CEIL_MS=0`: no slice wall ceiling
    // (deterministic). `QUAL` lines score the whole map at each checkpoint.
    fit::CONTACTS_OFF.store(env_list("CONTACTS", "1")[0] == 0, Ordering::Relaxed);
    let events = EventLog::read_capture("einsteinbot.sqlite3", capture).unwrap();
    let mut estimator = Estimator::default();
    if env_list("CEIL_MS", "-").first() == Some(&0) {
        estimator.settings.slice_ceiling = None;
    }
    let never = AtomicBool::new(false);
    let mut truth: Vec<Planet> = Vec::new();
    let (mut planets_events, mut identical, mut shots) = (0, 0, 0usize);
    let checkpoints = env_list("CHECKPOINTS", "16,32,64,128");
    let qual = |estimator: &Estimator, n: usize, truth: &[Planet]| {
        let case = Case {
            name: format!("capture {capture}"),
            truth: truth.to_vec(),
            shots: (estimator.shots.iter())
                .map(|s| exact_shot(s.obs.clone()))
                .collect(),
        };
        let contacts = estimator.shots.iter().filter(|s| s.contact.is_some());
        println!(
            "QUAL world=live{capture} cfg=contacts{} n={n} contacts={} unmatched={} {}",
            env_list("CONTACTS", "1")[0],
            contacts.count(),
            estimator.belief().map_or(0, |b| b.unmatched_contacts),
            quality(&case, n, &belief_theta(estimator))
        );
    };
    let max_paths = env_list("MAXPATHS", "128")[0];
    let report = |estimator: &Estimator, n: usize, truth: &[Planet]| {
        let t = &truth[index];
        let theta = belief_theta(estimator);
        let nearest = theta
            .iter()
            .map(|p| (p[0] - t.x).hypot(p[1] - t.y))
            .fold(f64::INFINITY, f64::min);
        let contacts = estimator
            .shots
            .iter()
            .filter_map(|s| s.contact.as_ref())
            .filter(|c| {
                ((f64::from(c.point.x) - t.x).hypot(f64::from(c.point.y) - t.y) - t.radius).abs()
                    < 15.0
            })
            .count();
        let near_paths = estimator
            .shots
            .iter()
            .filter(|s| {
                s.obs
                    .points
                    .iter()
                    .any(|p| (f64::from(p.x) - t.x).hypot(f64::from(p.y) - t.y) < t.radius + 60.0)
            })
            .count();
        println!(
            "PLANET capture={capture} index={index} n={n} k={} nearest={nearest:.1} within2={} within15={} contacts_on_surface={contacts} paths_within_r+60={near_paths} truth=({:.0},{:.0},r{:.0})",
            theta.len(),
            nearest <= 2.0,
            nearest <= 15.0,
            t.x,
            t.y,
            t.radius
        );
    };
    for stored in events {
        let RecordedEvent::Inbound(event) = stored.event else {
            continue;
        };
        if let ServerEvent::Planets { planets } = &event {
            planets_events += 1;
            if truth.is_empty() {
                truth = planets.clone();
            } else if *planets == truth {
                // The estimator resets on every `Planets` event; the live map does the same.
                identical += 1;
            } else {
                break;
            }
        }
        let before = estimator.shots.len();
        estimator.observe(&event, &never);
        if estimator.shots.len() > before {
            estimator.settle(&never);
            shots = estimator.shots.len();
            if checkpoints.contains(&shots) {
                report(&estimator, shots, &truth);
                qual(&estimator, shots, &truth);
            }
            if shots >= max_paths {
                break;
            }
        }
    }
    println!(
        "EPOCH capture={capture} planets_events={planets_events} identical_repeats={identical} paths={shots}"
    );
    report(&estimator, shots, &truth);
    qual(&estimator, shots, &truth);
}

/// The scores of `theta` against the truth on the first `n` paths, as the fields of a `QUAL` line
/// (the metrics of `devtool eval`: recall within 2 and 15 units, spurious, exact chi2 relative to
/// the truth's, field RMSE explored/unexplored/whole by `field_score`, flat references `*0`).
fn quality(case: &Case, n: usize, theta: &[[f64; 3]]) -> String {
    use crate::field_score::{FieldStats, score_field};
    let obs: Vec<ShotObservation> = case.shots[..n].iter().map(|s| s.obs.clone()).collect();
    let planets: Vec<Planet> = theta.iter().map(|t| planet_at(*t)).collect();
    let d = |a: &Planet, b: &Planet| (a.x - b.x).hypot(a.y - b.y);
    let recall = |limit: f64| {
        (case.truth.iter())
            .filter(|t| planets.iter().any(|p| d(p, t) < limit))
            .count()
    };
    let spurious = (planets.iter())
        .filter(|p| !case.truth.iter().any(|t| d(p, t) < 15.0))
        .count();
    let chi2 = |m: &[Planet]| eval::exact_chi2(&obs, m).map(|(c, _)| c);
    let ratio = chi2(&planets)
        .zip(chi2(&case.truth))
        .map_or(f64::NAN, |(a, b)| a / b);
    let truth = PlanetMap {
        planets: case.truth.clone(),
    };
    let field = |p: Vec<Planet>| {
        let score = score_field(
            &truth,
            &MapBelief::new(PlanetMap { planets: p }, None),
            &obs,
            WorldParameters::default(),
        );
        let r = |s: &Option<FieldStats>| s.as_ref().and_then(|s| s.vector_rmse).unwrap_or(f64::NAN);
        score.map_or([f64::NAN; 3], |s| {
            [r(&s.explored), r(&s.unexplored), r(&s.whole)]
        })
    };
    let ([fe, fu, fw], [fe0, fu0, fw0]) = (field(planets.clone()), field(vec![]));
    format!(
        "kt={} k={} rec2={} rec15={} spur={spurious} ratio={ratio:.4e} fe={fe:.4e} fu={fu:.4e} fw={fw:.4e} fe0={fe0:.4e} fu0={fu0:.4e} fw0={fw0:.4e}",
        case.truth.len(),
        planets.len(),
        recall(2.0),
        recall(15.0),
    )
}

/// One recorded launch flown again in fp64 on the disclosed planets.
struct Twin {
    obs: ShotObservation,
    /// Exact position after every substep, the launch included.
    substeps: Arc<Vec<[f64; 2]>>,
}

/// The server's integrator (`stepIntegrate` in NewtonWars `simulation.c`) from the recorded
/// launch point for at most the recorded number of ticks, ending at the first planet hit.
fn fly(truth: &[Planet], recorded: &ShotObservation, n: usize) -> Option<Twin> {
    let points = window::without_duplicate_launch(&recorded.points);
    let ticks = points.len().checked_sub(2)?;
    let acc = |p: [f64; 2]| {
        truth.iter().fold([0.0; 2], |a, q| {
            let d = [q.x - p[0], q.y - p[1]];
            let l = (d[0] * d[0] + d[1] * d[1]).sqrt();
            [0, 1].map(|i| a[i] + d[i] / l * (q.mass / (l * l)))
        })
    };
    let (angle, h) = (recorded.angle_degrees.to_radians(), 1.0 / n as f64);
    let mut v = [
        recorded.velocity * angle.cos(),
        -recorded.velocity * angle.sin(),
    ];
    let mut p = [f64::from(points[0].x), f64::from(points[0].y)];
    let mut a = acc(p);
    let mut substeps = vec![p];
    'flight: for _ in 0..ticks {
        for _ in 0..n {
            p = [0, 1].map(|i| p[i] + v[i] * h + a[i] * (0.5 * h * h));
            let b = acc(p);
            v = [0, 1].map(|i| v[i] + (a[i] + b[i]) * (0.5 * h));
            a = b;
            substeps.push(p);
            if (truth.iter()).any(|q| (q.x - p[0]).hypot(q.y - p[1]) <= q.radius) {
                break 'flight;
            }
        }
    }
    // The regular ticks, then the untimed terminal point that every consumer drops.
    let regular = (substeps.len() - 1) / n + 1;
    let round = |p: [f64; 2]| Point {
        x: p[0] as f32,
        y: p[1] as f32,
    };
    let mut points: Vec<Point> = (0..regular).map(|s| round(substeps[s * n])).collect();
    points.push(round(*substeps.last()?));
    (regular >= 8).then(|| Twin {
        obs: ShotObservation {
            points,
            ..recorded.clone()
        },
        substeps: Arc::new(substeps),
    })
}

/// How much better could the map get with a perfect model of the f32 rounding, or with the true
/// positions between ticks? Real launches from captures, flown again in fp64, give the
/// production estimator the same flights with parts of the measurement made exact.
/// `GAMES` (capture ids, first map each), `CHECKS` (paths at which to score), `WORKERS`, `ARMS`.
#[test]
#[ignore]
fn diagnose_measurement_ceiling() {
    use super::window::exact_twin::{self, Arm};
    use crate::simulation::simulate_corrected_targeting_shot;
    let arm = |ticks, nodes, all_nodes| Arm {
        ticks,
        nodes,
        all_nodes,
    };
    let arms = [
        ("production", arm(false, false, false)),
        ("all_nodes", arm(false, false, true)),
        ("exact_ticks", arm(true, false, true)),
        ("exact_between", arm(false, true, true)),
        ("exact_both", arm(true, true, true)),
    ];
    TEST_THREADS.store(1, Ordering::Relaxed);
    let world = WorldParameters::default();
    let checks = env_list("CHECKS", "16,32");
    let most = *checks.iter().max().unwrap();
    let held_out = 60;
    let games: Vec<(usize, Vec<Planet>, Vec<Twin>)> = env_list("GAMES", "33,60")
        .into_iter()
        .map(|id| {
            let db = rusqlite::Connection::open_with_flags(
                "einsteinbot.sqlite3",
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .unwrap();
            let mut query = db
                .prepare("SELECT event_json FROM events WHERE capture_id = ?1 AND event_type IN ('planets', 'shot_fin') ORDER BY sequence")
                .unwrap();
            let mut rows = query.query([id as i64]).unwrap();
            let (mut truth, mut twins, mut keys) = (vec![], vec![], HashSet::new());
            let mut off = vec![];
            while let Some(row) = rows.next().unwrap() {
                let text: String = row.get(0).unwrap();
                let RecordedEvent::Inbound(event) = serde_json::from_str(&text).unwrap() else {
                    continue;
                };
                match &event {
                    ServerEvent::Planets { planets } if truth.is_empty() => truth = planets.clone(),
                    ServerEvent::Planets { planets } if *planets != truth => break,
                    ServerEvent::ShotFin { .. } if !truth.is_empty() => {
                        let recorded = ShotObservation::try_from(&event).unwrap();
                        let Some(twin) = fly(&truth, &recorded, world.substeps_per_tick) else {
                            continue;
                        };
                        if keys.insert(exact_twin::key(&twin.obs.points)) {
                            let real = window::without_duplicate_launch(&recorded.points);
                            off.push(
                                (twin.obs.points.iter().zip(real).take(8))
                                    .map(|(a, b)| f64::from((a.x - b.x).hypot(a.y - b.y)))
                                    .fold(0.0, f64::max),
                            );
                            twins.push(twin);
                        }
                    }
                    _ => {}
                }
                if twins.len() == most + held_out {
                    break;
                }
            }
            assert!(
                twins.len() > most,
                "capture {id}: only {} usable paths",
                twins.len()
            );
            off.sort_by(f64::total_cmp);
            println!(
                "GAME {id} twins={} deviation from recording over 8 ticks: median={:.1e} p90={:.1e}",
                twins.len(),
                off[off.len() / 2],
                off[off.len() * 9 / 10]
            );
            (id, truth, twins)
        })
        .collect();
    let wanted = env_list("ARMS", "0,1,2,3,4");
    let jobs: Vec<(usize, usize)> = (0..games.len())
        .flat_map(|g| wanted.iter().map(move |&a| (g, a)))
        .collect();
    work::par_map(&jobs, env_list("WORKERS", "8")[0], |&(g, a)| {
        let (id, truth, twins) = &games[g];
        let (label, arm) = arms[a];
        let started = Instant::now();
        let map: HashMap<_, _> = twins
            .iter()
            .map(|t| (exact_twin::key(&t.obs.points), t.substeps.clone()))
            .collect();
        exact_twin::install(Some((arm, Arc::new(map))));
        let mut estimator = Estimator::new(Settings {
            slice_ceiling: None,
            audit_enabled: false,
            threads: 1,
            ..Settings::default()
        });
        let never = AtomicBool::new(false);
        for (i, twin) in twins[..most.min(twins.len())].iter().enumerate() {
            estimator.observe(
                &ServerEvent::ShotFin {
                    player_id: twin.obs.player_id,
                    angle: twin.obs.angle_degrees,
                    velocity: twin.obs.velocity,
                    points: twin.obs.points.clone(),
                },
                &never,
            );
            estimator.settle(&never);
            if !checks.contains(&(i + 1)) {
                continue;
            }
            let belief = estimator.belief().unwrap();
            let found = &belief.map.planets;
            // Distance of every truth planet to the nearest found one.
            let mut near: Vec<f64> = truth
                .iter()
                .map(|t| {
                    (found.iter().map(|p| (p.x - t.x).hypot(p.y - t.y)))
                        .fold(f64::INFINITY, f64::min)
                })
                .collect();
            near.sort_by(f64::total_cmp);
            let recall = |limit: f64| near.iter().filter(|d| **d <= limit).count();
            // Later launches of the same game, flown on the belief as the aiming code does.
            // A shot is good while it stays within a player radius (4 units) of the true flight.
            let mut worst: Vec<f64> = twins[most..]
                .iter()
                .map(|t| {
                    let regular = t.obs.points.len() - 1;
                    let predicted = simulate_corrected_targeting_shot(
                        &belief.map,
                        belief.residual_correction.as_ref(),
                        &t.obs,
                        world,
                        regular,
                        &[],
                        0.0,
                    )
                    .unwrap();
                    if predicted.points.len() < regular {
                        return f64::INFINITY;
                    }
                    (predicted.points.iter().zip(&t.obs.points[..regular]))
                        .map(|(a, b)| f64::from((a.x - b.x).hypot(a.y - b.y)))
                        .fold(0.0, f64::max)
                })
                .collect();
            worst.sort_by(f64::total_cmp);
            println!(
                "ARM {label} game={id} n={} k={} rec2={} rec15={} pos_err={:.3e} good={}/{} worst_med={:.3e} worst_q25={:.3e} scale={:.1e} white={:.1e} secs={:.1}",
                i + 1,
                found.len(),
                recall(2.0),
                recall(15.0),
                near[recall(15.0) / 2],
                worst.iter().filter(|d| **d <= 4.0).count(),
                worst.len(),
                worst[worst.len() / 2],
                worst[worst.len() / 4],
                estimator.model.scale,
                estimator.model.white,
                started.elapsed().as_secs_f64()
            );
        }
        exact_twin::install(None);
    });
}
