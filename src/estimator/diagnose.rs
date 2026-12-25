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
use super::window::exact_twin::{self, Arm};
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

/// The server's integrator (`stepIntegrate` in NewtonWars `simulation.c`): the position after
/// every substep, launch included, up to the first planet hit, the margin or `ticks` ticks.
fn integrate(
    planets: &[Planet],
    start: [f64; 2],
    angle_degrees: f64,
    velocity: f64,
    ticks: usize,
) -> Vec<[f64; 2]> {
    let world = WorldParameters::default();
    let n = world.substeps_per_tick;
    let acc = |p: [f64; 2]| {
        planets.iter().fold([0.0; 2], |a, q| {
            let d = [q.x - p[0], q.y - p[1]];
            let l = (d[0] * d[0] + d[1] * d[1]).sqrt();
            [0, 1].map(|i| a[i] + d[i] / l * (q.mass / (l * l)))
        })
    };
    let (angle, h) = (angle_degrees.to_radians(), 1.0 / n as f64);
    let mut v = [velocity * angle.cos(), -velocity * angle.sin()];
    let mut p = start;
    let mut a = acc(p);
    let mut substeps = vec![p];
    let extent = [world.battlefield_width, world.battlefield_height];
    for _ in 0..ticks * n {
        p = [0, 1].map(|i| p[i] + v[i] * h + a[i] * (0.5 * h * h));
        let b = acc(p);
        v = [0, 1].map(|i| v[i] + (a[i] + b[i]) * (0.5 * h));
        a = b;
        substeps.push(p);
        if (planets.iter()).any(|q| (q.x - p[0]).hypot(q.y - p[1]) <= q.radius)
            || (0..2).any(|i| p[i] < -world.margin || p[i] > extent[i] + world.margin)
        {
            break;
        }
    }
    substeps
}

/// `recorded` flown again on the disclosed planets, for at most its recorded number of ticks.
fn fly(truth: &[Planet], recorded: &ShotObservation, n: usize) -> Option<Twin> {
    let points = window::without_duplicate_launch(&recorded.points);
    let substeps = integrate(
        truth,
        [f64::from(points[0].x), f64::from(points[0].y)],
        recorded.angle_degrees,
        recorded.velocity,
        points.len().checked_sub(2)?,
    );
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

/// The disclosed planets and the first `limit` distinct launches, flown again, of the first map
/// of capture `id`.
fn load_twins(id: usize, limit: usize) -> (Vec<Planet>, Vec<Twin>) {
    let world = WorldParameters::default();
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
        if twins.len() == limit {
            break;
        }
    }
    off.sort_by(f64::total_cmp);
    println!(
        "GAME {id} twins={} deviation from recording over 8 ticks: median={:.1e} p90={:.1e}",
        twins.len(),
        off[off.len() / 2],
        off[off.len() * 9 / 10]
    );
    (truth, twins)
}

/// How much better could the map get with a perfect model of the f32 rounding, or with the true
/// positions between ticks? Real launches from captures, flown again in fp64, give the
/// production estimator the same flights with parts of the measurement made exact.
/// `GAMES` (capture ids, first map each), `CHECKS` (paths at which to score), `WORKERS`, `ARMS`.
#[test]
#[ignore]
fn diagnose_measurement_ceiling() {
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
            let (truth, twins) = load_twins(id, most + held_out);
            assert!(twins.len() > most, "capture {id}: too few usable paths");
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

/// Substep positions between the received ticks under `planets`, using nothing the bot lacks: per
/// tick interval the integrator's recurrence `x[m+1] - 2 x[m] + x[m-1] = h^2 a(x[m])` with both
/// ends at the received ticks, solved by fixed-point iteration from the chord.
fn between_ticks(planets: &[Planet], points: &[Point], n: usize) -> Vec<[f64; 2]> {
    let map = PlanetMap {
        planets: planets.to_vec(),
    };
    let ticks: Vec<[f64; 2]> = points[..points.len() - 1]
        .iter()
        .map(|p| [f64::from(p.x), f64::from(p.y)])
        .collect();
    let h2 = 1.0 / (n * n) as f64;
    let mut out = vec![ticks[0]];
    for ends in ticks.windows(2) {
        let chord =
            |m: usize, i: usize| ends[0][i] + (ends[1][i] - ends[0][i]) * m as f64 / n as f64;
        let mut x: Vec<[f64; 2]> = (0..=n).map(|m| [0, 1].map(|i| chord(m, i))).collect();
        for _ in 0..8 {
            // Twice-summed accelerations, then the straight line that restores the far end.
            let (mut slope, mut offset) = ([0.0; 2], vec![[0.0; 2]; n + 1]);
            for m in 1..n {
                let p = crate::map::Vec2 {
                    x: x[m][0],
                    y: x[m][1],
                };
                let a = map.acceleration(p).map_or([0.0; 2], |a| [a.x, a.y]);
                slope = [0, 1].map(|i| slope[i] + h2 * a[i]);
                offset[m + 1] = [0, 1].map(|i| offset[m][i] + slope[i]);
            }
            for m in 1..n {
                x[m] =
                    [0, 1].map(|i| chord(m, i) + offset[m][i] - offset[n][i] * m as f64 / n as f64);
            }
        }
        out.extend_from_slice(&x[1..]);
    }
    out
}

/// The late-round version of `diagnose_measurement_ceiling`: the complete map fitted on `PATHS`
/// (default 240) launches, judged on fans of 36 directions from up to 40 later player launches,
/// flown to a planet, the margin or the server's 2000-tick limit. `launch` is the true map with the launch point moved
/// within its f32 rounding: the bot knows its own position no better, so no map can beat it.
#[test]
#[ignore]
fn diagnose_late_measurement_ceiling() {
    use super::noise::{ModelError, Noise, Series, WINDOW, apply, estimate};
    const DEBRIS_SPEED: f64 = 3.0;
    const HORIZONS: [usize; 6] = [50, 100, 200, 400, 800, 1600];
    let arms = [
        ("launch", None),
        ("production", Some((false, false, false))),
        ("all_nodes", Some((false, false, true))),
        ("exact_ticks", Some((true, false, true))),
        ("exact_between", Some((false, true, true))),
        ("exact_both", Some((true, true, true))),
        // Realizable: substeps from the received ticks and the current map (`between_ticks`).
        ("map_between", Some((false, true, true))),
    ];
    TEST_THREADS.store(1, Ordering::Relaxed);
    let world = WorldParameters::default();
    let n = world.substeps_per_tick;
    let paths = env_list("PATHS", "240")[0];
    let ids = env_list("GAMES", "56,62");
    // (truth, fitted launches, held-out launches with their true flights)
    let games = work::par_map(&ids, env_list("WORKERS", "5")[0], |&id| {
        let (truth, mut twins) = load_twins(id, paths + 600);
        if twins.len() <= paths {
            println!("SKIP game={id}: only {} usable paths", twins.len());
            return (truth, vec![], vec![]);
        }
        let later = twins.split_off(paths);
        let held: Vec<(ShotObservation, Vec<[f64; 2]>)> = later
            .into_iter()
            .filter(|t| t.obs.velocity != DEBRIS_SPEED)
            .take(40)
            .flat_map(|t| (0..36).map(move |k| (t.obs.clone(), k)))
            .map(|(mut obs, k)| {
                obs.angle_degrees += 10.0 * f64::from(k);
                let p = &obs.points[0];
                let start = [f64::from(p.x), f64::from(p.y)];
                let flight = integrate(&truth, start, obs.angle_degrees, obs.velocity, 2000);
                (obs, flight)
            })
            .collect();
        (truth, twins, held)
    });
    let jobs: Vec<(usize, usize)> = (0..games.len())
        .filter(|g| !games[*g].2.is_empty())
        .flat_map(|g| (0..arms.len()).map(move |a| (g, a)))
        .collect();
    work::par_map(&jobs, env_list("WORKERS", "5")[0], |&(g, a)| {
        let (truth, twins, held) = &games[g];
        let started = Instant::now();
        let mut model = ModelError::PRIOR;
        let map = if let Some((ticks, nodes, all_nodes)) = arms[a].1 {
            let arm = Arm {
                ticks,
                nodes,
                all_nodes,
            };
            let prepare = |planets: &[Planet]| -> Vec<Shot> {
                let positions: HashMap<_, _> = twins
                    .iter()
                    .map(|t| {
                        let substeps = if arms[a].0 == "map_between" {
                            Arc::new(between_ticks(planets, &t.obs.points, n))
                        } else {
                            t.substeps.clone()
                        };
                        (exact_twin::key(&t.obs.points), substeps)
                    })
                    .collect();
                exact_twin::install(Some((arm, Arc::new(positions))));
                let shots = twins.iter().map(|t| exact_shot(t.obs.clone())).collect();
                exact_twin::install(None);
                shots
            };
            // Start off the truth, so that reaching it is the fit's work.
            let mut theta: Vec<[f64; 3]> = theta_of_planets(truth);
            for (i, t) in theta.iter_mut().flatten().enumerate() {
                *t += 0.1 * (i as f64 * 2.4).sin();
            }
            let never = AtomicBool::new(false);
            for _ in 0..4 {
                let planets: Vec<Planet> = theta.iter().map(|t| planet_at(*t)).collect();
                let mut shots = prepare(&planets);
                let mut noise = Noise::new(model, &planets, &shots, None);
                let series: Vec<Series> = (shots.iter().rev())
                    .filter_map(|s| s.path.as_ref())
                    .take(WINDOW)
                    .map(|p| Series::new(p, &planets, &noise))
                    .collect();
                model = estimate(&series, None);
                noise.model = model;
                apply(&mut shots, &noise);
                theta = Fit::new(&shots, world, &never, false, vec![])
                    .refine(
                        &theta,
                        &fit::Budget {
                            evaluations: 200,
                            deadline: None,
                            threads: 1,
                        },
                    )
                    .unwrap()
                    .0;
            }
            theta.iter().map(|t| planet_at(*t)).collect()
        } else {
            truth.clone()
        };
        let mut errors: Vec<f64> = (map.iter().zip(truth))
            .map(|(p, t)| (p.x - t.x).hypot(p.y - t.y))
            .collect();
        errors.sort_by(f64::total_cmp);
        // First tick at which the predicted flight is more than a player radius off.
        let lost = |moved: bool| -> Vec<(usize, usize)> {
            held.iter()
                .enumerate()
                .map(|(i, (obs, flight))| {
                    let p = &obs.points[0];
                    let shift = |v: f32, phase: f64| {
                        let half = f64::from(v.next_up() - v) / 2.0;
                        f64::from(v)
                            + if moved {
                                half * (i as f64 * phase).sin()
                            } else {
                                0.0
                            }
                    };
                    let start = [shift(p.x, 2.4), shift(p.y, 3.7)];
                    let predicted = integrate(&map, start, obs.angle_degrees, obs.velocity, 2000);
                    let ticks = (flight.len() - 1) / n;
                    let lost = (0..=ticks)
                        .find(|s| {
                            predicted.get(s * n).is_none_or(|q| {
                                let f = flight[s * n];
                                (q[0] - f[0]).hypot(q[1] - f[1]) > 4.0
                            })
                        })
                        .unwrap_or(usize::MAX);
                    (ticks, lost)
                })
                .collect()
        };
        for moved in [false, true] {
            if arms[a].1.is_none() && !moved {
                continue;
            }
            let flights = lost(moved);
            let score: Vec<String> = HORIZONS
                .iter()
                .map(|&h| {
                    let long = flights.iter().filter(|(ticks, _)| *ticks >= h);
                    let good = long.clone().filter(|(_, lost)| *lost > h).count();
                    format!("{good}/{}", long.count())
                })
                .collect();
            println!(
                "LATE {} game={} moved={moved} pos_med={:.2e} pos_max={:.2e} scale={:.1e} white={:.1e} secs={:.1} good={}",
                arms[a].0,
                ids[g],
                errors[errors.len() / 2],
                errors[errors.len() - 1],
                model.scale,
                model.white,
                started.elapsed().as_secs_f64(),
                score.join(" ")
            );
        }
    });
}

/// How far the live estimator's own late map is from what its data allow: the production
/// estimator replayed on `PATHS` (default 240) launches, its published map (alone, and with the
/// residual correction it aims with), and that map after 1, 2 and 4 more full-row fits that each
/// re-estimate the noise first. Scored on fans as `diagnose_late_measurement_ceiling`; no arm
/// uses anything the bot lacks.
#[test]
#[ignore]
fn diagnose_late_refit() {
    use super::noise::{ModelError, Noise, Series, WINDOW, apply, estimate};
    use crate::simulation::simulate_corrected_targeting_shot;
    const HORIZONS: [usize; 4] = [100, 200, 400, 800];
    TEST_THREADS.store(1, Ordering::Relaxed);
    let world = WorldParameters::default();
    let n = world.substeps_per_tick;
    let paths = env_list("PATHS", "240")[0];
    work::par_map(
        &env_list("GAMES", "56,62"),
        env_list("WORKERS", "8")[0],
        |&id| {
            let (truth, mut twins) = load_twins(id, paths + 600);
            if twins.len() <= paths {
                println!("SKIP game={id}: only {} usable paths", twins.len());
                return;
            }
            let held: Vec<(ShotObservation, Vec<[f64; 2]>)> = (twins.split_off(paths).into_iter())
                .filter(|t| t.obs.velocity != 3.0)
                .take(40)
                .flat_map(|t| (0..36).map(move |k| (t.obs.clone(), k)))
                .map(|(mut obs, k)| {
                    obs.angle_degrees += 10.0 * f64::from(k);
                    let p = &obs.points[0];
                    let start = [f64::from(p.x), f64::from(p.y)];
                    let flight = integrate(&truth, start, obs.angle_degrees, obs.velocity, 2000);
                    (obs, flight)
                })
                .collect();
            let score = |label: &str,
                         planets: &[Planet],
                         correction: Option<&ResidualCorrection>,
                         model: ModelError,
                         secs: f64| {
                let mut errors: Vec<f64> = truth
                    .iter()
                    .map(|t| {
                        (planets.iter().map(|p| (p.x - t.x).hypot(p.y - t.y)))
                            .fold(f64::INFINITY, f64::min)
                    })
                    .collect();
                errors.sort_by(f64::total_cmp);
                let map = PlanetMap {
                    planets: planets.to_vec(),
                };
                let (mut good, mut long) = ([0; 4], [0; 4]);
                for (obs, flight) in &held {
                    let ticks = (flight.len() - 1) / n;
                    let predicted = simulate_corrected_targeting_shot(
                        &map,
                        correction,
                        obs,
                        world,
                        ticks + 1,
                        &[],
                        0.0,
                    )
                    .unwrap()
                    .points;
                    let lost = (0..=ticks)
                        .find(|s| {
                            predicted.get(*s).is_none_or(|q| {
                                let f = flight[s * n];
                                (f64::from(q.x) - f[0]).hypot(f64::from(q.y) - f[1]) > 4.0
                            })
                        })
                        .unwrap_or(usize::MAX);
                    for (i, h) in HORIZONS.into_iter().enumerate() {
                        if ticks >= h {
                            long[i] += 1;
                            good[i] += usize::from(lost > h);
                        }
                    }
                }
                println!(
                    "REFIT {label} game={id} k={} pos_med={:.2e} pos_max={:.2e} scale={:.1e} white={:.1e} secs={secs:.2} good={}",
                    planets.len(),
                    errors[errors.len() / 2],
                    errors[errors.len() - 1],
                    model.scale,
                    model.white,
                    (good.iter().zip(long))
                        .map(|(g, l)| format!("{g}/{l}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                );
            };
            let mut estimator = Estimator::new(Settings {
                slice_ceiling: None,
                audit_enabled: false,
                threads: 1,
                ..Settings::default()
            });
            let never = AtomicBool::new(false);
            let started = Instant::now();
            for twin in &twins {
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
            }
            let secs = started.elapsed().as_secs_f64();
            let belief = estimator.belief().unwrap().clone();
            score("bot", &belief.map.planets, None, estimator.model, secs);
            score(
                "bot_corrected",
                &belief.map.planets,
                belief.residual_correction.as_ref(),
                estimator.model,
                secs,
            );
            let mut shots: Vec<Shot> = twins.iter().map(|t| exact_shot(t.obs.clone())).collect();
            let mut theta = theta_of_planets(&belief.map.planets);
            let started = Instant::now();
            let mut model = estimator.model;
            for round in 1..=4 {
                let planets: Vec<Planet> = theta.iter().map(|t| planet_at(*t)).collect();
                let mut noise = Noise::new(model, &planets, &shots, None);
                let series: Vec<Series> = (shots.iter().rev())
                    .filter_map(|s| s.path.as_ref())
                    .take(WINDOW)
                    .map(|p| Series::new(p, &planets, &noise))
                    .collect();
                model = estimate(&series, None);
                noise.model = model;
                apply(&mut shots, &noise);
                let budget = fit::Budget {
                    evaluations: 200,
                    deadline: None,
                    threads: 1,
                };
                theta = Fit::new(&shots, world, &never, false, vec![])
                    .refine(&theta, &budget)
                    .unwrap()
                    .0;
                if round != 3 {
                    let planets: Vec<Planet> = theta.iter().map(|t| planet_at(*t)).collect();
                    let secs = started.elapsed().as_secs_f64();
                    score(&format!("refit{round}"), &planets, None, model, secs);
                }
            }
        },
    );
}

/// The production estimator with and without `Settings::refresh_every`, on the launches and fans of
/// `diagnose_late_refit`, scored at `CHECKS` paths with the correction the bot aims with.
/// `ARMS`: refresh periods in paths, or `off`.
#[test]
#[ignore]
fn diagnose_refresh() {
    use super::noise::ModelError;
    use crate::simulation::simulate_corrected_targeting_shot;
    const HORIZONS: [usize; 4] = [100, 200, 400, 800];
    TEST_THREADS.store(1, Ordering::Relaxed);
    let world = WorldParameters::default();
    let n = world.substeps_per_tick;
    let paths = env_list("PATHS", "240")[0];
    let arms = std::env::var("ARMS").unwrap_or_else(|_| "off,16".into());
    let jobs: Vec<(usize, &str)> = env_list("GAMES", "56,62")
        .into_iter()
        .flat_map(|id| arms.split(',').map(move |arm| (id, arm)))
        .collect();
    work::par_map(&jobs, env_list("WORKERS", "8")[0], |&(id, arm)| {
        let (truth, mut twins) = load_twins(id, paths + 600);
        if twins.len() <= paths {
            println!("SKIP game={id}: only {} usable paths", twins.len());
            return;
        }
        let held: Vec<(ShotObservation, Vec<[f64; 2]>)> = (twins.split_off(paths).into_iter())
            .filter(|t| t.obs.velocity != 3.0)
            .take(40)
            .flat_map(|t| (0..36).map(move |k| (t.obs.clone(), k)))
            .map(|(mut obs, k)| {
                obs.angle_degrees += 10.0 * f64::from(k);
                let p = &obs.points[0];
                let start = [f64::from(p.x), f64::from(p.y)];
                let flight = integrate(&truth, start, obs.angle_degrees, obs.velocity, 2000);
                (obs, flight)
            })
            .collect();
        let score = |label: &str,
                     planets: &[Planet],
                     correction: Option<&ResidualCorrection>,
                     model: ModelError,
                     secs: f64| {
            let mut errors: Vec<f64> = truth
                .iter()
                .map(|t| {
                    (planets.iter().map(|p| (p.x - t.x).hypot(p.y - t.y)))
                        .fold(f64::INFINITY, f64::min)
                })
                .collect();
            errors.sort_by(f64::total_cmp);
            let map = PlanetMap {
                planets: planets.to_vec(),
            };
            let (mut good, mut long) = ([0; 4], [0; 4]);
            for (obs, flight) in &held {
                let ticks = (flight.len() - 1) / n;
                let predicted = simulate_corrected_targeting_shot(
                    &map,
                    correction,
                    obs,
                    world,
                    ticks + 1,
                    &[],
                    0.0,
                )
                .unwrap()
                .points;
                let lost = (0..=ticks)
                    .find(|s| {
                        predicted.get(*s).is_none_or(|q| {
                            let f = flight[s * n];
                            (f64::from(q.x) - f[0]).hypot(f64::from(q.y) - f[1]) > 4.0
                        })
                    })
                    .unwrap_or(usize::MAX);
                for (i, h) in HORIZONS.into_iter().enumerate() {
                    if ticks >= h {
                        long[i] += 1;
                        good[i] += usize::from(lost > h);
                    }
                }
            }
            println!(
                "REFIT {label} game={id} k={} pos_med={:.2e} pos_max={:.2e} scale={:.1e} white={:.1e} secs={secs:.2} good={}",
                planets.len(),
                errors[errors.len() / 2],
                errors[errors.len() - 1],
                model.scale,
                model.white,
                (good.iter().zip(long))
                    .map(|(g, l)| format!("{g}/{l}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        };
        let checks = env_list("CHECKS", "64,128,240");
        let mut estimator = Estimator::new(Settings {
            slice_ceiling: None,
            audit_enabled: false,
            threads: 1,
            refresh_every: arm.parse().ok(),
            ..Settings::default()
        });
        let never = AtomicBool::new(false);
        let mut spent = Duration::ZERO;
        for (i, twin) in twins.iter().enumerate() {
            let started = Instant::now();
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
            spent += started.elapsed();
            if checks.contains(&(i + 1)) {
                let belief = estimator.belief().unwrap();
                score(
                    &format!("{arm} n={}", i + 1),
                    &belief.map.planets,
                    belief.residual_correction.as_ref(),
                    estimator.model,
                    spent.as_secs_f64(),
                );
            }
        }
    });
}

/// Cost and use of the residual correction built from new ground only (`residual::NewGround`)
/// against all rows: the true map without `DROP` planets and with the rest `NUDGE` thousandths of a
/// unit off, `PATHS` launches, scored on fans of later launches.
#[test]
#[ignore]
fn diagnose_new_ground() {
    use super::noise::{ModelError, Noise, Series, WINDOW, estimate};
    use crate::simulation::simulate_corrected_targeting_shot;
    TEST_THREADS.store(1, Ordering::Relaxed);
    let world = WorldParameters::default();
    let n = world.substeps_per_tick;
    let drop = env_list("DROP", "2")[0];
    let counts = env_list("PATHS", "64,250,1000");
    let most = *counts.iter().max().unwrap();
    work::par_map(
        &env_list("GAMES", "87,186"),
        env_list("WORKERS", "8")[0],
        |&id| {
            let (truth, mut twins) = load_twins(id, most + 300);
            if twins.len() <= most {
                println!("SKIP game={id}: only {} usable paths", twins.len());
                return;
            }
            let held: Vec<(ShotObservation, Vec<[f64; 2]>)> = (twins.split_off(most).into_iter())
                .filter(|t| t.obs.velocity != 3.0)
                .take(20)
                .flat_map(|t| (0..36).map(move |k| (t.obs.clone(), k)))
                .map(|(mut obs, k)| {
                    obs.angle_degrees += 10.0 * f64::from(k);
                    let p = &obs.points[0];
                    let start = [f64::from(p.x), f64::from(p.y)];
                    let flight = integrate(&truth, start, obs.angle_degrees, obs.velocity, 100);
                    (obs, flight)
                })
                .collect();
            let shots: Vec<Shot> = twins.iter().map(|t| exact_shot(t.obs.clone())).collect();
            let map = PlanetMap {
                planets: (truth[drop..].iter().enumerate())
                    .map(|(k, p)| {
                        // Misplaced by `NUDGE` thousandths of a unit, in a direction per planet.
                        let nudge = env_list("NUDGE", "0")[0] as f64 / 1e3;
                        let (dy, dx) = (2.4 * k as f64).sin_cos();
                        Planet {
                            x: p.x + nudge * dx,
                            y: p.y + nudge * dy,
                            ..p.clone()
                        }
                    })
                    .collect(),
            };
            for &paths in &counts {
                let shots = &shots[..paths];
                let mut noise = Noise::new(ModelError::PRIOR, &map.planets, shots, None);
                let series: Vec<Series> = (shots.iter().rev())
                    .filter_map(|s| s.path.as_ref())
                    .take(WINDOW)
                    .map(|p| Series::new(p, &map.planets, &noise))
                    .collect();
                noise.model = estimate(&series, None);
                for all in [true, false] {
                    let sections = if all {
                        (shots.iter().enumerate())
                            .filter_map(|(k, s)| Some((k, 0..s.path.as_ref()?.row_count())))
                            .collect()
                    } else {
                        residual::NewGround::of(shots).sections
                    };
                    let started = Instant::now();
                    let correction = residual::build(&map.planets, shots, &sections, &noise, 1);
                    let ms = started.elapsed().as_secs_f64() * 1e3;
                    let score = |correction: Option<&ResidualCorrection>| {
                        let mut good = [0; 2];
                        for (obs, flight) in &held {
                            let ticks = (flight.len() - 1) / n;
                            let predicted = simulate_corrected_targeting_shot(
                                &map,
                                correction,
                                obs,
                                world,
                                ticks + 1,
                                &[],
                                0.0,
                            )
                            .unwrap()
                            .points;
                            for (good, h) in good.iter_mut().zip([40, 100]) {
                                *good += usize::from((0..=ticks.min(h)).all(|s| {
                                    predicted.get(s).is_some_and(|q| {
                                        let f = flight[s * n];
                                        (f64::from(q.x) - f[0]).hypot(f64::from(q.y) - f[1]) <= 4.0
                                    })
                                }));
                            }
                        }
                        good
                    };
                    println!(
                        "COVER game={id} paths={paths} cells={} used={} ms={ms:.2} good={:?} uncorrected={:?} of={}",
                        usize::from(!all),
                        sections.iter().map(|(_, rows)| rows.len()).sum::<usize>(),
                        score(correction.as_ref().ok()),
                        score(None),
                        held.len()
                    );
                }
            }
        },
    );
}
