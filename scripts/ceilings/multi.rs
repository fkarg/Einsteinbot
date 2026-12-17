//! Replay sparse map commands. Copy into src/bin/multi.rs in an isolated study build.
use einsteinbot::{
    event_store::read_target_decision,
    map::{PlanetMap, Vec2},
    simulation::{ShotObservation, Termination, WorldParameters, simulate_targeting_shot},
    strategy::{BotState, MapBelief, TargetingPolicy, TargetingSettings},
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let db = Connection::open_with_flags(args.next().unwrap(), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    let fits: Value =
        serde_json::from_slice(&std::fs::read(args.next().unwrap()).unwrap()).unwrap();
    let disclosure: String = db
        .query_row(
            "SELECT event_json FROM events
         WHERE capture_id=2 AND sequence=-1 AND event_type='planets'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let truth = PlanetMap {
        planets: serde_json::from_value(
            serde_json::from_str::<Value>(&disclosure).unwrap()["event"]["planets"].clone(),
        )
        .unwrap(),
    };
    let mut paths = Vec::new();
    let mut times = Vec::new();
    let mut events = db
        .prepare(
            "SELECT sequence,timestamp_unix_ms,event_json FROM events
         WHERE capture_id=2 AND event_type='shot_fin' ORDER BY sequence",
        )
        .unwrap();
    let mut records = events.query([]).unwrap();
    while times.len() < 96 {
        let r = records.next().unwrap().unwrap();
        let event =
            serde_json::from_str::<Value>(&r.get::<_, String>(2).unwrap()).unwrap()["event"]
                .clone();
        if !paths.contains(&event) {
            paths.push(event);
            times.push((r.get::<_, i64>(0).unwrap(), r.get::<_, i64>(1).unwrap()));
        }
    }
    let policy = TargetingPolicy::new(TargetingSettings {
        angle_step_degrees: 8,
        ..Default::default()
    })
    .with_recorded_hits(32);
    let mut decisions = db
        .prepare(
            "SELECT sequence FROM diagnostics
         WHERE capture_id=2 AND kind='target_decision' ORDER BY sequence",
        )
        .unwrap();
    for seq in decisions.query_map([], |r| r.get::<_, i64>(0)).unwrap() {
        let seq = seq.unwrap();
        let d = read_target_decision(&db, 2, seq).unwrap();
        let clock = d["bot_state"]["clock_ms"].as_i64().unwrap();
        let Some(n) = [8, 15, 30, 60, 96]
            .into_iter()
            .rev()
            .find(|&n| times[n - 1].1 <= clock)
        else {
            continue;
        };
        if n == 96 {
            continue;
        }
        assert!(times[n - 1].0 < seq);
        let maps = ["fresh", "prior", "extend", "thin"].map(|k| PlanetMap {
            planets: serde_json::from_value(fits[n.to_string()][k].clone()).unwrap(),
        });
        let mut b = MapBelief::new(maps[0].clone(), None);
        b.paths_fitted = Some(n);
        let mut state = BotState::from_diagnostic_snapshot(&d["bot_state"]).unwrap();
        state.set_map_belief(Some(b));
        let start = Instant::now();
        let decision = policy.decide(&state, d["energy"].as_f64().unwrap());
        let search_us = start.elapsed().as_micros();
        let mut row = json!({"n":n,"seq":seq,"search_us":search_us});
        if let Some(c) = decision.choice {
            let own = state.own_id().unwrap();
            let players: Vec<_> = state
                .player_positions()
                .iter()
                .map(|(&id, p)| (id, Vec2::new(p.x as f64, p.y as f64)))
                .collect();
            let mut candidates = vec![(c.velocity, c.angle_degrees)];
            if c.predicted_hit {
                for h in &decision.top_hits {
                    let shot = (h.velocity, h.angle_degrees);
                    if h.velocity <= c.velocity
                        && Some(h.victim) == c.predicted_victim
                        && h.flight_ticks <= c.flight_ticks
                        && !candidates.contains(&shot)
                    {
                        candidates.push(shot);
                    }
                }
            }
            row["menu"] = json!(candidates.len());
            if c.predicted_hit {
                for delta in [0.1, 0.3, 0.6, 1.2] {
                    for sign in [-1., 1.] {
                        let shot = (
                            c.velocity,
                            (c.angle_degrees + sign * delta).rem_euclid(360.),
                        );
                        if !candidates.contains(&shot) {
                            candidates.push(shot);
                        }
                    }
                }
            }
            let mut choices = vec![];
            let mut actual = vec![];
            let mut cost = vec![];
            for (v, a) in candidates {
                let shot = ShotObservation {
                    player_id: own,
                    velocity: v as f64,
                    angle_degrees: a,
                    points: vec![state.player_positions()[&own].clone()],
                };
                let fly = |map: &PlanetMap| {
                    let p = simulate_targeting_shot(
                        map,
                        &shot,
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
                };
                let estimates = maps.each_ref().map(|m| {
                    let t = Instant::now();
                    let y = fly(m);
                    cost.push(t.elapsed().as_micros());
                    y
                });
                choices.push(json!([v, estimates[0].1, estimates.map(|x| x.0)]));
                actual.push(fly(&truth));
            }
            row["predicted"] = json!(c.predicted_victim);
            row["choices"] = json!(choices);
            row["actual"] = json!(actual);
            row["cost_us"] = json!(cost);
        }
        println!("{row}");
    }
}
