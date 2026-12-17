//! Count geometric hits using the actual launch events from whole_launch.py.
use einsteinbot::{
    map::{PlanetMap, Vec2},
    protocol::Point,
    simulation::{ShotObservation, Termination, WorldParameters, simulate_targeting_shot},
};
use serde_json::Value;
use std::{collections::BTreeMap, io};

fn main() {
    println!("panel,seed,arm,shots,hits");
    for line in io::stdin().lines() {
        let g: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let map = PlanetMap {
            planets: serde_json::from_value(g["planets"].clone()).unwrap(),
        };
        let shots = g["shots"].as_array().unwrap();
        let mut hits = 0;
        for s in shots {
            let own = s["player_id"].as_u64().unwrap() as u32;
            let positions: BTreeMap<u32, [f32; 2]> =
                serde_json::from_value(s["players"].clone()).unwrap();
            let players: Vec<_> = positions
                .iter()
                .map(|(&i, &[x, y])| (i, Vec2::new(x.into(), y.into())))
                .collect();
            let [x, y] = positions[&own];
            let shot = ShotObservation {
                player_id: own,
                velocity: s["velocity"].as_f64().unwrap(),
                angle_degrees: s["angle"].as_f64().unwrap(),
                points: vec![Point { x, y }],
            };
            let path = simulate_targeting_shot(
                &map,
                &shot,
                WorldParameters::default(),
                2000,
                &players,
                4.,
            )
            .unwrap();
            if matches!(path.termination,Termination::PlayerCollision(i) if i!=own) {
                hits += 1;
            }
        }
        println!(
            "{},{},{},{},{}",
            g["panel"].as_str().unwrap(),
            g["seed"],
            g["arm"].as_str().unwrap(),
            shots.len(),
            hits
        );
    }
}
