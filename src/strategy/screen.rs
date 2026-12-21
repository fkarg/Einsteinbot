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
    fn planet_acceleration(&self, px: f64, py: f64) -> (f64, f64) {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 support was verified at runtime above.
            return unsafe { self.planet_acceleration_avx2(px, py) };
        }

        let len = self.xs.len();
        let mut base = 0;

        #[cfg(target_arch = "aarch64")]
        let (mut ax, mut ay) = {
            use std::arch::aarch64::{
                vaddq_f64, vdivq_f64, vdupq_n_f64, vfmaq_f64, vgetq_lane_f64, vld1q_f64, vmulq_f64,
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

                    let r2_0 = vfmaq_f64(vmulq_f64(dx0, dx0), dy0, dy0);
                    let r2_1 = vfmaq_f64(vmulq_f64(dx1, dx1), dy1, dy1);
                    let inv_r3_0 = vdivq_f64(ms0, vmulq_f64(r2_0, vsqrtq_f64(r2_0)));
                    let inv_r3_1 = vdivq_f64(ms1, vmulq_f64(r2_1, vsqrtq_f64(r2_1)));

                    vax0 = vfmaq_f64(vax0, dx0, inv_r3_0);
                    vax1 = vfmaq_f64(vax1, dx1, inv_r3_1);
                    vay0 = vfmaq_f64(vay0, dy0, inv_r3_0);
                    vay1 = vfmaq_f64(vay1, dy1, inv_r3_1);
                }
                base += 4;
            }
            if base + 2 <= len {
                unsafe {
                    let dx0 = vsubq_f64(vld1q_f64(self.xs.as_ptr().add(base)), vpx);
                    let dy0 = vsubq_f64(vld1q_f64(self.ys.as_ptr().add(base)), vpy);
                    let ms0 = vld1q_f64(self.masses.as_ptr().add(base));

                    let r2_0 = vfmaq_f64(vmulq_f64(dx0, dx0), dy0, dy0);
                    let inv_r3_0 = vdivq_f64(ms0, vmulq_f64(r2_0, vsqrtq_f64(r2_0)));

                    vax0 = vfmaq_f64(vax0, dx0, inv_r3_0);
                    vay0 = vfmaq_f64(vay0, dy0, inv_r3_0);
                }
                base += 2;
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
        (ax, ay)
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn planet_acceleration_avx2(&self, px: f64, py: f64) -> (f64, f64) {
        use std::arch::x86_64::{
            _mm_add_pd, _mm_cvtsd_f64, _mm_unpackhi_pd, _mm256_add_pd, _mm256_castpd256_pd128,
            _mm256_div_pd, _mm256_extractf128_pd, _mm256_loadu_pd, _mm256_mul_pd, _mm256_set1_pd,
            _mm256_setzero_pd, _mm256_sqrt_pd, _mm256_sub_pd,
        };
        let len = self.xs.len();
        let mut base = 0;

        let (mut ax, mut ay) = unsafe {
            let vpx = _mm256_set1_pd(px);
            let vpy = _mm256_set1_pd(py);
            let mut vax = _mm256_setzero_pd();
            let mut vay = _mm256_setzero_pd();
            while base + 4 <= len {
                let dx = _mm256_sub_pd(_mm256_loadu_pd(self.xs.as_ptr().add(base)), vpx);
                let dy = _mm256_sub_pd(_mm256_loadu_pd(self.ys.as_ptr().add(base)), vpy);
                let ms = _mm256_loadu_pd(self.masses.as_ptr().add(base));

                let r2 = _mm256_add_pd(_mm256_mul_pd(dx, dx), _mm256_mul_pd(dy, dy));
                let inv_r3 = _mm256_div_pd(ms, _mm256_mul_pd(r2, _mm256_sqrt_pd(r2)));

                vax = _mm256_add_pd(vax, _mm256_mul_pd(dx, inv_r3));
                vay = _mm256_add_pd(vay, _mm256_mul_pd(dy, inv_r3));
                base += 4;
            }
            let ax2 = _mm_add_pd(_mm256_castpd256_pd128(vax), _mm256_extractf128_pd::<1>(vax));
            let ay2 = _mm_add_pd(_mm256_castpd256_pd128(vay), _mm256_extractf128_pd::<1>(vay));
            (
                _mm_cvtsd_f64(ax2) + _mm_cvtsd_f64(_mm_unpackhi_pd(ax2, ax2)),
                _mm_cvtsd_f64(ay2) + _mm_cvtsd_f64(_mm_unpackhi_pd(ay2, ay2)),
            )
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
        (ax, ay)
    }

    #[inline]
    fn acceleration_with(
        &self,
        position: Vec2,
        cursor: &mut Option<ResidualCursor<'_>>,
    ) -> Option<Vec2> {
        let (mut ax, mut ay) = self.planet_acceleration(position.x, position.y);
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
                let base = control_cost + self.flight_cost_scale * (tick as f64 + dt * along + 1.0)
                    - bounty_penalty
                    + if in_radius { 0.0 } else { 1000.0 };
                let can_improve_miss = dist_sq < best_miss_sq;
                let quality_slack = passage.quality - base;
                let can_improve_quality =
                    quality_slack > 0.0 && dist_sq * miss_weight_sq < quality_slack * quality_slack;
                if can_improve_miss || can_improve_quality {
                    let distance = dist_sq.sqrt();
                    if dist_sq < best_miss_sq {
                        best_miss_sq = dist_sq;
                        passage.miss = distance;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Planet;

    fn sample_map(n: usize) -> PlanetMap {
        PlanetMap {
            planets: (0..n)
                .map(|i| Planet {
                    x: 120.0 + (i % 6) as f64 * 260.0,
                    y: 140.0 + (i / 6) as f64 * 220.0,
                    radius: 25.0 + (i % 5) as f64 * 5.0,
                    mass: 1500.0 + i as f64 * 310.0,
                })
                .collect(),
        }
    }

    #[test]
    fn planet_acceleration_matches_scalar_reference() {
        for n in [0, 1, 3, 4, 7, 8, 11, 24, 27] {
            let map = sample_map(n);
            let targets = [(Vec2::new(1400.0, 600.0), 0.0)];
            let screen = Screen::new(
                Vec2::new(80.0, 80.0),
                &targets,
                &map,
                None,
                WorldParameters::default(),
                4.0,
                180,
                None,
                1.0,
                0.0,
            );
            for k in 0..32 {
                let p = Vec2::new(60.0 + k as f64 * 51.0, 90.0 + ((k * 73) % 850) as f64);
                let (ax, ay) = screen.planet_acceleration(p.x, p.y);
                let (mut ex, mut ey) = (0.0_f64, 0.0_f64);
                for planet in &map.planets {
                    let dx = planet.x - p.x;
                    let dy = planet.y - p.y;
                    let r2 = dx * dx + dy * dy;
                    let inv_r3 = planet.mass / (r2 * r2.sqrt());
                    ex += dx * inv_r3;
                    ey += dy * inv_r3;
                }
                let scale = ex.abs().max(ey.abs()).max(1e-6);
                assert!(
                    (ax - ex).abs() <= 1e-12 * scale && (ay - ey).abs() <= 1e-12 * scale,
                    "n={n} p={p:?} got=({ax},{ay}) expected=({ex},{ey})"
                );
            }
        }
    }

    #[test]
    #[ignore]
    fn bench_screen_24_planets() {
        let map = sample_map(24);
        let targets = [
            (Vec2::new(1400.0, 600.0), 0.0),
            (Vec2::new(900.0, 800.0), 0.0),
        ];
        let screen = Screen::new(
            Vec2::new(80.0, 80.0),
            &targets,
            &map,
            None,
            WorldParameters::default(),
            4.0,
            180,
            None,
            1.0,
            0.0,
        );
        let controls: Vec<(i32, i32)> = (0..36)
            .flat_map(|a| [6, 10, 14, 18, 22].into_iter().map(move |v| (v, a * 10)))
            .collect();

        // Microbench planet_acceleration
        let positions: Vec<Vec2> = (0..1024)
            .map(|k| Vec2::new(50.0 + (k as f64) * 1.7, 50.0 + ((k * 37) % 900) as f64))
            .collect();
        let iters = 4000;
        let t0 = std::time::Instant::now();
        let mut sink = 0.0_f64;
        for _ in 0..iters {
            for &p in &positions {
                let (ax, ay) = screen.planet_acceleration(p.x, p.y);
                sink += ax + ay;
            }
        }
        let dt_acc = t0.elapsed();
        println!(
            "planet_acceleration: {:.2} ns/call (sink={sink:.6})",
            dt_acc.as_nanos() as f64 / (iters * positions.len()) as f64
        );

        // Full Screen::passage over 180 controls x 20 rounds
        let rounds = 20;
        let t1 = std::time::Instant::now();
        let mut qsink = 0.0_f64;
        for _ in 0..rounds {
            for &ctrl in &controls {
                let p = screen.passage(ctrl, || true);
                if p.miss.is_finite() {
                    qsink += p.miss;
                }
            }
        }
        let dt_pass = t1.elapsed();
        println!(
            "Screen::passage ({} controls): {:.2} us/control ({:.2} ms/sweep, sink={qsink:.3})",
            controls.len(),
            dt_pass.as_nanos() as f64 / (rounds * controls.len()) as f64 / 1000.0,
            dt_pass.as_secs_f64() * 1000.0 / rounds as f64,
        );
    }
}
