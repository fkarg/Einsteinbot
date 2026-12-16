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
            let bits = |(a, hit): (Vec2, Option<usize>)| (a.x.to_bits(), a.y.to_bits(), hit);
            for p in (0..100)
                .map(|k| Vec2::new(0.13 * k as f64, 3.9))
                .chain(map.planets.iter().map(|p| Vec2::new(p.x, p.y)))
            {
                assert_eq!(
                    map.acceleration_sample::<true>(p).map(bits),
                    map.paired_acceleration_sample::<true>(p).map(bits),
                );
            }
            map.planets
                .push(planet((n % 11) as f64, n as f64 * 0.3, 2.0, 1.7 * n as f64));
        }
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
