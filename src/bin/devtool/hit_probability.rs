//! Hit probability of a recorded candidate integrated over map uncertainty (D7, P5): the fraction
//! of joint samples in which the exact simulation hits the intended victim (frozen roster).
//!
//! A joint sample combines
//! - a Laplace sample of the planets in `[x, y, radius]` (mass `0.1 r^3`), so the field and the
//!   collision disk move together; only planets within `NEAR` of the nominal path are moved,
//!   radii are clamped to the generator's 20-40;
//! - a model-error acceleration along the path for planets not found yet: per axis a unit
//!   Matern-3/2 process in the nominal path's arc length, times a local sd (the estimator's
//!   `Noise::shape`, the fog's root mean square unseen pull per axis, or the magnitude of the
//!   residual correction itself), applied per tick.
//!
//! Every candidate of a menu sees the same standard normal draws (common random numbers), so
//! their estimates differ by the candidates, not by the draws. The residual correction (the
//! process's posterior mean) stays in the field of every sample.
use einsteinbot::estimator::{BeliefUncertainty, Fog, Identifiability, ResidualCorrection};
use einsteinbot::map::{PlanetMap, Vec2};
use einsteinbot::protocol::{Planet, Point};
use einsteinbot::simulation::{Termination, WorldParameters};
use nalgebra::DMatrix;

/// Planets whose surface is farther than this from the nominal path keep their mean.
pub(super) const NEAR: f64 = 300.0;
const RADIUS_RANGE: (f64, f64) = (20.0, 40.0);
const MASS_PER_RADIUS_CUBED: f64 = 0.1;

/// Where the unseen process takes its local sd from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Source {
    /// The estimator's model-error process (`Noise::shape`): sd per axis and length.
    Shape,
    /// The fog's root mean square unseen pull divided by `sqrt(2)` per axis, with the shape's
    /// length.
    Fog,
    /// The residual correction's magnitude divided by `sqrt(2)` per axis, with the shape's
    /// length: the correction is extrapolated off the observed paths by a heuristic, so its
    /// error is taken to scale with its size (zero without a correction).
    Correction,
}

#[derive(Clone, Debug)]
pub(super) struct Config {
    pub name: String,
    /// Multiplies the Laplace covariance (its sd by the square root); 0 switches it off.
    pub sigma: f64,
    /// Multiplies the unseen process sd; 0 switches it off.
    pub unseen: f64,
    pub source: Source,
}

impl Config {
    /// `NAME=SIGMA,UNSEEN[,shape|fog|correction]`.
    pub fn parse(spec: &str) -> Result<Self, String> {
        let bad =
            || format!("bad config {spec:?}: expected NAME=SIGMA,UNSEEN[,shape|fog|correction]");
        let (name, rest) = spec.split_once('=').ok_or_else(bad)?;
        let mut parts = rest.split(',');
        let mut number = || -> Result<f64, String> {
            parts
                .next()
                .and_then(|x| x.parse::<f64>().ok())
                .filter(|x| x.is_finite() && *x >= 0.0)
                .ok_or_else(bad)
        };
        let (sigma, unseen) = (number()?, number()?);
        let source = match parts.next() {
            None | Some("shape") => Source::Shape,
            Some("fog") => Source::Fog,
            Some("correction") => Source::Correction,
            Some(_) => return Err(bad()),
        };
        if parts.next().is_some() || name.is_empty() {
            return Err(bad());
        }
        Ok(Self {
            name: name.to_owned(),
            sigma,
            unseen,
            source,
        })
    }
}

/// Deterministic splitmix64 stream with Box-Muller normals (same draws on every machine).
pub(super) struct Normals {
    state: u64,
    spare: Option<f64>,
}

impl Normals {
    pub fn new(seed: u64) -> Self {
        Self {
            state: seed,
            spare: None,
        }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn next(&mut self) -> f64 {
        if let Some(spare) = self.spare.take() {
            return spare;
        }
        // (0, 1]: never ln(0).
        let u = ((self.next_u64() >> 11) as f64 + 1.0) / (1u64 << 53) as f64;
        let v = (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
        let r = (-2.0 * u.ln()).sqrt();
        let angle = std::f64::consts::TAU * v;
        self.spare = Some(r * angle.sin());
        r * angle.cos()
    }
}

/// The standard normal draws of one menu: per sample, `3 K` planet draws and four per tick for
/// the two axes of the process (state `[f, f']`).
pub(super) struct Draws {
    pub planets: Vec<Vec<f64>>,
    pub process: Vec<Vec<f64>>,
}

impl Draws {
    pub fn new(seed: u64, samples: usize, planets: usize, ticks: usize) -> Self {
        let mut planet_draws = Vec::with_capacity(samples);
        let mut process = Vec::with_capacity(samples);
        for j in 0..samples {
            let mut normals = Normals::new(seed ^ (j as u64).wrapping_mul(0xd1b5_4a32_d192_ed03));
            planet_draws.push((0..3 * planets).map(|_| normals.next()).collect());
            process.push((0..4 * (ticks + 1)).map(|_| normals.next()).collect());
        }
        Self {
            planets: planet_draws,
            process,
        }
    }
}

/// Unit-variance Matern-3/2 process with length `length` at arc positions spaced `steps`
/// (state-space form, exact for any spacing); `draws` holds two normals per position.
pub(super) fn matern32(steps: &[f64], length: f64, draws: &[f64]) -> Vec<f64> {
    let lambda = 3f64.sqrt() / length;
    let p_inf = [1.0, lambda * lambda];
    let mut state = [draws[0], lambda * draws[1]];
    let mut out = Vec::with_capacity(steps.len() + 1);
    out.push(state[0]);
    for (i, &delta) in steps.iter().enumerate() {
        let e = (-lambda * delta).exp();
        let a = [
            [e * (1.0 + lambda * delta), e * delta],
            [-e * lambda * lambda * delta, e * (1.0 - lambda * delta)],
        ];
        // Q = P_inf - A P_inf A^T
        let q00 = p_inf[0] - (a[0][0] * a[0][0] * p_inf[0] + a[0][1] * a[0][1] * p_inf[1]);
        let q01 = -(a[0][0] * a[1][0] * p_inf[0] + a[0][1] * a[1][1] * p_inf[1]);
        let q11 = p_inf[1] - (a[1][0] * a[1][0] * p_inf[0] + a[1][1] * a[1][1] * p_inf[1]);
        let l00 = q00.max(0.0).sqrt();
        let l10 = if l00 > 0.0 { q01 / l00 } else { 0.0 };
        let l11 = (q11 - l10 * l10).max(0.0).sqrt();
        let (w0, w1) = (draws[2 * i + 2], draws[2 * i + 3]);
        state = [
            a[0][0] * state[0] + a[0][1] * state[1] + l00 * w0,
            a[1][0] * state[0] + a[1][1] * state[1] + l10 * w0 + l11 * w1,
        ];
        out.push(state[0]);
    }
    out
}

/// Everything about one recorded decision the samples need.
pub(super) struct Menu<'a> {
    pub map: &'a PlanetMap,
    pub correction: Option<&'a ResidualCorrection>,
    /// Lower Cholesky factor of the `[x, y, radius]` covariance (`None`: no planets).
    pub factor: Option<DMatrix<f64>>,
    pub identifiability: &'a [Identifiability],
    pub uncertainty: &'a BeliefUncertainty,
    pub fog: Option<&'a Fog>,
    pub own: u32,
    pub launch: Vec2,
    pub players: &'a [(u32, Vec2)],
    pub max_samples: usize,
    pub draws: &'a Draws,
}

/// One candidate's hit counts after the first 16, 32, ... samples, per config.
#[derive(serde::Serialize)]
pub(super) struct Estimate {
    pub counts: Vec<usize>,
    pub samples: Vec<usize>,
}

/// Why a candidate has no estimate.
#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Unavailable {
    NominalPath,
    NoFog,
}

pub(super) struct Candidate {
    pub velocity: f64,
    pub angle: f64,
    pub victim: u32,
}

/// Cholesky factor of `covariance` (`None` when it is not positive definite).
pub(super) fn factor(covariance: &DMatrix<f64>) -> Option<DMatrix<f64>> {
    covariance.clone().cholesky().map(|c| c.l())
}

/// Planets whose surface comes within `NEAR` of the polyline `points`.
fn near_planets(planets: &[Planet], points: &[Vec2]) -> Vec<usize> {
    (0..planets.len())
        .filter(|&i| {
            let planet = &planets[i];
            points.windows(2).any(|pair| {
                let delta = Vec2::new(pair[1].x - pair[0].x, pair[1].y - pair[0].y);
                let offset = Vec2::new(planet.x - pair[0].x, planet.y - pair[0].y);
                let length2 = delta.norm_squared();
                let fraction = if length2 > 0.0 {
                    ((offset.x * delta.x + offset.y * delta.y) / length2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                (offset.x - fraction * delta.x).hypot(offset.y - fraction * delta.y) - planet.radius
                    <= NEAR
            }) || points.len() == 1
        })
        .collect()
}

pub(super) struct Sampled {
    pub estimates: Vec<Result<Estimate, Unavailable>>,
    /// A moved planet sits at a bound (the Gaussian does not hold there).
    pub near_at_bound: bool,
    pub near_planets: usize,
    pub nominal_hit: bool,
}

/// Sample `candidate` under every config. `checkpoints` are the sample counts reported.
pub(super) fn sample(
    menu: &Menu,
    candidate: &Candidate,
    configs: &[Config],
    checkpoints: &[usize],
) -> Result<Sampled, Unavailable> {
    let ticks = menu.max_samples;
    let none = vec![Vec2::default(); ticks + 1];
    let nominal = fly(menu, menu.map, candidate, &none).ok_or(Unavailable::NominalPath)?;
    let nominal_hit = nominal.1 == Termination::PlayerCollision(candidate.victim);
    let points: Vec<Vec2> = nominal
        .0
        .iter()
        .map(|p| Vec2::new(f64::from(p.x), f64::from(p.y)))
        .collect();
    let near = near_planets(&menu.map.planets, &points);
    let near_at_bound = near
        .iter()
        .any(|&i| menu.identifiability.get(i) == Some(&Identifiability::AtBound));
    // Arc steps and local process shape along the nominal path, held at the last value beyond it.
    let mut steps: Vec<f64> = points
        .windows(2)
        .map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y))
        .collect();
    let last_step = steps.last().copied().unwrap_or(1.0);
    steps.resize(ticks, last_step);
    let shapes: Vec<(f64, f64)> = points
        .iter()
        .map(|&p| menu.uncertainty.model_error_shape(p))
        .collect();
    let mut lengths: Vec<f64> = shapes.iter().map(|s| s.1).collect();
    lengths.sort_by(f64::total_cmp);
    let length = lengths[lengths.len() / 2];
    let mut estimates = Vec::with_capacity(configs.len());
    for config in configs {
        let mut sds: Vec<f64> = match (config.unseen > 0.0, config.source, menu.fog) {
            (false, _, _) => vec![0.0; points.len()],
            (true, Source::Shape, _) => shapes.iter().map(|s| s.0).collect(),
            (true, Source::Fog, Some(fog)) => points
                .iter()
                .map(|&p| fog.pull_at(p) / 2f64.sqrt())
                .collect(),
            (true, Source::Correction, _) => points
                .iter()
                .map(|&p| {
                    menu.correction
                        .map_or(0.0, |c| c.at(p).norm_squared().sqrt() / 2f64.sqrt())
                })
                .collect(),
            (true, Source::Fog, None) => {
                estimates.push(Err(Unavailable::NoFog));
                continue;
            }
        };
        let last_sd = *sds.last().unwrap_or(&0.0);
        sds.resize(ticks + 1, last_sd);
        let samples = *checkpoints.last().unwrap_or(&0);
        let mut counts = Vec::with_capacity(checkpoints.len());
        let mut hits = 0;
        let mut map = menu.map.clone();
        let mut extra = vec![Vec2::default(); ticks + 1];
        for j in 0..samples {
            if config.sigma > 0.0
                && let Some(factor) = &menu.factor
            {
                let z = &menu.draws.planets[j];
                let scale = config.sigma.sqrt();
                for &i in &near {
                    let mut theta = [0.0; 3];
                    for (p, value) in theta.iter_mut().enumerate() {
                        let row = 3 * i + p;
                        *value = scale * (0..=row).map(|c| factor[(row, c)] * z[c]).sum::<f64>();
                    }
                    let mean = &menu.map.planets[i];
                    let radius = (mean.radius + theta[2]).clamp(RADIUS_RANGE.0, RADIUS_RANGE.1);
                    map.planets[i] = Planet {
                        x: mean.x + theta[0],
                        y: mean.y + theta[1],
                        radius,
                        mass: MASS_PER_RADIUS_CUBED * radius.powi(3),
                    };
                }
            }
            if config.unseen > 0.0 {
                let draws = &menu.draws.process[j];
                let half = 2 * (ticks + 1);
                let gx = matern32(&steps, length, &draws[..half]);
                let gy = matern32(&steps, length, &draws[half..]);
                for t in 0..=ticks {
                    let sd = config.unseen * sds[t];
                    extra[t] = Vec2::new(sd * gx[t], sd * gy[t]);
                }
            }
            let hit = fly(menu, &map, candidate, &extra)
                .is_some_and(|(_, end)| end == Termination::PlayerCollision(candidate.victim));
            hits += usize::from(hit);
            if checkpoints.contains(&(j + 1)) {
                counts.push(hits);
            }
        }
        estimates.push(Ok(Estimate {
            counts,
            samples: checkpoints.to_vec(),
        }));
    }
    Ok(Sampled {
        estimates,
        near_at_bound,
        near_planets: near.len(),
        nominal_hit,
    })
}

/// The planets' field at `position`, in NewtonWars' arithmetic order, and the first planet
/// containing it (`map::PlanetMap::acceleration_sample`).
fn field(map: &PlanetMap, position: Vec2) -> Option<(Vec2, Option<usize>)> {
    let mut result = Vec2::default();
    let mut collision = None;
    for (index, planet) in map.planets.iter().enumerate() {
        let dx = planet.x - position.x;
        let dy = planet.y - position.y;
        let distance_squared = dx * dx + dy * dy;
        let distance = distance_squared.sqrt();
        if distance == 0.0 {
            return None;
        }
        let magnitude = planet.mass / (distance * distance);
        result.x += (dx / distance) * magnitude;
        result.y += (dy / distance) * magnitude;
        if collision.is_none() && distance_squared <= planet.radius * planet.radius {
            collision = Some(index);
        }
    }
    Some((result, collision))
}

/// `simulation::simulate_corrected_targeting_shot` with `extra[t]` added to the field during
/// tick `t` (the launch acceleration takes `extra[0]`). `None` on a singular field.
pub(super) fn fly(
    menu: &Menu,
    map: &PlanetMap,
    candidate: &Candidate,
    extra: &[Vec2],
) -> Option<(Vec<Point>, Termination)> {
    let world = WorldParameters::default();
    let total = |position: Vec2, tick: usize| {
        let (mut a, collision) = field(map, position)?;
        if let Some(correction) = menu.correction {
            let c = correction.at(position);
            a.x += c.x;
            a.y += c.y;
        }
        let e = extra[tick.min(extra.len() - 1)];
        a.x += e.x;
        a.y += e.y;
        Some((a, collision))
    };
    let angle = candidate.angle.to_radians();
    let mut position = Vec2::new(
        f64::from(menu.launch.x as f32),
        f64::from(menu.launch.y as f32),
    );
    let mut velocity = Vec2::new(
        candidate.velocity * angle.cos(),
        -candidate.velocity * angle.sin(),
    );
    let mut acceleration = total(position, 0)?.0;
    let point = |p: Vec2| Point {
        x: p.x as f32,
        y: p.y as f32,
    };
    let mut points = vec![point(position)];
    let max_samples = menu.max_samples.max(1);
    let mut left_source = false;
    let dt = 1.0 / world.substeps_per_tick as f64;
    let radius = crate::targeting::PLAYER_RADIUS;
    while points.len() < max_samples {
        let tick = points.len() - 1;
        for _ in 0..world.substeps_per_tick {
            let next = Vec2::new(
                position.x + velocity.x * dt + acceleration.x * 0.5 * dt * dt,
                position.y + velocity.y * dt + acceleration.y * 0.5 * dt * dt,
            );
            let (next_acceleration, collision) = total(next, tick)?;
            velocity.x += (acceleration.x + next_acceleration.x) * 0.5 * dt;
            velocity.y += (acceleration.y + next_acceleration.y) * 0.5 * dt;
            position = next;
            acceleration = next_acceleration;
            if let Some(index) = collision {
                points.push(point(position));
                return Some((points, Termination::PlanetCollision(index)));
            }
            for (player, at) in menu.players {
                let d2 = (position.x - at.x).powi(2) + (position.y - at.y).powi(2);
                if left_source && d2 <= radius * radius {
                    points.push(point(position));
                    return Some((points, Termination::PlayerCollision(*player)));
                }
                if *player == menu.own && d2 > (radius + 1.0).powi(2) {
                    left_source = true;
                }
            }
            if position.x < -world.margin
                || position.x > world.battlefield_width + world.margin
                || position.y < -world.margin
                || position.y > world.battlefield_height + world.margin
            {
                points.push(point(position));
                return Some((points, Termination::BattlefieldMargin));
            }
        }
        points.push(point(position));
    }
    Some((points, Termination::SampleLimit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use einsteinbot::estimator::{ResidualModel, belief_uncertainty};
    use einsteinbot::simulation::{ShotObservation, simulate_corrected_targeting_shot};

    fn planet(x: f64, y: f64, radius: f64) -> Planet {
        Planet {
            x,
            y,
            radius,
            mass: MASS_PER_RADIUS_CUBED * radius.powi(3),
        }
    }

    fn with_menu(map: &PlanetMap, samples: usize, test: impl FnOnce(&Menu)) {
        let model = ResidualModel {
            scale: 0.07,
            length: 600.0,
            white: 1e-6,
            total_planets: None,
        };
        let uncertainty = belief_uncertainty(map, &[], &[], model);
        let players = [(1, Vec2::new(300.0, 300.0)), (2, Vec2::new(520.0, 300.0))];
        let draws = Draws::new(7, samples, map.planets.len(), 180);
        let menu = Menu {
            map,
            correction: None,
            factor: uncertainty.covariance_xyr.as_ref().and_then(factor),
            identifiability: &uncertainty.identifiability,
            uncertainty: &uncertainty,
            fog: None,
            own: 1,
            launch: players[0].1,
            players: &players,
            max_samples: 180,
            draws: &draws,
        };
        test(&menu);
    }

    #[test]
    fn unperturbed_flight_matches_the_targeting_simulation() {
        let map = PlanetMap {
            planets: vec![planet(420.0, 360.0, 30.0), planet(380.0, 200.0, 25.0)],
        };
        with_menu(&map, 16, |menu| {
            for angle in [-30.0, -5.0, 0.0, 3.0, 20.0, 60.0] {
                let candidate = Candidate {
                    velocity: 6.0,
                    angle,
                    victim: 2,
                };
                let ours = fly(menu, &map, &candidate, &[Vec2::default()]).unwrap();
                let shot = ShotObservation {
                    player_id: 1,
                    angle_degrees: angle,
                    velocity: 6.0,
                    points: vec![Point { x: 300.0, y: 300.0 }],
                };
                let library = simulate_corrected_targeting_shot(
                    &map,
                    None,
                    &shot,
                    WorldParameters::default(),
                    180,
                    menu.players,
                    crate::targeting::PLAYER_RADIUS,
                )
                .unwrap();
                assert_eq!(ours.0, library.points, "angle {angle}");
                assert_eq!(ours.1, library.termination, "angle {angle}");
            }
        });
    }

    #[test]
    fn matern_process_has_unit_variance_and_its_correlation() {
        let (n, length, step) = (4000, 100.0, 25.0);
        let steps = vec![step; 8];
        let (mut var, mut lag) = (0.0, 0.0);
        for seed in 0..n {
            let mut normals = Normals::new(seed);
            let draws: Vec<f64> = (0..18).map(|_| normals.next()).collect();
            let g = matern32(&steps, length, &draws);
            var += g[8] * g[8];
            lag += g[4] * g[8];
        }
        let d = 3f64.sqrt() * 4.0 * step / length;
        let expected = (1.0 + d) * (-d).exp();
        assert!((var / n as f64 - 1.0).abs() < 0.06, "{}", var / n as f64);
        assert!(
            (lag / n as f64 - expected).abs() < 0.06,
            "{}",
            lag / n as f64
        );
    }

    #[test]
    fn samples_share_draws_and_switch_off_to_the_nominal_outcome() {
        let map = PlanetMap {
            planets: vec![planet(410.0, 330.0, 25.0)],
        };
        let configs = [
            Config::parse("nominal=0,0").unwrap(),
            Config::parse("joint=1,0.5").unwrap(),
        ];
        with_menu(&map, 64, |menu| {
            let candidate = Candidate {
                velocity: 5.0,
                angle: 0.0,
                victim: 2,
            };
            let first = sample(menu, &candidate, &configs, &[16, 64]).unwrap();
            let again = sample(menu, &candidate, &configs, &[16, 64]).unwrap();
            let counts = |s: &Sampled| -> Vec<Vec<usize>> {
                s.estimates
                    .iter()
                    .map(|e| e.as_ref().unwrap().counts.clone())
                    .collect()
            };
            let nominal = if first.nominal_hit { 64 } else { 0 };
            assert_eq!(counts(&first)[0], vec![nominal / 4, nominal]);
            assert_eq!(counts(&first), counts(&again));
            assert_eq!(first.near_planets, 1);
        });
    }

    #[test]
    fn configs_parse_scales_and_source() {
        let c = Config::parse("j=0.5,2,fog").unwrap();
        assert_eq!((c.sigma, c.unseen, c.source), (0.5, 2.0, Source::Fog));
        assert_eq!(Config::parse("s=1,0").unwrap().source, Source::Shape);
        assert_eq!(
            Config::parse("c=1,1,correction").unwrap().source,
            Source::Correction
        );
        assert!(Config::parse("bad=1").is_err());
        assert!(Config::parse("bad=-1,0").is_err());
    }
}
