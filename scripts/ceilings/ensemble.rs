//! Offline conditional planet completion experiment. See docs/evidence-ensemble.md.
//! Build as src/bin/ensemble.rs in an isolated source tree.
use einsteinbot::{
    map::{PlanetMap, Vec2},
    protocol::{Planet, Point, ServerEvent},
    simulation::{
        ShotObservation, Termination, WorldParameters, simulate_corrected_targeting_shot,
    },
};
use rand::{RngExt, SeedableRng, rngs::StdRng};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
const MEMBERS: usize = 24;

fn clear(c: &Planet, excluded: &[(f64, f64, f64)]) -> bool {
    excluded
        .iter()
        .all(|&(x, y, r)| (c.x - x).powi(2) + (c.y - y).powi(2) > (c.radius + r).powi(2))
}

fn separate(a: &Planet, b: &Planet) -> bool {
    (a.x - b.x).powi(2) + (a.y - b.y).powi(2) > (a.radius + b.radius).powi(2)
}

struct Sensor {
    x: f64,
    y: f64,
    gx: f64,
    gy: f64,
}

fn sensors(paths: &[ShotObservation], map: &PlanetMap) -> Vec<Sensor> {
    let mut out: Vec<Sensor> = vec![];
    for path in paths {
        // A terminal partial tick is not a measurement of acceleration.
        for points in path.points.windows(4) {
            let [a, b, c, _] = points else { unreachable!() };
            let (x, y) = (b.x as f64, b.y as f64);
            if out
                .iter()
                .any(|q| (q.x - x).powi(2) + (q.y - y).powi(2) < 100. * 100.)
            {
                continue;
            }
            if map
                .planets
                .iter()
                .any(|p| (p.x - x).powi(2) + (p.y - y).powi(2) < (p.radius + 35.).powi(2))
            {
                continue;
            }
            let g = map.acceleration(Vec2::new(x, y)).unwrap();
            let gx = a.x as f64 + c.x as f64 - 2. * x - g.x;
            let gy = a.y as f64 + c.y as f64 - 2. * y - g.y;
            out.push(Sensor { x, y, gx, gy });
            if out.len() == 96 {
                return out;
            }
        }
    }
    out
}

// Stochastic exchange descent. The fitted planets stay fixed. Only unseen
// sources compete to explain residual acceleration along observed paths.
fn refine(pool: &[Planet], sensors: &[Sensor], active: &mut [usize], rng: &mut StdRng) {
    let weights: Vec<_> = sensors
        .iter()
        .map(|q| 1. / (0.01 + 0.15 * q.gx.hypot(q.gy)))
        .collect();
    let mut residual: Vec<_> = sensors
        .iter()
        .zip(&weights)
        .flat_map(|(q, w)| [q.gx * w, q.gy * w])
        .collect();
    let effects: Vec<Vec<_>> = pool
        .iter()
        .map(|p| {
            sensors
                .iter()
                .zip(&weights)
                .flat_map(|(q, w)| {
                    let (x, y) = (p.x - q.x, p.y - q.y);
                    let r2 = x * x + y * y;
                    let g = w * p.mass / (r2 * r2.sqrt());
                    [g * x, g * y]
                })
                .collect()
        })
        .collect();
    for &j in active.iter() {
        for (r, g) in residual.iter_mut().zip(&effects[j]) {
            *r -= g;
        }
    }
    for _ in 0..6 {
        for k in 0..active.len() {
            let prev = active[k];
            for (r, g) in residual.iter_mut().zip(&effects[prev]) {
                *r += g;
            }
            let score = |j: usize| {
                residual
                    .iter()
                    .zip(&effects[j])
                    .map(|(r, g)| (r - g).powi(2))
                    .sum::<f64>()
            };
            let mut best = score(prev);
            for _ in 0..24 {
                let j = rng.random_range(0..pool.len());
                if active
                    .iter()
                    .enumerate()
                    .any(|(i, &a)| i != k && !separate(&pool[a], &pool[j]))
                {
                    continue;
                }
                let s = score(j);
                if s < best {
                    active[k] = j;
                    best = s;
                }
            }
            for (r, g) in residual.iter_mut().zip(&effects[active[k]]) {
                *r -= g;
            }
        }
    }
}

fn candidates(excluded: &[(f64, f64, f64)], rng: &mut StdRng) -> Vec<Planet> {
    let world = WorldParameters::default();
    let mut pool = vec![];
    for _ in 0..6000 {
        let r: f64 = rng.random_range(20.0..40.0);
        let x = rng.random_range(r..world.battlefield_width - r);
        let y = rng.random_range(r..world.battlefield_height - r);
        let p = Planet {
            x,
            y,
            radius: r,
            mass: r.powi(3) / 10.,
        };
        if clear(&p, excluded) {
            pool.push(p);
        }
        if pool.len() >= 256 {
            break;
        }
    }
    pool
}

fn evaluate(
    map: &PlanetMap,
    correction: Option<&einsteinbot::estimator::ResidualCorrection>,
    shots: &[ShotObservation],
    players: &[(u32, Vec2)],
) -> Vec<bool> {
    shots
        .iter()
        .map(|s| {
            let p = simulate_corrected_targeting_shot(
                map,
                correction,
                s,
                WorldParameters::default(),
                2000,
                players,
                4.,
            )
            .unwrap();
            matches!(p.termination, Termination::PlayerCollision(i) if i != s.player_id)
        })
        .collect()
}

fn main() {
    let db = Connection::open_with_flags(
        std::env::args().nth(1).unwrap(),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let mut truth = PlanetMap { planets: vec![] };
    let mut paths = Vec::new();
    let mut arrival = Vec::new();
    let mut spawns = Vec::new();
    let mut stmt = db
        .prepare(
            "select timestamp_unix_ms,event_json from events
         where capture_id=2 and event_type in ('shot_fin','player_position','planets')
         order by sequence",
        )
        .unwrap();
    for row in stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .unwrap()
    {
        let (ts, j) = row.unwrap();
        let data: Value = serde_json::from_str(&j).unwrap();
        let e: ServerEvent = serde_json::from_value(data["event"].clone()).unwrap();
        match e {
            ServerEvent::Planets { planets } => truth.planets = planets,
            ServerEvent::PlayerPosition { x, y, .. } => spawns.push((ts, x as f64, y as f64)),
            ServerEvent::ShotFin { .. } => {
                let obs = ShotObservation::try_from(&e).unwrap();
                if !paths.contains(&obs) {
                    paths.push(obs);
                    arrival.push(ts);
                }
            }
            _ => unreachable!(),
        }
    }
    assert!(
        !truth.planets.is_empty(),
        "capture 2 needs geometry for evaluation"
    );
    let mut stmt = db
        .prepare(
            "select sequence,data_json from diagnostics
         where capture_id=2 and kind='target_decision' order by sequence",
        )
        .unwrap();
    for row in stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .unwrap()
    {
        let (seq, j) = row.unwrap();
        let data: Value = serde_json::from_str(&j).unwrap();
        let choice = &data["choice"];
        if choice["predicted_hit"] != true {
            continue;
        }
        let m = &data["map_belief"];
        let Some(n) = m["paths_fitted"].as_u64().map(|n| n as usize) else {
            continue;
        };
        let Some(unseen) = m["fog"]["expected_unseen"].as_f64() else {
            continue;
        };
        let state = &data["bot_state"];
        let clock = state["clock_ms"].as_i64().unwrap();
        if n == 0 || n > arrival.len() || arrival[n - 1] > clock || n > 160 {
            continue;
        }
        let known = PlanetMap {
            planets: serde_json::from_value(m["planets"].clone()).unwrap(),
        };
        let own = state["own_id"].as_u64().unwrap() as u32;
        let positions = state["player_positions"].as_object().unwrap();
        let origin: Point = serde_json::from_value(positions[&own.to_string()].clone()).unwrap();
        let players: Vec<_> = positions
            .iter()
            .map(|(id, p)| {
                (
                    id.parse::<u32>().unwrap(),
                    Vec2::new(p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap()),
                )
            })
            .collect();
        let mut shots = vec![];
        let mut times = vec![];
        for h in std::iter::once(choice).chain(data["decision"]["top_hits"].as_array().unwrap()) {
            let v = h["velocity"].as_f64().unwrap();
            let a = h["angle_degrees"].as_f64().unwrap();
            if !shots.is_empty()
                && (v > choice["velocity"].as_f64().unwrap()
                    || h["victim_doom"].as_f64().unwrap_or(0.) >= 0.04
                    || h["flight_ticks"].as_i64().unwrap()
                        > choice["flight_ticks"].as_i64().unwrap() + 20)
            {
                continue;
            }
            let command = ShotObservation {
                player_id: own,
                angle_degrees: a,
                velocity: v,
                points: vec![origin.clone()],
            };
            if !shots.contains(&command) {
                times.push(h["flight_ticks"].as_u64().unwrap());
                shots.push(command);
            }
        }
        let logged = shots.len();
        for da in [-0.1, 0.1, -0.3, 0.3, -1., 1., -3., 3.] {
            let mut s = shots[0].clone();
            s.angle_degrees += da;
            shots.push(s);
        }
        let history = &paths[..n];
        let model = serde_json::from_value(m["residual_model"].clone()).ok();
        let correct = |map: &PlanetMap| {
            let (_, c) = einsteinbot::estimator::residual_correction(map, history, model);
            evaluate(map, c.ok().as_ref(), &shots, &players)
        };
        let current = correct(&known);
        let mut refined = Vec::new();
        let sensors = sensors(history, &known);
        let mut excluded: Vec<_> = known.planets.iter().map(|p| (p.x, p.y, p.radius)).collect();
        excluded.extend(
            spawns
                .iter()
                .filter(|(ts, _, _)| *ts < clock)
                .map(|&(_, x, y)| (x, y, 4.)),
        );
        for p in history {
            excluded.extend(
                p.points
                    .iter()
                    .take(p.points.len().saturating_sub(1))
                    .map(|q| (q.x as f64, q.y as f64, 0.)),
            );
        }
        let mut rng = StdRng::seed_from_u64(seq as u64);
        let mut prior = vec![];
        let mut fitted = vec![];
        let mut counts = vec![];
        let raw = evaluate(&known, None, &shots, &players);
        let start = std::time::Instant::now();
        let pool = candidates(&excluded, &mut rng);
        // Charge the sampler, coordinate exchanges, residual rebuild and
        // simulations. Exclude prior and uncorrected ablations and labels.
        let mut elapsed = Vec::new();
        let mut spent = start.elapsed().as_secs_f64() * 1000.;
        for _ in 0..MEMBERS {
            let start = std::time::Instant::now();
            let k = (unseen + rng.random::<f64>()) as usize;
            let mut active: Vec<usize> = vec![];
            for _ in 0..1000 {
                if active.len() >= k || pool.is_empty() {
                    break;
                }
                let j = rng.random_range(0..pool.len());
                if active.iter().all(|&i| separate(&pool[i], &pool[j])) {
                    active.push(j);
                }
            }
            counts.push(active.len());
            let complete = |a: &[usize]| {
                let mut model = known.clone();
                model.planets.extend(a.iter().map(|&j| pool[j].clone()));
                model
            };
            spent += start.elapsed().as_secs_f64() * 1000.;
            prior.push(evaluate(&complete(&active), None, &shots, &players));
            let start = std::time::Instant::now();
            refine(&pool, &sensors, &mut active, &mut rng);
            let completed = complete(&active);
            refined.push(correct(&completed));
            spent += start.elapsed().as_secs_f64() * 1000.;
            elapsed.push(spent);
            fitted.push(evaluate(&completed, None, &shots, &players));
        }
        let us = start.elapsed().as_micros();
        let arrivals: Vec<_> = shots
            .iter()
            .map(|shot| {
                let p = simulate_corrected_targeting_shot(
                    &truth,
                    None,
                    shot,
                    WorldParameters::default(),
                    2000,
                    &players,
                    4.,
                )
                .unwrap();
                let victim = match p.termination {
                    Termination::PlayerCollision(i) if i != own => Some(i),
                    _ => None,
                };
                (victim, p.points.len() - 1)
            })
            .collect();
        let outcome: Vec<_> = arrivals.iter().map(|x| x.0.is_some()).collect();
        println!(
            "{}",
            json!({
                "seq":seq, "n":n, "unseen":unseen, "k":counts, "ms":us as f64/1000.,
                "times":times, "v":shots.iter().map(|s|s.velocity).collect::<Vec<_>>(),
                "sensors":sensors.len(), "raw":raw, "prior":prior, "fit":fitted,
                "logged":logged, "current":current, "corrected":refined, "hit":outcome,
                "clock":clock, "own":own, "wait":choice["wait_ticks"],
                "search":data["search_duration_ms"], "elapsed":elapsed,
                "arrivals":arrivals, "angles":shots.iter().map(|s|s.angle_degrees).collect::<Vec<_>>()
            })
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source(x: f64) -> Planet {
        Planet {
            x,
            y: 120.,
            mass: 800.,
            radius: 20.,
        }
    }

    #[test]
    fn disallows_candidate_disks_covering_any_observed_trajectory_or_spawn() {
        let c = source(100.);
        assert!(!clear(&c, &[(120., 120., 0.)]));
        assert!(clear(&c, &[(121., 120., 0.)]));
        assert!(!clear(&c, &[(124., 120., 4.)]));
        assert!(clear(&c, &[(125., 120., 4.)]));
    }

    #[test]
    fn opposite_bends_change_the_selected_source() {
        let candidates = [source(100.), source(300.)];
        for (residual, expected) in [(-0.08, 0), (0.08, 1)] {
            let sensors = [Sensor {
                x: 200.,
                y: 120.,
                gx: residual,
                gy: 0.,
            }];
            let mut rng = StdRng::seed_from_u64(1);
            let mut active = vec![1 - expected];
            refine(&candidates, &sensors, &mut active, &mut rng);
            assert_eq!(active, [expected]);
        }
    }
}
