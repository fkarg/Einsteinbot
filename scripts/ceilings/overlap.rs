//! Fly proposed commands on archived referee geometry, after proposal selection.
use einsteinbot::{
    event_store::read_target_decision,
    map::{PlanetMap, Vec2},
    simulation::{ShotObservation, Termination, WorldParameters, simulate_targeting_shot},
    strategy::BotState,
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use std::io;

fn main() {
    let db = Connection::open_with_flags(
        std::env::args().nth(1).unwrap(),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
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
    for line in io::stdin().lines() {
        let (seq, cmds): (i64, Vec<(i32, f64)>) = serde_json::from_str(&line.unwrap()).unwrap();
        let data = read_target_decision(&db, 2, seq).unwrap();
        let state = BotState::from_diagnostic_snapshot(&data["bot_state"]).unwrap();
        let own = state.own_id().unwrap();
        let players: Vec<_> = state
            .player_positions()
            .iter()
            .map(|(&id, p)| (id, Vec2::new(p.x as f64, p.y as f64)))
            .collect();
        let hits: Vec<_> = cmds
            .into_iter()
            .map(|(speed, angle)| {
                let shot = ShotObservation {
                    player_id: own,
                    velocity: speed as f64,
                    angle_degrees: angle,
                    points: vec![state.player_positions()[&own].clone()],
                };
                let path = simulate_targeting_shot(
                    &truth,
                    &shot,
                    WorldParameters::default(),
                    2000,
                    &players,
                    4.,
                )
                .unwrap();
                matches!(path.termination, Termination::PlayerCollision(i) if i!=own)
            })
            .collect();
        println!("{}", json!([seq, hits]));
    }
}
