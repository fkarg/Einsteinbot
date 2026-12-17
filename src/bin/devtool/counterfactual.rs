//! Re-aim on the belief available at the recorded dispatch clock, after
//! timing the estimator. Hold the roster, energy and targeting settings
//! fixed. No preparation, waiting, later respawns or simulated feedback.
use crate::{
    targeting,
    world::{self, World},
};
use einsteinbot::event_store::read_target_decision;
use einsteinbot::map::{PlanetMap, Vec2};
use einsteinbot::protocol::Point;
use einsteinbot::simulation::{
    PredictedTrajectory, ShotObservation, Termination, WorldParameters,
    simulate_corrected_targeting_shot,
};
use einsteinbot::strategy::{BotState, MapBelief, TargetingPolicy, TargetingSettings};
use serde_json::{Value, json};

type Publication = (f64, MapBelief);

// Keep the launch fixed. Swap only collision disks or only gravity, including
// the estimate's residual correction. Either, both or neither can reveal a block.
fn planet_blocks(
    b: &MapBelief,
    truth: &PlanetMap,
    shot: &ShotObservation,
    players: &[(u32, Vec2)],
) -> Value {
    let blocked = |field: &PlanetMap, disks: &PlanetMap, correction| {
        let mut map = field.clone();
        for p in &mut map.planets {
            p.radius = 0.;
        }
        map.planets
            .extend(disks.planets.iter().cloned().map(|mut p| {
                p.mass = 0.;
                p
            }));
        simulate_corrected_targeting_shot(
            &map,
            correction,
            shot,
            WorldParameters::default(),
            targeting::REPLAY_SAMPLES,
            players,
            targeting::PLAYER_RADIUS,
        )
        .ok()
        .map(|p| matches!(p.termination, Termination::PlanetCollision(_)))
    };
    json!({
        "true_field": blocked(truth, &b.map, None),
        "true_disks": blocked(&b.map, truth, b.residual_correction.as_ref()),
    })
}

// Lag is additional to the estimator's actual backlog. When publications
// skip path counts, choose the newest map at least this many paths older.
fn snapshot(pubs: &[Publication], deadline: f64, lag: usize) -> Option<&Publication> {
    let available = &pubs[..pubs.partition_point(|(t, _)| *t <= deadline)];
    let cap = available.last()?.1.paths_fitted?.checked_sub(lag)?;
    available
        .iter()
        .rev()
        .find(|(_, b)| b.paths_fitted.is_some_and(|n| n <= cap))
}

fn route_fog(b: &MapBelief, points: &[Point]) -> Value {
    let Some(fog) = &b.fog else {
        return Value::Null;
    };
    let (mut risk, mut pull) = (0., 0.);
    for (i, p) in points.iter().enumerate() {
        let x = Vec2::new(p.x.into(), p.y.into());
        risk += fog.risk_at(x);
        pull += fog.pull_at(x) * (points.len() - i) as f64;
    }
    json!({"risk_sum":risk, "weighted_pull":pull})
}

fn forecast(
    b: &MapBelief,
    shot: &ShotObservation,
    players: &[(u32, Vec2)],
) -> Option<PredictedTrajectory> {
    simulate_corrected_targeting_shot(
        &b.map,
        b.residual_correction.as_ref(),
        shot,
        WorldParameters::default(),
        TargetingSettings::default().max_simulation_ticks,
        players,
        targeting::PLAYER_RADIUS,
    )
    .ok()
}

// Keep the roster and control fixed. A publication gap can make multiple
// lags select the same map, so report the actual path count with each hit.
fn previous_hits(
    pubs: &[Publication],
    deadline: f64,
    shot: &ShotObservation,
    players: &[(u32, Vec2)],
) -> Value {
    json!([1, 4, 12].map(|lag| {
        let (_, b) = snapshot(pubs, deadline, lag)?;
        let path = forecast(b, shot, players)?;
        let hit =
            matches!(path.termination, Termination::PlayerCollision(id) if id != shot.player_id);
        Some(json!({"paths_fitted":b.paths_fitted, "hit":hit}))
    }))
}

pub fn report(
    world: &World,
    publications: &[Publication],
    lags: &[usize],
    threads: usize,
    db: &str,
    total: usize,
    oracle: bool,
) -> Result<Value, String> {
    let capture = world
        .id
        .split(':')
        .nth(1)
        .and_then(|id| id.parse().ok())
        .ok_or("target replay requires a capture")?;
    let db = world::open(db)?;
    let arrivals: Vec<_> = world
        .paths()
        .iter()
        .take(total)
        .map(|(i, _)| world.events[*i].ts)
        .collect();
    let start = *arrivals.first().ok_or("target replay needs paths")?;
    let mut cases = Vec::new();
    let mut skipped = 0;
    for d in &world.decisions {
        let Some(clock) = d.data["bot_state"]["clock_ms"].as_i64() else {
            skipped += 1;
            continue;
        };
        if clock < start || clock >= arrivals[total - 1] {
            continue;
        }
        let data = read_target_decision(&db, capture, d.seq).map_err(|e| e.to_string())?;
        let (Ok(state), Some(energy)) = (
            BotState::from_diagnostic_snapshot(&data["bot_state"]),
            data["energy"].as_f64(),
        ) else {
            skipped += 1;
            continue;
        };
        let Some(own) = state
            .own_id()
            .filter(|id| state.player_positions().contains_key(id))
        else {
            skipped += 1;
            continue;
        };
        cases.push((d.seq, clock, state, energy, own));
    }
    let truth = PlanetMap {
        planets: world.truth.clone(),
    };
    let exact = oracle.then(|| MapBelief::new(truth.clone(), None));
    let policy = TargetingPolicy::new(TargetingSettings::default());
    let rows = targeting::par_map(cases.len(), threads, |i| {
        let (seq, clock, state, energy, own) = &cases[i];
        let mut current = state.clone();
        let elapsed = (clock - start) as f64;
        let mut aim = |belief: Option<&MapBelief>, latest: bool| {
            current.set_map_belief(belief.cloned());
            let Some(c) = policy.choose(&current, *energy) else {
                return Value::Null;
            };
            let Some((path, players)) = targeting::fly(
                &truth,
                &current,
                *own,
                c.velocity,
                c.angle_degrees,
                targeting::REPLAY_SAMPLES,
            ) else {
                return json!({"invalid":true});
            };
            let hit = matches!(path.termination, Termination::PlayerCollision(id) if id != *own);
            let miss =
                targeting::miss_distance(&path.points, &players, *own, c.predicted_victim, hit);
            let mut choice = json!({
                "velocity": c.velocity, "angle": c.angle_degrees,
                "hit": hit, "ticks": path.points.len().saturating_sub(1),
                "predicted": c.predicted_hit, "miss": miss,
                "termination": format!("{:?}", path.termination)
            });
            if oracle
                && c.predicted_hit
                && let Some(b) = belief
            {
                let shot = ShotObservation {
                    player_id: *own,
                    angle_degrees: c.angle_degrees,
                    velocity: c.velocity.into(),
                    points: vec![current.player_positions()[own].clone()],
                };
                if latest {
                    choice["previous_hits"] = previous_hits(publications, elapsed, &shot, &players);
                    if let Some(prediction) = forecast(b, &shot, &players) {
                        choice["route_fog"] = route_fog(b, &prediction.points);
                        choice["predicted_ticks"] = json!(prediction.points.len() - 1);
                    }
                }
                if matches!(path.termination, Termination::PlanetCollision(_)) {
                    choice["planet_blocks"] = planet_blocks(b, &truth, &shot, &players);
                }
            }
            choice
        };
        let mut shots = json!({});
        for &lag in lags {
            let at = snapshot(publications, elapsed, lag);
            if lag > 0 && at.is_none() {
                continue;
            }
            shots[lag.to_string()] = json!({
                "paths_fitted": at.and_then(|(_, b)| b.paths_fitted).unwrap_or(0),
                "published_ms": at.map(|p| p.0),
                "choice": aim(at.map(|p| &p.1), lag == 0)
            });
        }
        if let Some(b) = &exact {
            shots["oracle"] = json!({"choice":aim(Some(b), false)});
        }
        json!({
            "seq": seq, "ms": elapsed, "paths": arrivals.partition_point(|t| t <= clock),
            "energy": energy, "shots": shots
        })
    });
    Ok(json!({"skipped":skipped,"decisions":rows}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_fog_weights_early_pull_and_preserves_missing_data() {
        use einsteinbot::estimator::{FogModel, unseen_fog};
        use einsteinbot::protocol::Point;
        let mut b = MapBelief::new(PlanetMap { planets: vec![] }, None);
        let points = [Point { x: 200., y: 200. }, Point { x: 210., y: 200. }];
        assert_eq!(route_fog(&b, &points), Value::Null);
        let fog = unseen_fog(&[], &[], FogModel::DEFAULT);
        let first = Vec2::new(200., 200.);
        let last = Vec2::new(210., 200.);
        let risk = fog.risk_at(first) + fog.risk_at(last);
        let pull = 2. * fog.pull_at(first) + fog.pull_at(last);
        assert!(pull > 0. && risk > 0.);
        b.set_fog(fog, 0);
        assert_eq!(
            route_fog(&b, &points),
            json!({"risk_sum":risk,"weighted_pull":pull})
        );
    }

    #[test]
    fn stability_keeps_the_launch_fixed_and_excludes_future_maps() {
        use einsteinbot::protocol::{Planet, Point};
        let shot = ShotObservation {
            player_id: 1,
            angle_degrees: 0.,
            velocity: 10.,
            points: vec![Point { x: 100., y: 100. }],
        };
        let belief = |n, blocked| {
            let mut b = MapBelief::new(
                PlanetMap {
                    planets: if blocked {
                        vec![Planet {
                            x: 150.,
                            y: 100.,
                            radius: 8.,
                            mass: 0.,
                        }]
                    } else {
                        vec![]
                    },
                },
                None,
            );
            b.paths_fitted = Some(n);
            b
        };
        let pubs = [
            (1., belief(3, true)),
            (2., belief(6, false)),
            (3., belief(7, false)),
            (4., belief(12, true)),
        ];
        let players = [(1, Vec2::new(100., 100.)), (2, Vec2::new(200., 100.))];
        assert_eq!(
            previous_hits(&pubs, 3., &shot, &players),
            json!([{"paths_fitted":6,"hit":true},{"paths_fitted":3,"hit":false},null])
        );
    }

    #[test]
    fn oracle_separates_missing_gravity_from_a_missing_disk() {
        use einsteinbot::protocol::{Planet, Point};
        let shot = ShotObservation {
            player_id: 1,
            angle_degrees: 0.,
            velocity: 10.,
            points: vec![Point { x: 100., y: 100. }],
        };
        let map = |y, mass| PlanetMap {
            planets: vec![Planet {
                x: 200.,
                y,
                radius: 8.,
                mass,
            }],
        };
        // The straight path clears the disk, but gravity bends it into the disk.
        let weak = MapBelief::new(map(110., 0.), None);
        assert_eq!(
            planet_blocks(&weak, &map(110., 500.), &shot, &[]),
            json!({"true_field": true, "true_disks": false})
        );
        let empty = MapBelief::new(PlanetMap { planets: vec![] }, None);
        assert_eq!(
            planet_blocks(&empty, &map(101., 0.), &shot, &[]),
            json!({"true_field": false, "true_disks": true})
        );
    }

    #[test]
    fn staleness_counts_paths_from_the_last_available_publication() {
        let map = |n| {
            let mut b = MapBelief::new(PlanetMap { planets: vec![] }, None);
            b.paths_fitted = Some(n);
            b
        };
        let pubs = [
            (1., map(1)),
            (2., map(2)),
            (3., map(2)),
            (4., map(4)),
            (5., map(5)),
        ];
        assert_eq!(snapshot(&pubs, 4., 0).unwrap().0, 4.);
        assert_eq!(snapshot(&pubs, 4., 1).unwrap().0, 3.);
        assert_eq!(snapshot(&pubs, 4., 3).unwrap().0, 1.);
        assert!(snapshot(&pubs, 4., 4).is_none());
        assert!(snapshot(&pubs, 0., 0).is_none());
    }
}
