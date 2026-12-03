//! Exact fixed-roster labels for a small synthetic oracle targeting model.
use crate::targeting::{Situation, fly, situations};
use einsteinbot::estimator::synthetic_world;
use einsteinbot::map::{PlanetMap, Vec2};
use einsteinbot::simulation::{Termination, WorldParameters};
use einsteinbot::strategy::TargetingSettings;
use rayon::prelude::*;
use serde::Serialize;
use serde_json::json;

const USAGE: &str = "Usage: devtool aim-data SEED SITUATIONS";
const HEIGHT: usize = 18;
const WIDTH: usize = 32;
const SPEED_MIN: i32 = 2;
const SPEED_MAX: i32 = 10;

type Impact = Option<(u32, usize)>;

fn label_lattice(map: &PlanetMap, situation: &Situation) -> Result<Vec<Impact>, String> {
    let state = situation.state(&[]);
    let samples = TargetingSettings::default().max_simulation_ticks;
    (SPEED_MIN..=SPEED_MAX)
        .flat_map(|speed| (-180..180).map(move |angle| (speed, angle)))
        .map(|(speed, angle)| {
            if f64::from(speed) > situation.energy {
                return Ok(None);
            }
            let (path, _) = fly(map, &state, situation.own, speed, f64::from(angle), samples)
                .ok_or_else(|| format!("could not simulate speed {speed}, angle {angle}"))?;
            Ok(match path.termination {
                Termination::PlayerCollision(victim) if victim != situation.own => {
                    Some((victim, path.points.len() - 1))
                }
                _ => None,
            })
        })
        .collect()
}

fn field_raster(map: &PlanetMap, world: WorldParameters) -> Result<[Vec<f32>; 3], String> {
    let mut field = std::array::from_fn(|_| Vec::with_capacity(WIDTH * HEIGHT));
    for row in 0..HEIGHT {
        for col in 0..WIDTH {
            let p = Vec2::new(
                (col as f64 + 0.5) * world.battlefield_width / WIDTH as f64,
                (row as f64 + 0.5) * world.battlefield_height / HEIGHT as f64,
            );
            let clearance = map
                .planets
                .iter()
                .map(|planet| (p.x - planet.x).hypot(p.y - planet.y) - planet.radius)
                .fold(f64::INFINITY, f64::min);
            let acceleration = if clearance > 0.0 {
                map.acceleration(p).map_err(|error| error.to_string())?
            } else {
                Vec2::default()
            };
            field[0].push(acceleration.x.asinh() as f32);
            field[1].push(acceleration.y.asinh() as f32);
            field[2].push((clearance / 64.0).clamp(-1.0, 1.0) as f32);
        }
    }
    Ok(field)
}

#[derive(Serialize)]
struct PlayerInput {
    id: u32,
    normalized_position: [f32; 2],
    cell: [usize; 2],
    bearing_degrees: i32,
}

pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let seed = args.next().ok_or(USAGE)?;
    if seed == "--help" || seed == "-h" {
        println!("{USAGE}");
        return Ok(());
    }
    let seed = seed.parse::<u64>().map_err(|_| USAGE)?;
    let count = args
        .next()
        .ok_or(USAGE)?
        .parse::<usize>()
        .map_err(|_| USAGE)?;
    if count == 0 || args.next().is_some() {
        return Err(USAGE.into());
    }
    let (planets, _) = synthetic_world(seed, 24, 0);
    let map = PlanetMap { planets };
    let world = WorldParameters::default();
    let field = field_raster(&map, world)?;
    let cases = situations(seed, &map.planets, count)
        .into_par_iter()
        .map(|mut case| {
            case.energy = f64::from(SPEED_MAX);
            let launch = &case.players[0].1;
            let players = case
                .players
                .iter()
                .map(|(id, point)| {
                    let dx = f64::from(point.x) - f64::from(launch.x);
                    let dy = f64::from(point.y) - f64::from(launch.y);
                    let x = f64::from(point.x) / world.battlefield_width;
                    let y = f64::from(point.y) / world.battlefield_height;
                    PlayerInput {
                        id: *id,
                        normalized_position: [x as f32, y as f32],
                        cell: [(y * HEIGHT as f64) as usize, (x * WIDTH as f64) as usize],
                        bearing_degrees: (-dy).atan2(dx).to_degrees().round() as i32,
                    }
                })
                .collect::<Vec<_>>();
            Ok(json!({
                "shooter": case.own,
                "players": players,
                "impacts": label_lattice(&map, &case)?,
            }))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let layout = json!({
        "schema": 1,
        "seed": seed,
        "field_mode": "oracle",
        "field_shape": [3, HEIGHT, WIDTH],
        "field": field,
        "speeds": [SPEED_MIN, SPEED_MAX],
        "angles": [-180, 179],
        "max_flight_ticks": TargetingSettings::default().max_simulation_ticks - 1,
        "cases": cases,
    });
    serde_json::to_writer(std::io::stdout().lock(), &layout).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use einsteinbot::protocol::Point;

    #[test]
    fn labels_the_first_victim_at_each_legal_integer_control() {
        let map = PlanetMap { planets: vec![] };
        let mut situation = Situation {
            own: 1,
            players: vec![
                (1, Point { x: 100.0, y: 100.0 }),
                (2, Point { x: 139.9, y: 100.0 }),
                (3, Point { x: 119.9, y: 100.0 }),
            ],
            energy: 2.9,
        };
        let impacts = label_lattice(&map, &situation).unwrap();
        assert_eq!(impacts.len(), 9 * 360);
        assert_eq!(impacts[180], Some((3, 8)));
        assert_eq!(impacts[0], None);
        assert_eq!(impacts[360 + 180], None);
        situation.players.pop();
        assert_eq!(label_lattice(&map, &situation).unwrap()[180], Some((2, 18)));
    }
}
