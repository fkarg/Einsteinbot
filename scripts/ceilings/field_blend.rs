//! Direct force interpolation on future shots in a readiness replay.
#[allow(dead_code)]
#[path = "devtool/world.rs"]
mod world;
use einsteinbot::{
    estimator::{shot_position_rmse, sparse},
    map::{PlanetMap, Vec2},
    protocol::ServerEvent,
    simulation::WorldParameters,
};
use serde_json::{Value, json};
use std::io;

fn blend(a: &PlanetMap, b: &PlanetMap, w: f64) -> PlanetMap {
    let planets = [(a, 1. - w), (b, w)]
        .into_iter()
        .filter(|(_, k)| *k > 0.)
        .flat_map(|(map, k)| {
            map.planets.iter().cloned().map(move |mut p| {
                p.mass *= k;
                p
            })
        })
        .collect();
    PlanetMap { planets }
}

fn main() {
    let db = std::env::args().nth(1).unwrap();
    let w = world::load("capture:2", 200, &db).unwrap();
    let (indices, paths): (Vec<_>, Vec<_>) = w.paths().into_iter().unzip();
    let truth = PlanetMap {
        planets: w.truth.clone(),
    };
    for line in io::stdin().lines() {
        let (seq, n, k, weight): (i64, usize, usize, f64) =
            serde_json::from_str(&line.unwrap()).unwrap();
        let decision = w.decisions.iter().find(|r| r.seq == seq).unwrap();
        let clock = decision.data["bot_state"]["clock_ms"].as_i64().unwrap();
        assert!(n <= k && w.events[indices[n - 1]].ts + 150 <= clock);
        assert!(w.events[indices[k - 1]].seq < seq && w.events[indices[k - 1]].ts < clock);
        let b = &decision.data["map_belief"];
        assert!(b["paths_fitted"].as_u64().unwrap() <= k as u64);
        let ordinary = PlanetMap {
            planets: serde_json::from_value(b["planets"].clone()).unwrap(),
        };
        let sparse = PlanetMap {
            planets: sparse::fit(&paths[..n], sparse::Mode::Full),
        };
        let strong = weight * weight / (weight * weight + (1. - weight) * (1. - weight));
        let models = [0., 1., 0.5, weight, strong].map(|p| blend(&ordinary, &sparse, p));
        let start = w.events.partition_point(|e| e.seq <= seq);
        let mut scores = Vec::<Value>::new();
        for (shot, &index) in paths.iter().zip(&indices).skip(k) {
            if index <= start
                || shot.points.len() < 8
                || (shot.velocity == 3. && shot.angle_degrees.fract() != 0.)
            {
                continue;
            }
            let launched_after = w.events[start..index].iter().any(|e| {
                e.ts > clock
                    && matches!(e.event, ServerEvent::ShotBegin { player_id, velocity, angle }
                        if player_id == shot.player_id
                           && velocity == shot.velocity
                           && angle == shot.angle_degrees)
            });
            if !launched_after {
                continue;
            }
            let mut field = [0.; 5];
            let mut power = 0.;
            for p in &shot.points[1..shot.points.len() - 1] {
                let x = Vec2::new(p.x as f64, p.y as f64);
                let actual = truth.acceleration(x).unwrap();
                power += actual.x.powi(2) + actual.y.powi(2);
                for (i, map) in models.iter().enumerate() {
                    let g = map.acceleration(x).unwrap();
                    field[i] += (g.x - actual.x).powi(2) + (g.y - actual.y).powi(2);
                }
            }
            let rmse = models.each_ref().map(|m| {
                shot_position_rmse(m, shot, WorldParameters::default())
                    .unwrap()
                    .unwrap()
            });
            scores.push(json!({
                "field":field.map(|x|(x/power).sqrt()),
                "position":rmse
            }));
            if scores.len() == 8 {
                break;
            }
        }
        println!(
            "{}",
            json!({"n":n,"k":k,"seq":seq,"w":weight,"shots":scores})
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use einsteinbot::protocol::Planet;
    #[test]
    fn mass_blend_interpolates_force() {
        let one = |x| PlanetMap {
            planets: vec![Planet {
                x,
                y: 0.,
                mass: 100.,
                radius: 1.,
            }],
        };
        let m = blend(&one(10.), &one(-10.), 0.25);
        assert!((m.acceleration(Vec2::new(0., 0.)).unwrap().x - 0.5).abs() < 1e-12);
    }
}
