use crate::protocol::Planet;
use nalgebra::DMatrix;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f64,
    pub y: f64,
}

impl Vec2 {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    pub fn norm_squared(self) -> f64 {
        self.x * self.x + self.y * self.y
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix2 {
    pub xx: f64,
    pub xy: f64,
    pub yx: f64,
    pub yy: f64,
}

impl Default for Matrix2 {
    fn default() -> Self {
        Self {
            xx: 0.0,
            xy: 0.0,
            yx: 0.0,
            yy: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tensor2 {
    /// `values[component][first_derivative][second_derivative]`.
    pub values: [[[f64; 2]; 2]; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlanetMap {
    pub planets: Vec<Planet>,
}

pub(crate) const SOA_MIN_PLANETS: usize = 8;
const SOA_MAX_PLANETS: usize = 64;

/// Stack-resident 4-wide SoA copy of a `PlanetMap` for bit-exact gravity integration.
#[repr(C, align(32))]
pub(crate) struct GravitySoa {
    xs: [f64; SOA_MAX_PLANETS],
    ys: [f64; SOA_MAX_PLANETS],
    masses: [f64; SOA_MAX_PLANETS],
    radii_sq: [f64; SOA_MAX_PLANETS],
    len: usize,
}

impl GravitySoa {
    pub(crate) fn from_planets(planets: &[Planet]) -> Option<Self> {
        let len = planets.len();
        if len > SOA_MAX_PLANETS {
            return None;
        }
        let mut xs = [0.0; SOA_MAX_PLANETS];
        let mut ys = [0.0; SOA_MAX_PLANETS];
        let mut masses = [0.0; SOA_MAX_PLANETS];
        let mut radii_sq = [0.0; SOA_MAX_PLANETS];
        for (i, planet) in planets.iter().enumerate() {
            xs[i] = planet.x;
            ys[i] = planet.y;
            masses[i] = planet.mass;
            radii_sq[i] = planet.radius * planet.radius;
        }
        Some(Self {
            xs,
            ys,
            masses,
            radii_sq,
            len,
        })
    }

    #[inline]
    pub(crate) fn acceleration_sample<const CHECK_COLLISION: bool>(
        &self,
        position: Vec2,
    ) -> Result<(Vec2, Option<usize>), SingularFieldError> {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 support was verified at runtime above.
            return unsafe { self.acceleration_sample_avx2::<CHECK_COLLISION>(position) };
        }

        let mut rx = 0.0_f64;
        let mut ry = 0.0_f64;
        let mut collision = None;
        let px = position.x;
        let py = position.y;
        let len = self.len;
        let mut base = 0;

        #[cfg(target_arch = "aarch64")]
        {
            use std::arch::aarch64::{
                vaddq_f64, vceqzq_f64, vcleq_f64, vdivq_f64, vdupq_n_f64, vdupq_n_u64,
                vgetq_lane_f64, vld1q_f64, vmaxvq_u32, vmulq_f64, vorrq_u64, vreinterpretq_u32_u64,
                vsqrtq_f64, vsubq_f64,
            };
            let vpx = unsafe { vdupq_n_f64(px) };
            let vpy = unsafe { vdupq_n_f64(py) };
            let mut any_sing = unsafe { vdupq_n_u64(0) };
            let mut any_hit = unsafe { vdupq_n_u64(0) };
            while base + 4 <= len {
                unsafe {
                    let xs0 = vld1q_f64(self.xs.as_ptr().add(base));
                    let xs1 = vld1q_f64(self.xs.as_ptr().add(base + 2));
                    let ys0 = vld1q_f64(self.ys.as_ptr().add(base));
                    let ys1 = vld1q_f64(self.ys.as_ptr().add(base + 2));
                    let ms0 = vld1q_f64(self.masses.as_ptr().add(base));
                    let ms1 = vld1q_f64(self.masses.as_ptr().add(base + 2));

                    let dx0 = vsubq_f64(xs0, vpx);
                    let dx1 = vsubq_f64(xs1, vpx);
                    let dy0 = vsubq_f64(ys0, vpy);
                    let dy1 = vsubq_f64(ys1, vpy);

                    // Exact IEEE-754 arithmetic without FMA contraction:
                    // d2 = dx*dx + dy*dy, d = sqrt(d2), mag = mass / (d*d), a = (dx/d) * mag.
                    let d2_0 = vaddq_f64(vmulq_f64(dx0, dx0), vmulq_f64(dy0, dy0));
                    let d2_1 = vaddq_f64(vmulq_f64(dx1, dx1), vmulq_f64(dy1, dy1));

                    let d0 = vsqrtq_f64(d2_0);
                    let d1 = vsqrtq_f64(d2_1);

                    any_sing = vorrq_u64(any_sing, vorrq_u64(vceqzq_f64(d0), vceqzq_f64(d1)));

                    if CHECK_COLLISION {
                        let rs0 = vld1q_f64(self.radii_sq.as_ptr().add(base));
                        let rs1 = vld1q_f64(self.radii_sq.as_ptr().add(base + 2));
                        any_hit = vorrq_u64(
                            any_hit,
                            vorrq_u64(vcleq_f64(d2_0, rs0), vcleq_f64(d2_1, rs1)),
                        );
                    }

                    let mag0 = vdivq_f64(ms0, vmulq_f64(d0, d0));
                    let mag1 = vdivq_f64(ms1, vmulq_f64(d1, d1));

                    let ax0 = vmulq_f64(vdivq_f64(dx0, d0), mag0);
                    let ax1 = vmulq_f64(vdivq_f64(dx1, d1), mag1);
                    let ay0 = vmulq_f64(vdivq_f64(dy0, d0), mag0);
                    let ay1 = vmulq_f64(vdivq_f64(dy1, d1), mag1);

                    rx = (((rx + vgetq_lane_f64::<0>(ax0)) + vgetq_lane_f64::<1>(ax0))
                        + vgetq_lane_f64::<0>(ax1))
                        + vgetq_lane_f64::<1>(ax1);
                    ry = (((ry + vgetq_lane_f64::<0>(ay0)) + vgetq_lane_f64::<1>(ay0))
                        + vgetq_lane_f64::<0>(ay1))
                        + vgetq_lane_f64::<1>(ay1);
                }
                base += 4;
            }
            if base + 2 <= len {
                unsafe {
                    let xs0 = vld1q_f64(self.xs.as_ptr().add(base));
                    let ys0 = vld1q_f64(self.ys.as_ptr().add(base));
                    let ms0 = vld1q_f64(self.masses.as_ptr().add(base));

                    let dx0 = vsubq_f64(xs0, vpx);
                    let dy0 = vsubq_f64(ys0, vpy);
                    let d2_0 = vaddq_f64(vmulq_f64(dx0, dx0), vmulq_f64(dy0, dy0));
                    let d0 = vsqrtq_f64(d2_0);

                    any_sing = vorrq_u64(any_sing, vceqzq_f64(d0));

                    if CHECK_COLLISION {
                        let rs0 = vld1q_f64(self.radii_sq.as_ptr().add(base));
                        any_hit = vorrq_u64(any_hit, vcleq_f64(d2_0, rs0));
                    }

                    let mag0 = vdivq_f64(ms0, vmulq_f64(d0, d0));
                    let ax0 = vmulq_f64(vdivq_f64(dx0, d0), mag0);
                    let ay0 = vmulq_f64(vdivq_f64(dy0, d0), mag0);

                    rx = (rx + vgetq_lane_f64::<0>(ax0)) + vgetq_lane_f64::<1>(ax0);
                    ry = (ry + vgetq_lane_f64::<0>(ay0)) + vgetq_lane_f64::<1>(ay0);
                }
                base += 2;
            }
            if unsafe { vmaxvq_u32(vreinterpretq_u32_u64(any_sing)) } != 0 {
                for i in 0..base {
                    let dx = self.xs[i] - px;
                    let dy = self.ys[i] - py;
                    if (dx * dx + dy * dy).sqrt() == 0.0 {
                        return Err(SingularFieldError { planet_index: i });
                    }
                }
            }
            if CHECK_COLLISION && unsafe { vmaxvq_u32(vreinterpretq_u32_u64(any_hit)) } != 0 {
                for i in 0..base {
                    let dx = self.xs[i] - px;
                    let dy = self.ys[i] - py;
                    if dx * dx + dy * dy <= self.radii_sq[i] {
                        collision = Some(i);
                        break;
                    }
                }
            }
        }

        #[cfg(not(target_arch = "aarch64"))]
        while base + 4 <= len {
            let mut d2 = [0.0_f64; 4];
            let mut d = [0.0_f64; 4];
            let mut ax = [0.0_f64; 4];
            let mut ay = [0.0_f64; 4];
            let xs = &self.xs[base..base + 4];
            let ys = &self.ys[base..base + 4];
            let ms = &self.masses[base..base + 4];
            for k in 0..4 {
                let dx = xs[k] - px;
                let dy = ys[k] - py;
                d2[k] = dx * dx + dy * dy;
                d[k] = d2[k].sqrt();
                let mag = ms[k] / (d[k] * d[k]);
                ax[k] = (dx / d[k]) * mag;
                ay[k] = (dy / d[k]) * mag;
            }
            if (d[0] == 0.0) | (d[1] == 0.0) | (d[2] == 0.0) | (d[3] == 0.0) {
                for k in 0..4 {
                    if d[k] == 0.0 {
                        return Err(SingularFieldError {
                            planet_index: base + k,
                        });
                    }
                }
            }
            rx = (((rx + ax[0]) + ax[1]) + ax[2]) + ax[3];
            ry = (((ry + ay[0]) + ay[1]) + ay[2]) + ay[3];
            if CHECK_COLLISION && collision.is_none() {
                let rs = &self.radii_sq[base..base + 4];
                if (d2[0] <= rs[0]) | (d2[1] <= rs[1]) | (d2[2] <= rs[2]) | (d2[3] <= rs[3]) {
                    for k in 0..4 {
                        if d2[k] <= rs[k] {
                            collision = Some(base + k);
                            break;
                        }
                    }
                }
            }
            base += 4;
        }

        while base < len {
            let dx = self.xs[base] - px;
            let dy = self.ys[base] - py;
            let d2 = dx * dx + dy * dy;
            let d = d2.sqrt();
            if d == 0.0 {
                return Err(SingularFieldError { planet_index: base });
            }
            let mag = self.masses[base] / (d * d);
            rx += (dx / d) * mag;
            ry += (dy / d) * mag;
            if CHECK_COLLISION && collision.is_none() && d2 <= self.radii_sq[base] {
                collision = Some(base);
            }
            base += 1;
        }

        Ok((Vec2::new(rx, ry), collision))
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn acceleration_sample_avx2<const CHECK_COLLISION: bool>(
        &self,
        position: Vec2,
    ) -> Result<(Vec2, Option<usize>), SingularFieldError> {
        use std::arch::x86_64::{
            _CMP_EQ_OQ, _CMP_LE_OQ, _mm_cvtsd_f64, _mm_unpackhi_pd, _mm256_add_pd,
            _mm256_castpd256_pd128, _mm256_cmp_pd, _mm256_div_pd, _mm256_extractf128_pd,
            _mm256_loadu_pd, _mm256_movemask_pd, _mm256_mul_pd, _mm256_or_pd, _mm256_set1_pd,
            _mm256_setzero_pd, _mm256_sqrt_pd, _mm256_sub_pd,
        };
        let mut rx = 0.0_f64;
        let mut ry = 0.0_f64;
        let mut collision = None;
        let px = position.x;
        let py = position.y;
        let len = self.len;
        let mut base = 0;

        let (sing_mask, hit_mask) = unsafe {
            let vpx = _mm256_set1_pd(px);
            let vpy = _mm256_set1_pd(py);
            let zero = _mm256_setzero_pd();
            let mut any_sing = zero;
            let mut any_hit = zero;
            while base + 4 <= len {
                let xs = _mm256_loadu_pd(self.xs.as_ptr().add(base));
                let ys = _mm256_loadu_pd(self.ys.as_ptr().add(base));
                let ms = _mm256_loadu_pd(self.masses.as_ptr().add(base));

                let dx = _mm256_sub_pd(xs, vpx);
                let dy = _mm256_sub_pd(ys, vpy);

                // Exact IEEE-754 arithmetic without FMA contraction:
                // d2 = dx*dx + dy*dy, d = sqrt(d2), mag = mass / (d*d), a = (dx/d) * mag.
                let d2 = _mm256_add_pd(_mm256_mul_pd(dx, dx), _mm256_mul_pd(dy, dy));
                let d = _mm256_sqrt_pd(d2);

                any_sing = _mm256_or_pd(any_sing, _mm256_cmp_pd::<_CMP_EQ_OQ>(d, zero));

                if CHECK_COLLISION {
                    let rs = _mm256_loadu_pd(self.radii_sq.as_ptr().add(base));
                    any_hit = _mm256_or_pd(any_hit, _mm256_cmp_pd::<_CMP_LE_OQ>(d2, rs));
                }

                let mag = _mm256_div_pd(ms, _mm256_mul_pd(d, d));
                let ax = _mm256_mul_pd(_mm256_div_pd(dx, d), mag);
                let ay = _mm256_mul_pd(_mm256_div_pd(dy, d), mag);

                let ax_lo = _mm256_castpd256_pd128(ax);
                let ax_hi = _mm256_extractf128_pd::<1>(ax);
                let ay_lo = _mm256_castpd256_pd128(ay);
                let ay_hi = _mm256_extractf128_pd::<1>(ay);

                rx = (((rx + _mm_cvtsd_f64(ax_lo)) + _mm_cvtsd_f64(_mm_unpackhi_pd(ax_lo, ax_lo)))
                    + _mm_cvtsd_f64(ax_hi))
                    + _mm_cvtsd_f64(_mm_unpackhi_pd(ax_hi, ax_hi));
                ry = (((ry + _mm_cvtsd_f64(ay_lo)) + _mm_cvtsd_f64(_mm_unpackhi_pd(ay_lo, ay_lo)))
                    + _mm_cvtsd_f64(ay_hi))
                    + _mm_cvtsd_f64(_mm_unpackhi_pd(ay_hi, ay_hi));
                base += 4;
            }
            (_mm256_movemask_pd(any_sing), _mm256_movemask_pd(any_hit))
        };

        if sing_mask != 0 {
            for i in 0..base {
                let dx = self.xs[i] - px;
                let dy = self.ys[i] - py;
                if (dx * dx + dy * dy).sqrt() == 0.0 {
                    return Err(SingularFieldError { planet_index: i });
                }
            }
        }
        if CHECK_COLLISION && hit_mask != 0 {
            for i in 0..base {
                let dx = self.xs[i] - px;
                let dy = self.ys[i] - py;
                if dx * dx + dy * dy <= self.radii_sq[i] {
                    collision = Some(i);
                    break;
                }
            }
        }

        while base < len {
            let dx = self.xs[base] - px;
            let dy = self.ys[base] - py;
            let d2 = dx * dx + dy * dy;
            let d = d2.sqrt();
            if d == 0.0 {
                return Err(SingularFieldError { planet_index: base });
            }
            let mag = self.masses[base] / (d * d);
            rx += (dx / d) * mag;
            ry += (dy / d) * mag;
            if CHECK_COLLISION && collision.is_none() && d2 <= self.radii_sq[base] {
                collision = Some(base);
            }
            base += 1;
        }

        Ok((Vec2::new(rx, ry), collision))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SingularFieldError {
    pub planet_index: usize,
}

impl std::fmt::Display for SingularFieldError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "field is singular at planet {} center",
            self.planet_index
        )
    }
}

impl std::error::Error for SingularFieldError {}

impl PlanetMap {
    pub fn acceleration(&self, position: Vec2) -> Result<Vec2, SingularFieldError> {
        self.acceleration_sample::<false>(position).map(|(a, _)| a)
    }

    /// Evaluate the field and optionally find the first planet containing the position.
    /// Keep evaluating the full field after finding a collision to preserve singularity errors.
    pub(crate) fn acceleration_sample<const CHECK_COLLISION: bool>(
        &self,
        position: Vec2,
    ) -> Result<(Vec2, Option<usize>), SingularFieldError> {
        let mut result = Vec2::default();
        let mut collision = None;
        for (planet_index, planet) in self.planets.iter().enumerate() {
            let dx = planet.x - position.x;
            let dy = planet.y - position.y;
            let distance_squared = dx * dx + dy * dy;
            let distance = distance_squared.sqrt();
            if distance == 0.0 {
                return Err(SingularFieldError { planet_index });
            }
            // Keep NewtonWars' arithmetic order: normalize the direction, then
            // multiply by mass / distance². Long close approaches amplify tiny
            // floating-point differences into different collision outcomes.
            let magnitude = planet.mass / (distance * distance);
            result.x += (dx / distance) * magnitude;
            result.y += (dy / distance) * magnitude;
            if CHECK_COLLISION
                && collision.is_none()
                && distance_squared <= planet.radius * planet.radius
            {
                collision = Some(planet_index);
            }
        }
        Ok((result, collision))
    }

    pub(crate) fn paired_acceleration_sample<const CHECK_COLLISION: bool>(
        &self,
        position: Vec2,
    ) -> Result<(Vec2, Option<usize>), SingularFieldError> {
        let mut result = Vec2::default();
        let mut collision = None;
        // Independent square roots and divisions can overlap across planets. Accumulate
        // in server order. Long close approaches amplify tiny rounding differences,
        // so normalize the direction before multiplying by mass / distance squared.
        let contribution = |planet: &Planet| {
            let dx = planet.x - position.x;
            let dy = planet.y - position.y;
            let distance_squared = dx * dx + dy * dy;
            let distance = distance_squared.sqrt();
            let magnitude = planet.mass / (distance * distance);
            let acceleration = Vec2::new((dx / distance) * magnitude, (dy / distance) * magnitude);
            (
                acceleration,
                distance == 0.0,
                CHECK_COLLISION && distance_squared <= planet.radius * planet.radius,
            )
        };
        let mut index = 0;
        let mut add = |(a, singular, hit): (Vec2, bool, bool)| {
            if singular {
                return Err(SingularFieldError {
                    planet_index: index,
                });
            }
            result.x += a.x;
            result.y += a.y;
            if hit && collision.is_none() {
                collision = Some(index);
            }
            index += 1;
            Ok(())
        };
        let (groups, rest) = self.planets.as_chunks::<2>();
        for group in groups {
            for term in group.each_ref().map(contribution) {
                add(term)?;
            }
        }
        for planet in rest {
            add(contribution(planet))?;
        }
        Ok((result, collision))
    }

    /// Spatial Jacobian of acceleration: row is output component, column is position axis.
    pub fn acceleration_jacobian(&self, position: Vec2) -> Result<Matrix2, SingularFieldError> {
        let mut result = Matrix2::default();
        for (planet_index, planet) in self.planets.iter().enumerate() {
            let dx = planet.x - position.x;
            let dy = planet.y - position.y;
            let distance_squared = dx * dx + dy * dy;
            if distance_squared == 0.0 {
                return Err(SingularFieldError { planet_index });
            }
            let inverse_r3 = 1.0 / (distance_squared * distance_squared.sqrt());
            let inverse_r5 = inverse_r3 / distance_squared;
            let mass = planet.mass;
            result.xx += mass * (-inverse_r3 + 3.0 * dx * dx * inverse_r5);
            result.xy += mass * (3.0 * dx * dy * inverse_r5);
            result.yx += mass * (3.0 * dy * dx * inverse_r5);
            result.yy += mass * (-inverse_r3 + 3.0 * dy * dy * inverse_r5);
        }
        Ok(result)
    }

    /// Second spatial derivative of acceleration, indexed as [component][axis][axis].
    pub fn acceleration_hessian(&self, position: Vec2) -> Result<Tensor2, SingularFieldError> {
        let mut result = Tensor2 {
            values: [[[0.0; 2]; 2]; 2],
        };
        for (planet_index, planet) in self.planets.iter().enumerate() {
            let d = [planet.x - position.x, planet.y - position.y];
            let distance_squared = d[0] * d[0] + d[1] * d[1];
            if distance_squared == 0.0 {
                return Err(SingularFieldError { planet_index });
            }
            let inverse_r5 = 1.0 / (distance_squared * distance_squared.sqrt() * distance_squared);
            for component in 0..2 {
                for first_axis in 0..2 {
                    for second_axis in 0..2 {
                        let delta_if = f64::from(component == first_axis);
                        let delta_is = f64::from(component == second_axis);
                        let delta_fs = f64::from(first_axis == second_axis);
                        let derivative = planet.mass
                            * (-3.0 * delta_if * d[second_axis]
                                - 3.0 * delta_is * d[first_axis]
                                - 3.0 * d[component] * delta_fs
                                + 15.0 * d[component] * d[first_axis] * d[second_axis]
                                    / distance_squared);
                        result.values[component][first_axis][second_axis] +=
                            derivative * inverse_r5;
                    }
                }
            }
        }
        Ok(result)
    }

    /// Jacobian of acceleration with respect to `[center_x, center_y, mass]` per planet.
    pub fn acceleration_parameter_jacobian(
        &self,
        position: Vec2,
    ) -> Result<DMatrix<f64>, SingularFieldError> {
        let mut result = DMatrix::zeros(2, self.planets.len() * 3);
        for (planet_index, planet) in self.planets.iter().enumerate() {
            let dx = planet.x - position.x;
            let dy = planet.y - position.y;
            let distance_squared = dx * dx + dy * dy;
            if distance_squared == 0.0 {
                return Err(SingularFieldError { planet_index });
            }
            let inverse_r3 = 1.0 / (distance_squared * distance_squared.sqrt());
            let inverse_r5 = inverse_r3 / distance_squared;
            let column = planet_index * 3;
            result[(0, column)] = planet.mass * (inverse_r3 - 3.0 * dx * dx * inverse_r5);
            result[(1, column)] = -3.0 * planet.mass * dx * dy * inverse_r5;
            result[(0, column + 1)] = -3.0 * planet.mass * dx * dy * inverse_r5;
            result[(1, column + 1)] = planet.mass * (inverse_r3 - 3.0 * dy * dy * inverse_r5);
            result[(0, column + 2)] = dx * inverse_r3;
            result[(1, column + 2)] = dy * inverse_r3;
        }
        Ok(result)
    }

    /// Propagate covariance in `[center_x, center_y, mass]` map order into field covariance.
    pub fn acceleration_covariance(
        &self,
        position: Vec2,
        parameter_covariance: &DMatrix<f64>,
    ) -> Result<Matrix2, String> {
        let jacobian = self
            .acceleration_parameter_jacobian(position)
            .map_err(|error| error.to_string())?;
        if parameter_covariance.nrows() != jacobian.ncols()
            || parameter_covariance.ncols() != jacobian.ncols()
        {
            return Err("parameter covariance shape does not match planet map".to_owned());
        }
        let covariance = &jacobian * parameter_covariance * jacobian.transpose();
        Ok(Matrix2 {
            xx: covariance[(0, 0)],
            xy: covariance[(0, 1)],
            yx: covariance[(1, 0)],
            yy: covariance[(1, 1)],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combined_field_reports_first_contact_and_checks_the_full_field() {
        let map = PlanetMap {
            planets: vec![planet(0.0, 0.0, 3.0, 4.0), planet(2.0, 0.0, 3.0, 1.0)],
        };
        assert_eq!(
            map.acceleration_sample::<true>(Vec2::new(1.0, 0.0)),
            Ok((Vec2::new(-3.0, 0.0), Some(0))),
        );
        assert_eq!(
            map.acceleration_sample::<true>(Vec2::new(2.0, 0.0)),
            Err(SingularFieldError { planet_index: 1 }),
        );
    }

    #[test]
    fn paired_gravity_matches_server_order_including_contacts_and_singularities() {
        let mut map = PlanetMap { planets: vec![] };
        for n in 0..=32 {
            let soa = GravitySoa::from_planets(&map.planets).unwrap();
            let bits = |(a, hit): (Vec2, Option<usize>)| (a.x.to_bits(), a.y.to_bits(), hit);
            for p in (0..100)
                .map(|k| Vec2::new(0.13 * k as f64, 3.9))
                .chain(map.planets.iter().map(|p| Vec2::new(p.x, p.y)))
            {
                let expected = map.acceleration_sample::<true>(p).map(bits);
                assert_eq!(
                    expected,
                    map.paired_acceleration_sample::<true>(p).map(bits)
                );
                assert_eq!(expected, soa.acceleration_sample::<true>(p).map(bits));
                assert_eq!(
                    map.acceleration_sample::<false>(p).map(bits),
                    soa.acceleration_sample::<false>(p).map(bits),
                );
            }
            map.planets
                .push(planet((n % 11) as f64, n as f64 * 0.3, 2.0, 1.7 * n as f64));
        }
    }

    #[test]
    #[ignore]
    fn bench_gravity_24_planets() {
        let map = PlanetMap {
            planets: (0..24)
                .map(|i| {
                    planet(
                        120.0 + (i % 6) as f64 * 260.0,
                        140.0 + (i / 6) as f64 * 220.0,
                        25.0 + (i % 5) as f64 * 5.0,
                        1500.0 + i as f64 * 310.0,
                    )
                })
                .collect(),
        };
        let soa = GravitySoa::from_planets(&map.planets).unwrap();
        let positions: Vec<Vec2> = (0..1024)
            .map(|k| Vec2::new(50.0 + (k as f64) * 1.7, 50.0 + ((k * 37) % 900) as f64))
            .collect();
        let iters = 2000;
        let run = |name: &str, f: &dyn Fn(Vec2) -> (Vec2, Option<usize>)| {
            let t0 = std::time::Instant::now();
            let mut acc = 0.0_f64;
            for _ in 0..iters {
                for &p in &positions {
                    let (a, hit) = f(p);
                    acc += a.x + a.y + hit.map_or(0.0, |h| h as f64);
                }
            }
            let dt = t0.elapsed();
            let ns_per_call = dt.as_nanos() as f64 / (iters * positions.len()) as f64;
            println!("{name}: {ns_per_call:.2} ns/call (total {dt:?}, sink={acc:.6})");
            ns_per_call
        };
        let t_scalar = run("scalar acceleration_sample<true>", &|p| {
            map.acceleration_sample::<true>(p).unwrap()
        });
        let t_paired = run("paired_acceleration_sample<true>", &|p| {
            map.paired_acceleration_sample::<true>(p).unwrap()
        });
        let t_soa = run("soa 4-wide acceleration_sample<true>", &|p| {
            soa.acceleration_sample::<true>(p).unwrap()
        });
        println!(
            "Independent speedup vs scalar: {:.2}x | vs paired: {:.2}x",
            t_scalar / t_soa,
            t_paired / t_soa
        );

        // Dependent Verlet-like loop (next position depends on previous acceleration).
        let run_dep = |name: &str, f: &dyn Fn(Vec2) -> (Vec2, Option<usize>)| {
            let t0 = std::time::Instant::now();
            let mut p = Vec2::new(100.0, 100.0);
            let mut v = Vec2::new(8.0, 3.0);
            let mut hits = 0usize;
            let steps = 500_000;
            for _ in 0..steps {
                let (a, hit) = f(p);
                v.x += a.x * 0.04;
                v.y += a.y * 0.04;
                p.x += v.x * 0.04;
                p.y += v.y * 0.04;
                if p.x > 1800.0 || p.x < 0.0 {
                    p.x = 100.0;
                    v.x = 8.0;
                }
                if p.y > 1000.0 || p.y < 0.0 {
                    p.y = 100.0;
                    v.y = 3.0;
                }
                if hit.is_some() {
                    hits += 1;
                }
            }
            let dt = t0.elapsed();
            let ns_per_call = dt.as_nanos() as f64 / steps as f64;
            println!(
                "DEP {name}: {ns_per_call:.2} ns/call (total {dt:?}, p=({:.3},{:.3}) hits={hits})",
                p.x, p.y
            );
            ns_per_call
        };
        let d_scalar = run_dep("scalar", &|p| map.acceleration_sample::<true>(p).unwrap());
        let d_paired = run_dep("paired", &|p| {
            map.paired_acceleration_sample::<true>(p).unwrap()
        });
        let d_soa = run_dep("soa 4-wide", &|p| {
            soa.acceleration_sample::<true>(p).unwrap()
        });
        println!(
            "Dependent speedup vs scalar: {:.2}x | vs paired: {:.2}x",
            d_scalar / d_soa,
            d_paired / d_soa
        );
    }

    fn planet(x: f64, y: f64, radius: f64, mass: f64) -> Planet {
        Planet { x, y, radius, mass }
    }

    #[test]
    fn acceleration_and_spatial_derivatives_match_point_source_law() {
        let map = PlanetMap {
            planets: vec![planet(0.0, 0.0, 1.0, 8.0)],
        };
        let position = Vec2::new(2.0, 0.0);
        let acceleration = map.acceleration(position).unwrap();
        let jacobian = map.acceleration_jacobian(position).unwrap();

        assert!((acceleration.x + 2.0).abs() < 1e-12);
        assert!(acceleration.y.abs() < 1e-12);
        assert!((jacobian.xx - 2.0).abs() < 1e-12);
        assert!(jacobian.xy.abs() < 1e-12);

        let h = 1e-4;
        let x_plus = map
            .acceleration(Vec2::new(position.x + h, position.y))
            .unwrap();
        let x_minus = map
            .acceleration(Vec2::new(position.x - h, position.y))
            .unwrap();
        assert!((((x_plus.x - x_minus.x) / (2.0 * h)) - jacobian.xx).abs() < 1e-7);

        let hessian = map.acceleration_hessian(position).unwrap();
        let jac_plus = map
            .acceleration_jacobian(Vec2::new(position.x + h, position.y))
            .unwrap();
        let jac_minus = map
            .acceleration_jacobian(Vec2::new(position.x - h, position.y))
            .unwrap();
        let numeric_second = (jac_plus.xx - jac_minus.xx) / (2.0 * h);
        assert!((numeric_second - hessian.values[0][0][0]).abs() < 1e-6);
        let numeric_mixed = (jac_plus.xy - jac_minus.xy) / (2.0 * h);
        assert!((numeric_mixed - hessian.values[0][0][1]).abs() < 1e-6);
    }

    #[test]
    fn parameter_covariance_propagates_to_field_uncertainty() {
        let map = PlanetMap {
            planets: vec![planet(0.0, 0.0, 1.0, 8.0)],
        };
        let mut parameter_covariance = DMatrix::zeros(3, 3);
        parameter_covariance[(2, 2)] = 4.0;

        let covariance = map
            .acceleration_covariance(Vec2::new(2.0, 0.0), &parameter_covariance)
            .unwrap();

        assert!((covariance.xx - 0.25).abs() < 1e-12);
        assert!(covariance.xy.abs() < 1e-12);
        assert!(covariance.yy.abs() < 1e-12);
    }

    #[test]
    fn planet_parameter_jacobian_matches_finite_differences() {
        let map = PlanetMap {
            planets: vec![planet(0.0, 0.0, 1.0, 8.0)],
        };
        let position = Vec2::new(2.0, 3.0);
        let jacobian = map.acceleration_parameter_jacobian(position).unwrap();
        let h = 1e-5;

        let mut moved_center = map.clone();
        moved_center.planets[0].x += h;
        let plus = moved_center.acceleration(position).unwrap();
        moved_center.planets[0].x -= 2.0 * h;
        let minus = moved_center.acceleration(position).unwrap();
        assert!((((plus.x - minus.x) / (2.0 * h)) - jacobian[(0, 0)]).abs() < 1e-8);
        assert!((((plus.y - minus.y) / (2.0 * h)) - jacobian[(1, 0)]).abs() < 1e-8);

        let mut moved_mass = map.clone();
        moved_mass.planets[0].mass += h;
        let plus = moved_mass.acceleration(position).unwrap();
        moved_mass.planets[0].mass -= 2.0 * h;
        let minus = moved_mass.acceleration(position).unwrap();
        assert!((((plus.x - minus.x) / (2.0 * h)) - jacobian[(0, 2)]).abs() < 1e-8);
        assert!((((plus.y - minus.y) / (2.0 * h)) - jacobian[(1, 2)]).abs() < 1e-8);
    }

    #[test]
    fn acceleration_uses_newtonwars_normalized_direction_order() {
        let map = PlanetMap {
            planets: vec![
                planet(983.183926, 847.778123, 27.0, 1879.638293),
                planet(517.832951, 671.921335, 36.0, 4767.032950),
            ],
        };
        let position = Vec2::new(834.3642578125, 952.4937133789062);
        let mut expected = Vec2::default();
        for source in &map.planets {
            let dx = source.x - position.x;
            let dy = source.y - position.y;
            let distance = (dx * dx + dy * dy).sqrt();
            let magnitude = source.mass / (distance * distance);
            expected.x += (dx / distance) * magnitude;
            expected.y += (dy / distance) * magnitude;
        }

        let actual = map.acceleration(position).unwrap();
        assert_eq!(actual, expected);
    }
}
