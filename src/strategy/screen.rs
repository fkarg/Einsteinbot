//! Approximate ballistic passages used to order exact ordinary-targeting checks.

use super::{MISS_DISTANCE_TICKS, PlanetMap, ResidualCorrection, Vec2, WorldParameters};

pub(super) struct Screen<'a> {
    pub start: Vec2,
    pub targets: &'a [(Vec2, f64)],
    pub map: &'a PlanetMap,
    pub correction: Option<&'a ResidualCorrection>,
    pub world: WorldParameters,
    pub target_radius: f64,
    pub horizon: usize,
}

pub(super) struct Passage {
    pub miss: f64,
    pub quality: f64,
}

fn advance(value: Vec2, rate: Vec2, dt: f64) -> Vec2 {
    Vec2::new(value.x + dt * rate.x, value.y + dt * rate.y)
}

fn average(first: Vec2, second: Vec2, third: Vec2, fourth: Vec2) -> Vec2 {
    Vec2::new(
        (first.x + 2.0 * second.x + 2.0 * third.x + fourth.x) / 6.0,
        (first.y + 2.0 * second.y + 2.0 * third.y + fourth.y) / 6.0,
    )
}

impl Screen<'_> {
    fn acceleration(&self, position: Vec2) -> Option<Vec2> {
        let gravity = self.map.acceleration(position).ok()?;
        Some(
            self.correction
                .map_or(gravity, |grid| advance(gravity, grid.at(position), 1.0)),
        )
    }

    fn step(&self, position: Vec2, velocity: Vec2, dt: f64) -> Option<(Vec2, Vec2)> {
        let a = self.acceleration(position)?;
        let second = advance(velocity, a, dt / 2.0);
        let b = self.acceleration(advance(position, velocity, dt / 2.0))?;
        let third = advance(velocity, b, dt / 2.0);
        let c = self.acceleration(advance(position, second, dt / 2.0))?;
        let fourth = advance(velocity, c, dt);
        let d = self.acceleration(advance(position, third, dt))?;
        Some((
            advance(position, average(velocity, second, third, fourth), dt),
            advance(velocity, average(a, b, c, d), dt),
        ))
    }

    pub fn passage(&self, (speed, angle): (i32, i32), running: impl Fn() -> bool) -> Passage {
        let mut position = self.start;
        let (sin, cos) = f64::from(angle).to_radians().sin_cos();
        let mut velocity = Vec2::new(f64::from(speed) * cos, -f64::from(speed) * sin);
        let mut passage = Passage {
            miss: f64::INFINITY,
            quality: f64::INFINITY,
        };
        let mut left_source = false;
        for tick in (0..self.horizon).step_by(2) {
            if !running() {
                break;
            }
            let dt = (self.horizon - tick).min(2) as f64;
            let Some((next, next_velocity)) = self.step(position, velocity, dt) else {
                break;
            };
            let delta = Vec2::new(next.x - position.x, next.y - position.y);
            let d2 = delta.norm_squared();
            if !d2.is_finite() || d2 == 0.0 {
                break;
            }
            let inverse_d2 = 1.0 / d2;
            let mut limit = 1.0_f64;
            // Cut the approximate path at deep contacts. Grazing events are decided by
            // the exact verifier, and the full search can still consider these controls.
            for planet in &self.map.planets {
                let away = Vec2::new(position.x - planet.x, position.y - planet.y);
                let core = (planet.radius - 2.0).max(0.0);
                let c = away.norm_squared() - core * core;
                if c <= 0.0 {
                    limit = 0.0;
                    break;
                }
                let b = away.x * delta.x + away.y * delta.y;
                let determinant = b * b - d2 * c;
                if b < 0.0 && determinant > 0.0 {
                    let entry = (-b - determinant.sqrt()) * inverse_d2;
                    if (0.0..limit).contains(&entry) {
                        limit = entry;
                    }
                }
            }

            let closest = |target: Vec2| {
                let offset = Vec2::new(target.x - position.x, target.y - position.y);
                let along =
                    ((offset.x * delta.x + offset.y * delta.y) * inverse_d2).clamp(0.0, limit);
                (advance(offset, delta, -along).norm_squared().sqrt(), along)
            };
            let mut central_passage = false;
            for &(target, bounty_penalty) in self.targets {
                let (distance, along) = closest(target);
                passage.miss = passage.miss.min(distance);
                let penalty = if distance <= self.target_radius {
                    0.0
                } else {
                    1000.0
                };
                let quality = tick as f64 + dt * along + 1.0 + MISS_DISTANCE_TICKS * distance
                    - bounty_penalty
                    + penalty;
                passage.quality = passage.quality.min(quality);
                central_passage |= distance < 0.70 * self.target_radius;
            }
            if left_source {
                central_passage |= closest(self.start).0 < self.target_radius;
            }
            left_source |= Vec2::new(next.x - self.start.x, next.y - self.start.y).norm_squared()
                > (self.target_radius + 1.0).powi(2);
            if central_passage
                || limit < 1.0
                || next.x < -self.world.margin
                || next.y < -self.world.margin
                || next.x > self.world.battlefield_width + self.world.margin
                || next.y > self.world.battlefield_height + self.world.margin
            {
                break;
            }

            position = next;
            velocity = next_velocity;
        }
        passage
    }
}
