//! Step all active rays together so each native FMM call sees a full batch.
//! The direct batch arm uses this same integration, collision and indexing.
use super::fmm::Fmm;
use super::rays::{Density, HORIZON, Ray, Wave, launches};
use einsteinbot::map::Vec2;
use einsteinbot::protocol::Point;
use einsteinbot::simulation::{Termination, WorldParameters};
use einsteinbot::strategy::MapBelief;
use std::time::Instant;

struct Motion {
    position: Vec2,
    velocity: Vec2,
    acceleration: Vec2,
    active: bool,
}

#[derive(Default, serde::Serialize)]
pub(super) struct BatchStats {
    pub batches: usize,
    pub targets: usize,
    pub field_us: u128,
    pub source_setup_us: u128,
}

pub(super) fn build(
    origin: &Point,
    belief: &MapBelief,
    world: WorldParameters,
    density: Density,
    fmm: Option<&Fmm>,
) -> Result<(Wave, BatchStats), String> {
    let map = &belief.map;
    let correction = |position| {
        belief
            .residual_correction
            .as_ref()
            .map_or_else(Vec2::default, |field| field.at(position))
    };
    let initial = super::point(origin);
    let Ok(gravity) = map.acceleration(initial) else {
        let rays = launches(density)
            .map(|(speed, angle)| Ray {
                speed,
                angle,
                points: Vec::new(),
                termination: None,
            })
            .collect();
        return Ok((
            Wave::index(origin.clone(), rays, density),
            BatchStats::default(),
        ));
    };
    let residual = correction(initial);
    let acceleration = Vec2::new(gravity.x + residual.x, gravity.y + residual.y);
    let (mut rays, mut motions): (Vec<_>, Vec<_>) = launches(density)
        .map(|(speed, angle)| {
            let radians = angle.to_radians();
            (
                Ray {
                    speed,
                    angle,
                    points: vec![origin.clone()],
                    termination: Some(Termination::SampleLimit),
                },
                Motion {
                    position: initial,
                    velocity: Vec2::new(
                        f64::from(speed) * radians.cos(),
                        -f64::from(speed) * radians.sin(),
                    ),
                    acceleration,
                    active: true,
                },
            )
        })
        .unzip();
    let setup = Instant::now();
    let mut field = fmm.map(|fmm| fmm.field(map));
    let mut stats = BatchStats {
        source_setup_us: setup.elapsed().as_micros(),
        ..BatchStats::default()
    };
    let mut indices = Vec::with_capacity(rays.len());
    let mut targets = Vec::with_capacity(rays.len());
    let mut direct = Vec::with_capacity(rays.len());

    const DT: f64 = 0.5;
    for step in 1..=HORIZON * 2 {
        indices.clear();
        targets.clear();
        for (i, motion) in motions
            .iter_mut()
            .enumerate()
            .filter(|(_, motion)| motion.active)
        {
            let x =
                motion.position.x + motion.velocity.x * DT + motion.acceleration.x * 0.5 * DT * DT;
            let y =
                motion.position.y + motion.velocity.y * DT + motion.acceleration.y * 0.5 * DT * DT;
            motion.position = Vec2::new(x, y);
            let mut collision = None;
            let mut singular = false;
            for (planet_index, planet) in map.planets.iter().enumerate() {
                let dx = planet.x - x;
                let dy = planet.y - y;
                let distance_squared = dx * dx + dy * dy;
                singular |= distance_squared == 0.0;
                if distance_squared <= planet.radius * planet.radius && collision.is_none() {
                    collision = Some(Termination::PlanetCollision(planet_index));
                }
            }
            if singular {
                rays[i].points.clear();
                rays[i].termination = None;
                motion.active = false;
                continue;
            }
            let outside = x < -world.margin
                || x > world.battlefield_width + world.margin
                || y < -world.margin
                || y > world.battlefield_height + world.margin;
            let stopped = collision.or(outside.then_some(Termination::BattlefieldMargin));
            if stopped.is_some() || step % 2 == 0 {
                rays[i].points.push(Point {
                    x: x as f32,
                    y: y as f32,
                });
            }
            if let Some(termination) = stopped {
                rays[i].termination = Some(termination);
                motion.active = false;
            } else if step != HORIZON * 2 {
                indices.push(i);
                targets.push([x, y, 0.0]);
            }
        }
        if targets.is_empty() {
            break;
        }
        let started = Instant::now();
        let forces = if let Some(field) = &mut field {
            field.evaluate(&targets, true)?
        } else {
            direct.clear();
            for &[x, y, _] in &targets {
                let a = map
                    .acceleration(Vec2::new(x, y))
                    .map_err(|e| e.to_string())?;
                direct.push([a.x, a.y, 0.0]);
            }
            &direct
        };
        stats.batches += 1;
        stats.targets += targets.len();
        stats.field_us += started.elapsed().as_micros();
        for (&i, &[x, y, _]) in indices.iter().zip(forces) {
            let motion = &mut motions[i];
            let residual = correction(motion.position);
            let next = Vec2::new(x + residual.x, y + residual.y);
            motion.velocity.x += (motion.acceleration.x + next.x) * 0.5 * DT;
            motion.velocity.y += (motion.acceleration.y + next.y) * 0.5 * DT;
            motion.acceleration = next;
        }
    }
    Ok((Wave::index(origin.clone(), rays, density), stats))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wave::rays::BASELINE;
    use einsteinbot::{map::PlanetMap, protocol::Planet};

    #[test]
    fn singular_launch_has_no_routes_in_either_integrator() {
        let origin = Point { x: 100.0, y: 120.0 };
        let belief = MapBelief::new(
            PlanetMap {
                planets: vec![Planet {
                    x: 100.0,
                    y: 120.0,
                    mass: 1000.0,
                    radius: 32.0,
                }],
            },
            None,
        );
        let world = WorldParameters::default();
        for wave in [
            Wave::build(1, origin.clone(), &belief, world, BASELINE, |_| None),
            build(&origin, &belief, world, BASELINE, None).unwrap().0,
        ] {
            assert_eq!(wave.rays.len(), 576);
            assert!(
                wave.rays
                    .iter()
                    .all(|ray| ray.points.is_empty() && ray.termination.is_none())
            );
        }
    }

    #[test]
    fn direct_batch_reproduces_scalar_paths_and_collisions() {
        let origin = Point { x: 100.0, y: 120.0 };
        let belief = MapBelief::new(
            PlanetMap {
                planets: vec![Planet {
                    x: 225.0,
                    y: 120.0,
                    mass: 1000.0,
                    radius: 32.0,
                }],
            },
            None,
        );
        let world = WorldParameters::default();
        let scalar = Wave::build(1, origin.clone(), &belief, world, BASELINE, |_| None);
        let (batch, _) = build(&origin, &belief, world, BASELINE, None).unwrap();
        assert_eq!(scalar.rays.len(), 576);
        assert!(
            scalar
                .rays
                .iter()
                .any(|ray| matches!(ray.termination, Some(Termination::PlanetCollision(0))))
        );
        for (a, b) in scalar.rays.iter().zip(&batch.rays) {
            assert_eq!(a.termination, b.termination);
            assert_eq!(a.points, b.points);
        }
    }
}
