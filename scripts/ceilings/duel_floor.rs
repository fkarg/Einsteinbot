//! Evaluate alternative duel openers on the original positions and referee geometry.
use einsteinbot::{
    map::{PlanetMap, Vec2},
    protocol::{Planet, Point},
    simulation::{ShotObservation, Termination, WorldParameters, simulate_targeting_shot},
};
use serde_json::{Value, json};
use std::io;

fn speed(hit: &Value) -> i32 {
    hit["velocity"].as_i64().unwrap() as i32
}

fn main() {
    for line in io::stdin().lines() {
        let g: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let own = g["own"].as_u64().unwrap() as u32;
        let map = PlanetMap {
            planets: g["wells"]
                .as_array()
                .unwrap()
                .iter()
                .map(|w| {
                    let r = w["radius"].as_f64().unwrap();
                    Planet {
                        x: w["position"][0].as_f64().unwrap(),
                        y: w["position"][1].as_f64().unwrap(),
                        radius: r,
                        mass: r * r * r / 10.,
                    }
                })
                .collect(),
        };
        for (index, e) in g["events"].as_array().unwrap().iter().enumerate() {
            let positions = [0u32, 1].map(|p| {
                serde_json::from_value::<Point>(e["players"][p.to_string()].clone()).unwrap()
            });
            let players = [0u32, 1].map(|p| {
                let x = &positions[p as usize];
                (p, Vec2::new(x.x.into(), x.y.into()))
            });
            let c = &e["chosen"];
            let fly = |h: &Value| {
                let shot = ShotObservation {
                    player_id: own,
                    velocity: speed(h).into(),
                    angle_degrees: h["angle_degrees"].as_f64().unwrap(),
                    points: vec![positions[own as usize].clone()],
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
                let hit = matches!(path.termination, Termination::PlayerCollision(i) if i!=own);
                json!({"v":speed(h),"wait":h["wait_ticks"],"predicted":h["flight_ticks"],"ticks":path.points.len()-1,"hit":hit})
            };
            let hits = e["hits"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|h| f64::from(speed(h)) <= e["balance"].as_f64().unwrap() + 1e-8);
            let floor = hits
                .clone()
                .filter(|h| speed(h) >= 15 && speed(c) < 15)
                .min_by_key(|h| h["flight_ticks"].as_i64().unwrap());
            let fastest = hits
                .filter(|h| speed(h) > speed(c))
                .min_by_key(|h| (-speed(h), h["flight_ticks"].as_i64().unwrap()));
            println!(
                "{}",
                json!({"seed":g["seed"],"campaign":g["campaign"],"arm":g["arm"],"index":index,"first":e["first"],"selected":fly(c),"floor":floor.map(fly),"fastest":fastest.map(fly),"balance":e["balance"]})
            );
        }
    }
}
