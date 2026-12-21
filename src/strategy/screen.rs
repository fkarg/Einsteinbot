//! Approximate ballistic passages used to order exact ordinary-targeting checks.

use super::{
    EnergyOutlook, MISS_DISTANCE_TICKS, PlanetMap, ResidualCorrection, Vec2, WorldParameters,
};
use crate::estimator::ResidualCursor;

pub(super) struct Screen<'a> {
    start: Vec2,
    targets: &'a [(Vec2, f64)],
    xs: Vec<f64>,
    ys: Vec<f64>,
    masses: Vec<f64>,
    core_radii_sq: Vec<f64>,
    correction: Option<&'a ResidualCorrection>,
    start_acceleration: Option<Vec2>,
    world: WorldParameters,
    target_radius_sq: f64,
    central_radius_sq: f64,
    leave_radius_sq: f64,
    horizon: usize,
    energy_outlook: Option<EnergyOutlook>,
    flight_cost_scale: f64,
    velocity_cost_ticks: f64,
}

pub(super) struct Passage {
    pub miss: f64,
    pub quality: f64,
    pub seed_score: f64,
}

impl<'a> Screen<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        start: Vec2,
        targets: &'a [(Vec2, f64)],
        map: &PlanetMap,
        correction: Option<&'a ResidualCorrection>,
        world: WorldParameters,
        target_radius: f64,
        horizon: usize,
        energy_outlook: Option<EnergyOutlook>,
        flight_cost_scale: f64,
        velocity_cost_ticks: f64,
    ) -> Self {
        let len = map.planets.len();
        let mut xs = Vec::with_capacity(len);
        let mut ys = Vec::with_capacity(len);
        let mut masses = Vec::with_capacity(len);
        let mut core_radii_sq = Vec::with_capacity(len);
        for planet in &map.planets {
            xs.push(planet.x);
            ys.push(planet.y);
            masses.push(planet.mass);
            let core = (planet.radius - 2.0).max(0.0);
            core_radii_sq.push(core * core);
        }
        let mut screen = Self {
            start,
            targets,
            xs,
            ys,
            masses,
            core_radii_sq,
            correction,
            start_acceleration: None,
            world,
            target_radius_sq: target_radius * target_radius,
            central_radius_sq: (0.70 * target_radius).powi(2),
            leave_radius_sq: (target_radius + 1.0).powi(2),
            horizon,
            energy_outlook,
            flight_cost_scale,
            velocity_cost_ticks,
        };
        let mut cursor = correction.map(ResidualCorrection::cursor);
        screen.start_acceleration = screen.acceleration_with(start, &mut cursor);
        screen
    }

    #[inline]
    fn acceleration_with(
        &self,
        position: Vec2,
        cursor: &mut Option<ResidualCursor<'_>>,
    ) -> Option<Vec2> {
        let px = position.x;
        let py = position.y;
        let len = self.xs.len();
        let mut base = 0;

        #[cfg(target_arch = "aarch64")]
        let (mut ax, mut ay) = {
            use std::arch::aarch64::{
                vaddq_f64, vdivq_f64, vdupq_n_f64, vgetq_lane_f64, vld1q_f64, vmulq_f64,
                vsqrtq_f64, vsubq_f64,
            };
            let vpx = unsafe { vdupq_n_f64(px) };
            let vpy = unsafe { vdupq_n_f64(py) };
            let mut vax0 = unsafe { vdupq_n_f64(0.0) };
            let mut vax1 = unsafe { vdupq_n_f64(0.0) };
            let mut vay0 = unsafe { vdupq_n_f64(0.0) };
            let mut vay1 = unsafe { vdupq_n_f64(0.0) };
            while base + 4 <= len {
                unsafe {
                    let dx0 = vsubq_f64(vld1q_f64(self.xs.as_ptr().add(base)), vpx);
                    let dx1 = vsubq_f64(vld1q_f64(self.xs.as_ptr().add(base + 2)), vpx);
                    let dy0 = vsubq_f64(vld1q_f64(self.ys.as_ptr().add(base)), vpy);
                    let dy1 = vsubq_f64(vld1q_f64(self.ys.as_ptr().add(base + 2)), vpy);
                    let ms0 = vld1q_f64(self.masses.as_ptr().add(base));
                    let ms1 = vld1q_f64(self.masses.as_ptr().add(base + 2));

                    let r2_0 = vaddq_f64(vmulq_f64(dx0, dx0), vmulq_f64(dy0, dy0));
                    let r2_1 = vaddq_f64(vmulq_f64(dx1, dx1), vmulq_f64(dy1, dy1));
                    let inv_r3_0 = vdivq_f64(ms0, vmulq_f64(r2_0, vsqrtq_f64(r2_0)));
                    let inv_r3_1 = vdivq_f64(ms1, vmulq_f64(r2_1, vsqrtq_f64(r2_1)));

                    vax0 = vaddq_f64(vax0, vmulq_f64(dx0, inv_r3_0));
                    vax1 = vaddq_f64(vax1, vmulq_f64(dx1, inv_r3_1));
                    vay0 = vaddq_f64(vay0, vmulq_f64(dy0, inv_r3_0));
                    vay1 = vaddq_f64(vay1, vmulq_f64(dy1, inv_r3_1));
                }
                base += 4;
            }
            unsafe {
                let vax = vaddq_f64(vax0, vax1);
                let vay = vaddq_f64(vay0, vay1);
                (
                    vgetq_lane_f64::<0>(vax) + vgetq_lane_f64::<1>(vax),
                    vgetq_lane_f64::<0>(vay) + vgetq_lane_f64::<1>(vay),
                )
            }
        };

        #[cfg(not(target_arch = "aarch64"))]
        let (mut ax, mut ay) = {
            let mut ax = 0.0_f64;
            let mut ay = 0.0_f64;
            while base + 4 <= len {
                let xs = &self.xs[base..base + 4];
                let ys = &self.ys[base..base + 4];
                let ms = &self.masses[base..base + 4];
                for k in 0..4 {
                    let dx = xs[k] - px;
                    let dy = ys[k] - py;
                    let r2 = dx * dx + dy * dy;
                    let inv_r3 = ms[k] / (r2 * r2.sqrt());
                    ax += dx * inv_r3;
                    ay += dy * inv_r3;
                }
                base += 4;
            }
            (ax, ay)
        };

        while base < len {
            let dx = self.xs[base] - px;
            let dy = self.ys[base] - py;
            let r2 = dx * dx + dy * dy;
            let inv_r3 = self.masses[base] / (r2 * r2.sqrt());
            ax += dx * inv_r3;
            ay += dy * inv_r3;
            base += 1;
        }

        if !ax.is_finite() || !ay.is_finite() {
            return None;
        }
        if let Some(cursor) = cursor.as_mut() {
            let c = cursor.at(position);
            ax += c.x;
            ay += c.y;
        }
        Some(Vec2::new(ax, ay))
    }

    /// 3-stage 4th-order Runge-Kutta-Nyström (RKN4) step for x'' = a(x).
    #[inline]
    fn step_rkn4(
        &self,
        position: Vec2,
        velocity: Vec2,
        dt: f64,
        first_accel: Option<Vec2>,
        cursor: &mut Option<ResidualCursor<'_>>,
    ) -> Option<(Vec2, Vec2)> {
        let k1 = match first_accel {
            Some(a) => a,
            None => self.acceleration_with(position, cursor)?,
        };
        let half_dt = 0.5 * dt;
        let dt2 = dt * dt;
        let x2 = Vec2::new(
            position.x + half_dt * velocity.x + (0.125 * dt2) * k1.x,
            position.y + half_dt * velocity.y + (0.125 * dt2) * k1.y,
        );
        let k2 = self.acceleration_with(x2, cursor)?;
        let x3 = Vec2::new(
            position.x + dt * velocity.x + (0.5 * dt2) * k2.x,
            position.y + dt * velocity.y + (0.5 * dt2) * k2.y,
        );
        let k3 = self.acceleration_with(x3, cursor)?;
        let dt2_6 = dt2 / 6.0;
        let dt_6 = dt / 6.0;
        let next_pos = Vec2::new(
            position.x + dt * velocity.x + dt2_6 * (k1.x + 2.0 * k2.x),
            position.y + dt * velocity.y + dt2_6 * (k1.y + 2.0 * k2.y),
        );
        let next_vel = Vec2::new(
            velocity.x + dt_6 * (k1.x + 4.0 * k2.x + k3.x),
            velocity.y + dt_6 * (k1.y + 4.0 * k2.y + k3.y),
        );
        Some((next_pos, next_vel))
    }

    pub fn passage(&self, (speed, angle): (i32, i32), running: impl Fn() -> bool) -> Passage {
        let mut passage = Passage {
            miss: f64::INFINITY,
            quality: f64::INFINITY,
            seed_score: f64::INFINITY,
        };
        let Some(start_accel) = self.start_acceleration else {
            return passage;
        };
        let mut cursor = self.correction.map(ResidualCorrection::cursor);
        let mut position = self.start;
        let (sin, cos) = f64::from(angle).to_radians().sin_cos();
        let mut velocity = Vec2::new(f64::from(speed) * cos, -f64::from(speed) * sin);
        let mut best_miss_sq = f64::INFINITY;
        let mut left_source = false;
        let min_x = -self.world.margin;
        let min_y = -self.world.margin;
        let max_x = self.world.battlefield_width + self.world.margin;
        let max_y = self.world.battlefield_height + self.world.margin;
        let planet_count = self.xs.len();
        let miss_weight_sq = MISS_DISTANCE_TICKS * MISS_DISTANCE_TICKS;
        let wait_ticks = self
            .energy_outlook
            .map_or(0, |outlook| outlook.wait_ticks(speed));
        let control_cost = self.flight_cost_scale * wait_ticks as f64
            + self.velocity_cost_ticks * f64::from(speed);

        for tick in (0..self.horizon).step_by(2) {
            if !running() {
                break;
            }
            let dt = (self.horizon - tick).min(2) as f64;
            let first = (tick == 0).then_some(start_accel);
            let Some((next, next_velocity)) =
                self.step_rkn4(position, velocity, dt, first, &mut cursor)
            else {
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
            for i in 0..planet_count {
                let away_x = position.x - self.xs[i];
                let away_y = position.y - self.ys[i];
                let c = away_x * away_x + away_y * away_y - self.core_radii_sq[i];
                if c <= 0.0 {
                    limit = 0.0;
                    break;
                }
                let b = away_x * delta.x + away_y * delta.y;
                if b < 0.0 {
                    let determinant = b * b - d2 * c;
                    if determinant > 0.0 {
                        let entry = (-b - determinant.sqrt()) * inverse_d2;
                        if (0.0..limit).contains(&entry) {
                            limit = entry;
                        }
                    }
                }
            }

            let closest_sq = |target: Vec2| {
                let ox = target.x - position.x;
                let oy = target.y - position.y;
                let along = ((ox * delta.x + oy * delta.y) * inverse_d2).clamp(0.0, limit);
                let rx = ox - along * delta.x;
                let ry = oy - along * delta.y;
                (rx * rx + ry * ry, along)
            };
            let mut central_passage = false;
            for &(target, bounty_penalty) in self.targets {
                let (dist_sq, along) = closest_sq(target);
                let in_radius = dist_sq <= self.target_radius_sq;
                let seed_base = control_cost
                    + self.flight_cost_scale * (tick as f64 + dt * along + 1.0)
                    - bounty_penalty;
                let base = seed_base + if in_radius { 0.0 } else { 1000.0 };
                let can_improve_miss = dist_sq < best_miss_sq;
                let quality_slack = passage.quality - base;
                let can_improve_quality =
                    quality_slack > 0.0 && dist_sq * miss_weight_sq < quality_slack * quality_slack;
                let seed_slack = passage.seed_score - seed_base;
                let can_improve_seed =
                    seed_slack > 0.0 && dist_sq * miss_weight_sq < seed_slack * seed_slack;
                if can_improve_miss || can_improve_quality || can_improve_seed {
                    let distance = dist_sq.sqrt();
                    if dist_sq < best_miss_sq {
                        best_miss_sq = dist_sq;
                        passage.miss = distance;
                    }
                    let seed = seed_base + MISS_DISTANCE_TICKS * distance;
                    if seed < passage.seed_score {
                        passage.seed_score = seed;
                    }
                    let quality = base + MISS_DISTANCE_TICKS * distance;
                    if quality < passage.quality {
                        passage.quality = quality;
                    }
                }
                central_passage |= dist_sq < self.central_radius_sq;
            }
            if left_source {
                central_passage |= closest_sq(self.start).0 < self.target_radius_sq;
            }
            left_source |= Vec2::new(next.x - self.start.x, next.y - self.start.y).norm_squared()
                > self.leave_radius_sq;
            if central_passage
                || limit < 1.0
                || next.x < min_x
                || next.y < min_y
                || next.x > max_x
                || next.y > max_y
            {
                break;
            }

            position = next;
            velocity = next_velocity;
        }
        passage
    }
}
