//! Hit probability of a recorded candidate integrated over map uncertainty (D7, P5): the fraction
//! of joint samples in which the exact simulation hits the intended victim (frozen roster).
//!
//! A joint sample combines
//! - a Laplace sample of the planets in `[x, y, radius]` (mass `0.1 r^3`), so the field and the
//!   collision disk move together; only planets within `NEAR` of the nominal path are moved,
//!   radii are clamped to the generator's 20-40;
//! - a model-error acceleration along the path for planets not found yet: per axis a unit
//!   Matern-3/2 process in the nominal path's arc length, times a local sd (the estimator's
//!   `Noise::shape`, the fog's root mean square unseen pull per axis, the magnitude of the
//!   residual correction itself, or the posterior sd of the residual process, P5b), optionally
//!   with the fog's pull added in quadrature, applied per tick.
//!
//! Flights pass through the intended victim (P5b): a sample hits when it comes within the player
//! radius, which is the outcome of the flight that stops there, and its closest approach gives a
//! signed miss offset for the spread and the centring refinement (`Spread`).
//!
//! Every candidate of a menu sees the same standard normal draws (common random numbers), so
//! their estimates differ by the candidates, not by the draws. The residual correction (the
//! process's posterior mean) stays in the field of every sample.
use einsteinbot::estimator::{
    BeliefUncertainty, Fog, Identifiability, ResidualCorrection, ResidualPosterior,
};
use einsteinbot::map::{PlanetMap, Vec2};
use einsteinbot::protocol::{Planet, Point};
use einsteinbot::simulation::{Termination, WorldParameters};
use nalgebra::DMatrix;

/// Planets whose surface is farther than this from the nominal path keep their mean.
pub(super) const NEAR: f64 = 300.0;
const RADIUS_RANGE: (f64, f64) = (20.0, 40.0);
const MASS_PER_RADIUS_CUBED: f64 = 0.1;
/// Angle step (degrees) of the offset derivative; the live fractional refinement's probe.
const ANGLE_PROBE: f64 = 0.15;
/// Largest centring change (degrees), as the live fractional refinement.
const MAX_ANGLE_CHANGE: f64 = 0.55;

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
    /// The residual process's posterior sd per axis (`ResidualPosterior::sd_at`), with the
    /// shape's length.
    Posterior,
}

#[derive(Clone, Debug)]
pub(super) struct Config {
    pub name: String,
    /// Multiplies the Laplace covariance (its sd by the square root); 0 switches it off.
    pub sigma: f64,
    /// Multiplies the unseen process sd; 0 switches it off.
    pub unseen: f64,
    pub source: Source,
    /// Multiplies the fog's per-axis pull, added to the source's sd in quadrature; 0: none.
    pub fog: f64,
}

impl Config {
    /// `NAME=SIGMA,UNSEEN[,shape|fog|correction|posterior[,FOG]]`.
    pub fn parse(spec: &str) -> Result<Self, String> {
        let bad = || {
            format!(
                "bad config {spec:?}: expected \
                 NAME=SIGMA,UNSEEN[,shape|fog|correction|posterior[,FOG]]"
            )
        };
        let (name, rest) = spec.split_once('=').ok_or_else(bad)?;
        let mut parts = rest.split(',');
        let number = |part: Option<&str>| -> Result<f64, String> {
            part.and_then(|x| x.parse::<f64>().ok())
                .filter(|x| x.is_finite() && *x >= 0.0)
                .ok_or_else(bad)
        };
        let (sigma, unseen) = (number(parts.next())?, number(parts.next())?);
        let source = match parts.next() {
            None | Some("shape") => Source::Shape,
            Some("fog") => Source::Fog,
            Some("correction") => Source::Correction,
            Some("posterior") => Source::Posterior,
            Some(_) => return Err(bad()),
        };
        let fog = match parts.next() {
            None => 0.0,
            part => number(part)?,
        };
        if parts.next().is_some() || name.is_empty() {
            return Err(bad());
        }
        Ok(Self {
            name: name.to_owned(),
            sigma,
            unseen,
            source,
            fog,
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
    /// The true planets (oracle replays of the nominal and refined controls only).
    pub truth: &'a PlanetMap,
    pub correction: Option<&'a ResidualCorrection>,
    pub posterior: Option<&'a ResidualPosterior>,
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
    pub spread: Spread,
}

/// The sampled miss distribution of one candidate under one config, and the angle that centres
/// it on the victim.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub(super) struct Spread {
    /// Samples that reached the nominal closest-approach tick, and the mean and sd of their
    /// position there relative to the nominal one, along and across the nominal direction.
    pub reached: usize,
    pub along_mean: f64,
    pub along_sd: f64,
    pub cross_mean: f64,
    pub cross_sd: f64,
    /// Samples that passed the victim (not stopped before their closest approach), and the mean,
    /// sd and median of their signed closest-approach offset (`Closest::offset`).
    pub passed: usize,
    pub offset_mean: f64,
    pub offset_sd: f64,
    pub offset_median: f64,
    /// The angle that moves the mean offset to zero (linearized, at most `MAX_ANGLE_CHANGE`,
    /// rounded to the wire's millidegrees; the candidate's own angle when it cannot be centred),
    /// and whether its flight hits the victim on the true and on the believed map.
    pub refined_angle: f64,
    pub refined_oracle_hit: bool,
    pub refined_nominal_hit: bool,
}

/// The closest approach of a flight to the victim after leaving the own player (substeps).
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(super) struct Closest {
    pub distance: f64,
    /// Signed: the victim's offset from the flight, positive to the left of the velocity.
    pub offset: f64,
    /// Tick during which it happened.
    pub tick: usize,
    /// The flight went on after it (false: it stopped while still approaching).
    pub passed: bool,
}

/// The candidate's nominal and true flights (config independent).
#[derive(Clone, Debug, serde::Serialize)]
pub(super) struct Reference {
    pub nominal: Closest,
    /// d offset / d angle (per degree) of the nominal flight; `None` when a probe fails.
    pub derivative: Option<f64>,
    /// The true map's flight (no correction): its closest approach, and its position at the
    /// nominal closest-approach tick relative to the nominal one, along and across.
    pub actual: Closest,
    pub actual_along: Option<f64>,
    pub actual_cross: Option<f64>,
    /// Root mean square along the nominal path of the posterior sd (norm of both axes), the
    /// prior sd (per axis) and the fog pull.
    pub posterior_sd_rms: Option<f64>,
    pub prior_sd_rms: f64,
    pub fog_pull_rms: Option<f64>,
}

/// Why a candidate has no estimate.
#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Unavailable {
    NominalPath,
    NoFog,
    NoPosterior,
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
    pub reference: Reference,
}

/// Whether `flight` hits the victim (it passes within the player radius).
fn hits(flight: &Flight) -> bool {
    flight.closest.distance <= crate::targeting::PLAYER_RADIUS
}

fn rms(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, n) = values.fold((0.0, 0usize), |(s, n), v| (s + v * v, n + 1));
    if n == 0 { 0.0 } else { (sum / n as f64).sqrt() }
}

/// Mean and sd (population) of `values` (zeros when empty).
fn moments(values: &[f64]) -> (f64, f64) {
    if values.is_empty() {
        return (0.0, 0.0);
    }
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let variance = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n;
    (mean, variance.sqrt())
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
    let nominal = fly(menu, menu.map, menu.correction, candidate, &none, true)
        .ok_or(Unavailable::NominalPath)?;
    let nominal_hit = hits(&nominal);
    // The path the perturbations follow ends at the victim (as in P5): what lies beyond cannot
    // change a hit, and it would change the moved planets and the process length.
    let stopping = fly(menu, menu.map, menu.correction, candidate, &none, false)
        .ok_or(Unavailable::NominalPath)?;
    let points: Vec<Vec2> = stopping
        .points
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

    // The nominal closest-approach tick and the along/across frame there.
    let t_star = nominal.closest.tick.min(points.len() - 1);
    let direction = {
        let (a, b) = if t_star + 1 < points.len() {
            (points[t_star], points[t_star + 1])
        } else if t_star > 0 {
            (points[t_star - 1], points[t_star])
        } else {
            (points[0], points[0])
        };
        let d = Vec2::new(b.x - a.x, b.y - a.y);
        let norm = d.norm_squared().sqrt();
        if norm > 0.0 {
            Vec2::new(d.x / norm, d.y / norm)
        } else {
            Vec2::new(1.0, 0.0)
        }
    };
    let frame = |p: &Point| {
        let d = Vec2::new(
            f64::from(p.x) - points[t_star].x,
            f64::from(p.y) - points[t_star].y,
        );
        (
            d.x * direction.x + d.y * direction.y,
            direction.x * d.y - direction.y * d.x,
        )
    };
    let at_angle = |angle: f64| Candidate {
        velocity: candidate.velocity,
        angle,
        victim: candidate.victim,
    };
    let probe = |delta: f64| {
        fly(
            menu,
            menu.map,
            menu.correction,
            &at_angle(candidate.angle + delta),
            &none,
            true,
        )
        .filter(|f| f.closest.distance.is_finite())
        .map(|f| f.closest.offset)
    };
    let derivative = match (probe(ANGLE_PROBE), probe(-ANGLE_PROBE)) {
        (Some(a), Some(b)) => Some((a - b) / (2.0 * ANGLE_PROBE)),
        _ => None,
    };
    let actual =
        fly(menu, menu.truth, None, candidate, &none, true).ok_or(Unavailable::NominalPath)?;
    let actual_frame = actual.points.get(t_star).map(frame);
    let reference = Reference {
        nominal: nominal.closest,
        derivative,
        actual: actual.closest,
        actual_along: actual_frame.map(|f| f.0),
        actual_cross: actual_frame.map(|f| f.1),
        posterior_sd_rms: menu.posterior.map(|posterior| {
            rms(points
                .iter()
                .map(|&p| posterior.sd_at(p).norm_squared().sqrt()))
        }),
        prior_sd_rms: rms(shapes.iter().map(|s| s.0)),
        fog_pull_rms: menu
            .fog
            .map(|fog| rms(points.iter().map(|&p| fog.pull_at(p)))),
    };

    let mut estimates = Vec::with_capacity(configs.len());
    for config in configs {
        let source: Option<Vec<Vec2>> = match (config.unseen > 0.0, config.source) {
            (false, _) => Some(vec![Vec2::default(); points.len()]),
            (true, Source::Shape) => Some(shapes.iter().map(|s| Vec2::new(s.0, s.0)).collect()),
            (true, Source::Fog) => menu.fog.map(|fog| {
                points
                    .iter()
                    .map(|&p| {
                        let sd = fog.pull_at(p) / 2f64.sqrt();
                        Vec2::new(sd, sd)
                    })
                    .collect()
            }),
            (true, Source::Correction) => Some(
                points
                    .iter()
                    .map(|&p| {
                        let sd = menu
                            .correction
                            .map_or(0.0, |c| c.at(p).norm_squared().sqrt() / 2f64.sqrt());
                        Vec2::new(sd, sd)
                    })
                    .collect(),
            ),
            (true, Source::Posterior) => menu
                .posterior
                .map(|posterior| points.iter().map(|&p| posterior.sd_at(p)).collect()),
        };
        let Some(source) = source else {
            estimates.push(Err(if config.source == Source::Posterior {
                Unavailable::NoPosterior
            } else {
                Unavailable::NoFog
            }));
            continue;
        };
        let fog_sd: Vec<f64> = match (config.fog > 0.0, menu.fog) {
            (false, _) => vec![0.0; points.len()],
            (true, Some(fog)) => points
                .iter()
                .map(|&p| fog.pull_at(p) / 2f64.sqrt())
                .collect(),
            (true, None) => {
                estimates.push(Err(Unavailable::NoFog));
                continue;
            }
        };
        let mut sds: Vec<Vec2> = source
            .iter()
            .zip(&fog_sd)
            .map(|(s, f)| {
                let (u, w) = (config.unseen, config.fog * f);
                Vec2::new((u * s.x).hypot(w), (u * s.y).hypot(w))
            })
            .collect();
        let last_sd = sds.last().copied().unwrap_or_default();
        sds.resize(ticks + 1, last_sd);
        let process = config.unseen > 0.0 || config.fog > 0.0;
        let samples = *checkpoints.last().unwrap_or(&0);
        let mut counts = Vec::with_capacity(checkpoints.len());
        let mut hit_count = 0;
        let mut map = menu.map.clone();
        let mut extra = vec![Vec2::default(); ticks + 1];
        let (mut along, mut cross, mut offsets) = (vec![], vec![], vec![]);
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
            if process {
                let draws = &menu.draws.process[j];
                let half = 2 * (ticks + 1);
                let gx = matern32(&steps, length, &draws[..half]);
                let gy = matern32(&steps, length, &draws[half..]);
                for t in 0..=ticks {
                    extra[t] = Vec2::new(sds[t].x * gx[t], sds[t].y * gy[t]);
                }
            }
            if let Some(flight) = fly(menu, &map, menu.correction, candidate, &extra, true) {
                hit_count += usize::from(hits(&flight));
                if let Some(p) = flight.points.get(t_star) {
                    let (a, c) = frame(p);
                    along.push(a);
                    cross.push(c);
                }
                if flight.closest.passed {
                    offsets.push(flight.closest.offset);
                }
            }
            if checkpoints.contains(&(j + 1)) {
                counts.push(hit_count);
            }
        }
        let (along_mean, along_sd) = moments(&along);
        let (cross_mean, cross_sd) = moments(&cross);
        let (offset_mean, offset_sd) = moments(&offsets);
        let offset_median = {
            let mut sorted = offsets.clone();
            sorted.sort_by(f64::total_cmp);
            sorted.get(sorted.len() / 2).copied().unwrap_or(0.0)
        };
        // Centre the sampled offsets on the victim; speed 3 with a fractional angle is the
        // protocol's debris convention, so it keeps its angle.
        let refined_angle = match derivative {
            Some(d) if d.abs() > 1e-9 && !offsets.is_empty() && candidate.velocity != 3.0 => {
                let change = (-offset_mean / d).clamp(-MAX_ANGLE_CHANGE, MAX_ANGLE_CHANGE);
                ((candidate.angle + change) * 1000.0).round() / 1000.0
            }
            _ => candidate.angle,
        };
        let refined = at_angle(refined_angle);
        let refined_hit = |map: &PlanetMap, correction: Option<&ResidualCorrection>| {
            fly(menu, map, correction, &refined, &none, true).is_some_and(|f| hits(&f))
        };
        let spread = Spread {
            reached: along.len(),
            along_mean,
            along_sd,
            cross_mean,
            cross_sd,
            passed: offsets.len(),
            offset_mean,
            offset_sd,
            offset_median,
            refined_angle,
            refined_oracle_hit: refined_hit(menu.truth, None),
            refined_nominal_hit: refined_hit(menu.map, menu.correction),
        };
        estimates.push(Ok(Estimate {
            counts,
            samples: checkpoints.to_vec(),
            spread,
        }));
    }
    Ok(Sampled {
        estimates,
        near_at_bound,
        near_planets: near.len(),
        nominal_hit,
        reference,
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

/// A flight's per-tick points, how it ended and its closest approach to the victim.
pub(super) struct Flight {
    pub points: Vec<Point>,
    /// Compared with the library's in tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub termination: Termination,
    pub closest: Closest,
}

/// `simulation::simulate_corrected_targeting_shot` under `correction` with `extra[t]` added to
/// the field during tick `t` (the launch acceleration takes `extra[0]`). With `through` the
/// victim does not stop the flight. `None` on a singular field.
pub(super) fn fly(
    menu: &Menu,
    map: &PlanetMap,
    correction: Option<&ResidualCorrection>,
    candidate: &Candidate,
    extra: &[Vec2],
    through: bool,
) -> Option<Flight> {
    let world = WorldParameters::default();
    let total = |position: Vec2, tick: usize| {
        let (mut a, collision) = field(map, position)?;
        if let Some(correction) = correction {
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
    let mut closest = Closest {
        distance: f64::INFINITY,
        offset: 0.0,
        tick: 0,
        passed: false,
    };
    let end = |points: Vec<Point>, termination, closest| {
        Some(Flight {
            points,
            termination,
            closest,
        })
    };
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
                return end(points, Termination::PlanetCollision(index), closest);
            }
            for (player, at) in menu.players {
                let d2 = (position.x - at.x).powi(2) + (position.y - at.y).powi(2);
                if left_source && *player == candidate.victim {
                    let distance = d2.sqrt();
                    if distance < closest.distance {
                        let speed = velocity.norm_squared().sqrt().max(f64::MIN_POSITIVE);
                        closest = Closest {
                            distance,
                            offset: (velocity.x * (at.y - position.y)
                                - velocity.y * (at.x - position.x))
                                / speed,
                            tick,
                            passed: false,
                        };
                    } else {
                        closest.passed = true;
                    }
                }
                if left_source && d2 <= radius * radius && !(through && *player == candidate.victim)
                {
                    points.push(point(position));
                    return end(points, Termination::PlayerCollision(*player), closest);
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
                return end(points, Termination::BattlefieldMargin, closest);
            }
        }
        points.push(point(position));
    }
    end(points, Termination::SampleLimit, closest)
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
            truth: map,
            correction: None,
            posterior: None,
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
                let ours = fly(menu, &map, None, &candidate, &[Vec2::default()], false).unwrap();
                // Passing through the victim gives the same hit by closest approach.
                let through = fly(menu, &map, None, &candidate, &[Vec2::default()], true).unwrap();
                assert_eq!(
                    hits(&through),
                    ours.termination == Termination::PlayerCollision(2),
                    "angle {angle}"
                );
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
                assert_eq!(ours.points, library.points, "angle {angle}");
                assert_eq!(ours.termination, library.termination, "angle {angle}");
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

    /// Centring a near miss: without perturbations every sample offset is the nominal one, so the
    /// refinement moves the flight toward the victim; a sample hits exactly when the flight that
    /// stops at the victim does.
    #[test]
    fn refinement_centres_a_near_miss_and_hits_match_stopping_flights() {
        let map = PlanetMap {
            planets: vec![planet(410.0, 360.0, 25.0)],
        };
        let configs = [Config::parse("nominal=0,0").unwrap()];
        with_menu(&map, 16, |menu| {
            let at = |angle: f64| Candidate {
                velocity: 5.0,
                angle,
                victim: 2,
            };
            let through = |angle: f64| fly(menu, &map, None, &at(angle), &[Vec2::default()], true);
            let near_miss = (0..1800)
                .map(|k| -90.0 + 0.1 * f64::from(k))
                .find(|&angle| {
                    through(angle).is_some_and(|f| (4.5..6.0).contains(&f.closest.distance))
                })
                .unwrap();
            let nominal = through(near_miss).unwrap();
            let sampled = sample(menu, &at(near_miss), &configs, &[16]).unwrap();
            assert!(!sampled.nominal_hit);
            let spread = &sampled.estimates[0].as_ref().unwrap().spread;
            assert_eq!(spread.passed, 16);
            assert!((spread.offset_mean - nominal.closest.offset).abs() < 1e-9);
            let after = through(spread.refined_angle).unwrap();
            assert!(
                after.closest.distance < 0.5 * nominal.closest.distance,
                "{} -> {}",
                nominal.closest.distance,
                after.closest.distance
            );
            // Without a correction the truth is the believed map here.
            assert_eq!(spread.refined_oracle_hit, spread.refined_nominal_hit);
            assert_eq!(spread.refined_oracle_hit, hits(&after));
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
        let p = Config::parse("p=1,0.5,posterior,0.25").unwrap();
        assert_eq!((p.source, p.fog), (Source::Posterior, 0.25));
        assert!(Config::parse("bad=1,1,posterior,-1").is_err());
        assert!(Config::parse("bad=1").is_err());
        assert!(Config::parse("bad=-1,0").is_err());
    }
}
