//! Frozen opening study. Report every candidate for identical prefix scoring.
use crate::{eval, world};
use einsteinbot::estimator::sparse::{self, Mode};
use einsteinbot::{
    estimator::shot_position_rmse, map::PlanetMap, protocol::ServerEvent,
    simulation::WorldParameters,
};
use serde_json::json;
use std::time::Instant;

pub fn run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let db = args.next().ok_or("Usage: devtool sparse DB")?;
    let world = world::load("capture:2", 96, &db)?;
    let (indices, observations): (Vec<_>, Vec<_>) = world.paths().into_iter().unzip();
    if observations.len() < 60 || world.truth.is_empty() {
        return Err("need 60 paths and referee geometry".into());
    }
    let mut output = json!({});
    for n in [5, 8, 12, 15, 16, 24, 30, 32, 44, 60, 96] {
        let Some(prefix) = observations.get(..n) else {
            continue;
        };
        // Score only deliberate shots actually launched after this prefix.
        let start = indices[n - 1] + 1;
        let future: Vec<_> = observations
            .iter()
            .zip(&indices)
            .skip(n)
            .filter(|(shot, index)| {
                if shot.velocity == 3. && shot.angle_degrees.fract() != 0. {
                    return false;
                }
                world.events[start..**index].iter().any(|e| {
                    matches!(&e.event, ServerEvent::ShotBegin { player_id, velocity, angle }
                        if *player_id == shot.player_id
                            && *velocity == shot.velocity
                            && *angle == shot.angle_degrees)
                })
            })
            .take(24)
            .map(|(obs, _)| obs)
            .collect();
        for (label, mode) in [
            ("native", Mode::Full),
            ("plain", Mode::Unprojected),
            ("short", Mode::Reduced),
            ("quick", Mode::ReducedUnprojected),
            ("one", Mode::SingleStep),
        ] {
            if label != "native" && ![8, 15, 30, 60].contains(&n) {
                continue;
            }
            let timer = Instant::now();
            let planets = sparse::fit(prefix, mode);
            let us = timer.elapsed().as_micros();
            let mut score = eval::score_map(&world, &planets, prefix);
            score["us"] = json!(us);
            let map = PlanetMap { planets };
            score["future"] = json!(
                future
                    .iter()
                    .map(|shot| shot_position_rmse(&map, shot, WorldParameters::default()))
                    .collect::<Result<Vec<_>, _>>()?
            );
            output[n.to_string()][label] = json!(map.planets);
            output[n.to_string()]["metrics"][label] = score;
        }
    }
    println!("{output}");
    Ok(())
}
