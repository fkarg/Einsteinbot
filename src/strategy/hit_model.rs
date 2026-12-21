//! Hit model reranking (P7). Path features of a predicted hit: how the corrected path passes
//! the believed planets, how much of it lies in observed space, how large the residual
//! correction along it is, and whether the planets alone (no correction) also reach the victim.
//! `devtool aim-rank-data` and `aim-pool-data` export the same features offline;
//! `scripts/neural/aim_ranker.py` fits the frozen model on them. With `Ranker::Model` the
//! heuristic order's shortlist is reordered by `-55 ln P` plus the flight and wait time costs
//! and reward terms of `hit_score` (`TargetingSettings::flight_cost_scale`);
//! the miss-distance and velocity terms are inside the model. The screen's `time_weight` in the
//! weights file is the default 1 of both time scales.
use super::{HIT_TICKS_PER_EFOLD, ShotChoice};
use crate::coverage::path_cells;
use crate::estimator::ResidualCorrection;
use crate::map::{PlanetMap, Vec2};
use crate::protocol::Point;
use crate::simulation::{
    ShotObservation, Termination, WorldParameters, simulate_corrected_targeting_shot,
};
use rayon::prelude::*;
use std::collections::BTreeSet;
use std::sync::LazyLock;
use std::time::Instant;

/// Clearance reported when a path passes no planet closer (and with an empty map).
const NO_PLANET_CLEARANCE: f64 = 100.0;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PathFeatures {
    /// Smallest distance from the path to a believed planet's surface, capped at 100.
    pub minimum_clearance: f64,
    /// Share of the path's coverage cells already crossed by observed paths.
    pub covered_fraction: f64,
    /// RMS magnitude of the residual correction over the path's points; `None` without one.
    pub residual_rms: Option<f64>,
    /// The planet map alone, without the correction, also hits the victim.
    pub planet_only_hit: bool,
}

/// Measure features on a path's points (the corrected path when a correction exists).
pub fn measure(
    map: &PlanetMap,
    points: &[Point],
    covered: &BTreeSet<(i32, i32)>,
    correction: Option<&ResidualCorrection>,
    planet_only_hit: bool,
) -> PathFeatures {
    let vectors: Vec<_> = points
        .iter()
        .map(|p| Vec2::new(f64::from(p.x), f64::from(p.y)))
        .collect();
    let mut minimum_clearance = NO_PLANET_CLEARANCE;
    for pair in vectors.windows(2) {
        let delta = Vec2::new(pair[1].x - pair[0].x, pair[1].y - pair[0].y);
        let length2 = delta.norm_squared();
        for planet in &map.planets {
            let offset = Vec2::new(planet.x - pair[0].x, planet.y - pair[0].y);
            let fraction = if length2 > 0.0 {
                ((offset.x * delta.x + offset.y * delta.y) / length2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let distance = (offset.x - fraction * delta.x).hypot(offset.y - fraction * delta.y);
            minimum_clearance = minimum_clearance.min(distance - planet.radius);
        }
    }
    let cells = path_cells(points);
    PathFeatures {
        minimum_clearance,
        covered_fraction: cells.intersection(covered).count() as f64 / cells.len().max(1) as f64,
        residual_rms: correction
            .filter(|_| !vectors.is_empty())
            .map(|correction| {
                (vectors
                    .iter()
                    .map(|&p| correction.at(p).norm_squared())
                    .sum::<f64>()
                    / vectors.len() as f64)
                    .sqrt()
            }),
        planet_only_hit,
    }
}

/// One candidate shot to measure: its control and intended victim, flown from `launch`.
pub struct Shot<'a> {
    pub own: u32,
    pub launch: &'a Point,
    pub velocity: i32,
    pub angle_degrees: f64,
    pub victim: u32,
}

/// Simulate the shot on the planets alone and with the correction (both against `roster`) and
/// measure the corrected path. `None` when a simulation fails.
#[allow(clippy::too_many_arguments)]
pub fn path_features(
    map: &PlanetMap,
    correction: Option<&ResidualCorrection>,
    world: WorldParameters,
    shot: &Shot,
    roster: &[(u32, Vec2)],
    covered: &BTreeSet<(i32, i32)>,
    max_samples: usize,
    target_radius: f64,
) -> Option<PathFeatures> {
    let observation = ShotObservation {
        player_id: shot.own,
        angle_degrees: shot.angle_degrees,
        velocity: f64::from(shot.velocity),
        points: vec![shot.launch.clone()],
    };
    let fly = |correction| {
        simulate_corrected_targeting_shot(
            map,
            correction,
            &observation,
            world,
            max_samples,
            roster,
            target_radius,
        )
        .ok()
    };
    let planet_path = fly(None)?;
    let planet_only_hit = planet_path.termination == Termination::PlayerCollision(shot.victim);
    let path = match correction {
        Some(_) => fly(correction)?,
        None => planet_path,
    };
    Some(measure(
        map,
        &path.points,
        covered,
        correction,
        planet_only_hit,
    ))
}

#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Feature {
    FlightTicks,
    MissDistance,
    Velocity,
    FlightTicksXNoiseScale,
    FlightTicksOverSqrtPaths,
    PathAvailable,
    MinimumClearance,
    CoveredFraction,
    ResidualAvailable,
    ResidualRms,
    PlanetOnlyHit,
}

/// One candidate's model inputs, as `aim_ranker.py` builds them from an exported row.
#[derive(Clone, Copy, Debug)]
pub struct Inputs {
    /// Simulated ticks to impact (`ShotChoice::flight_ticks - 1`).
    pub flight_ticks: f64,
    pub miss_distance: f64,
    pub velocity: f64,
    /// The belief's residual model scale.
    pub noise_scale: f64,
    pub paths_fitted: usize,
    pub path: Option<PathFeatures>,
}

impl Inputs {
    fn value(&self, feature: Feature) -> f64 {
        let path = self.path.as_ref();
        let flag = |value: bool| f64::from(u8::from(value));
        match feature {
            Feature::FlightTicks => self.flight_ticks,
            Feature::MissDistance => self.miss_distance,
            Feature::Velocity => self.velocity,
            Feature::FlightTicksXNoiseScale => self.flight_ticks * self.noise_scale,
            Feature::FlightTicksOverSqrtPaths => {
                self.flight_ticks / (self.paths_fitted.max(1) as f64).sqrt()
            }
            Feature::PathAvailable => flag(path.is_some()),
            Feature::MinimumClearance => path.map_or(0.0, |p| p.minimum_clearance),
            Feature::CoveredFraction => path.map_or(0.0, |p| p.covered_fraction),
            Feature::ResidualAvailable => flag(path.and_then(|p| p.residual_rms).is_some()),
            Feature::ResidualRms => path.and_then(|p| p.residual_rms).unwrap_or(0.0),
            Feature::PlanetOnlyHit => flag(path.is_some_and(|p| p.planet_only_hit)),
        }
    }
}

#[derive(Debug, serde::Deserialize)]
struct Mlp {
    hidden_weights: Vec<Vec<f64>>,
    hidden_bias: Vec<f64>,
    output_weights: Vec<f64>,
    output_bias: f64,
}

/// The frozen hit model and its ranking configuration
/// (`scripts/neural/weights/aim-ranker-v1.json`): a 16-unit tanh MLP on standardized features.
#[derive(Debug, serde::Deserialize)]
pub struct HitModel {
    kind: String,
    features: Vec<Feature>,
    mean: Vec<f64>,
    scale: Vec<f64>,
    parameters: Mlp,
    /// Hits of the heuristic order the model reranks.
    pub shortlist: usize,
    /// Slots reserved for other flight-time/energy ranges; the frozen configuration has none.
    reserved: usize,
    /// Smallest probability the score uses (`-55 ln P` stays bounded).
    pub probability_floor: f64,
}

static FROZEN: LazyLock<HitModel> = LazyLock::new(|| {
    let model: HitModel = serde_json::from_str(include_str!(
        "../../scripts/neural/weights/aim-ranker-v1.json"
    ))
    .expect("the frozen hit model parses");
    let width = model.features.len();
    let mlp = &model.parameters;
    assert!(
        model.kind == "mlp"
            && model.reserved == 0
            && model.mean.len() == width
            && model.scale.len() == width
            && mlp.hidden_weights.iter().all(|row| row.len() == width)
            && mlp.hidden_bias.len() == mlp.hidden_weights.len()
            && mlp.output_weights.len() == mlp.hidden_weights.len(),
        "the frozen hit model is a top-K MLP of consistent shape"
    );
    model
});

impl HitModel {
    pub fn frozen() -> &'static Self {
        &FROZEN
    }

    /// Hit probability; the same float64 arithmetic as `aim_ranker.predict`.
    pub fn probability(&self, inputs: &Inputs) -> f64 {
        let z: Vec<f64> = self
            .features
            .iter()
            .zip(self.mean.iter().zip(&self.scale))
            .map(|(&feature, (mean, scale))| (inputs.value(feature) - mean) / scale)
            .collect();
        let mlp = &self.parameters;
        let logit = mlp
            .hidden_weights
            .iter()
            .zip(&mlp.hidden_bias)
            .zip(&mlp.output_weights)
            .map(|((row, bias), weight)| {
                let pre = row.iter().zip(&z).map(|(w, x)| w * x).sum::<f64>() + bias;
                weight * pre.tanh()
            })
            .sum::<f64>()
            + mlp.output_bias;
        1.0 / (1.0 + (-logit.clamp(-40.0, 40.0)).exp())
    }

    /// Reorder the first `shortlist` of `hits` (heuristic order) by `-55 ln max(P, floor)` plus
    /// `cost` (time costs and rewards, lower is better); the rest keep their order. Returns the
    /// record and each reordered hit's probability; when a shortlisted hit has no features the
    /// order is left unchanged and no probabilities return.
    #[cfg(test)]
    pub(super) fn rerank(
        &self,
        hits: &mut [ShotChoice],
        context: &Context,
        cost: impl Fn(&ShotChoice) -> f64,
    ) -> (Rerank, Vec<f64>) {
        let started = Instant::now();
        let count = hits.len().min(self.shortlist);
        let features = hits[..count]
            .iter()
            .map(|hit| {
                path_features(
                    context.map,
                    context.correction,
                    context.world,
                    &Shot {
                        own: context.own,
                        launch: context.launch,
                        velocity: hit.velocity,
                        angle_degrees: hit.angle_degrees,
                        victim: hit.predicted_victim?,
                    },
                    context.roster,
                    context.covered,
                    context.max_samples,
                    context.target_radius,
                )
            })
            .collect::<Option<Vec<_>>>();
        self.apply_rerank(hits, count, features, context, cost, started)
    }

    /// Reorder the first `shortlist` of `hits` reusing each hit's already-simulated trajectory
    /// points. Skips the redundant `fly(correction)` simulation and optionally parallelizes the
    /// remaining `fly(None)` checks on the caller's Rayon pool.
    pub(super) fn rerank_with_points<'a>(
        &self,
        hits: &mut [(ShotChoice, &'a [Point])],
        context: &Context,
        parallel: bool,
        cost: impl Fn(&ShotChoice) -> f64,
    ) -> (Rerank, Vec<f64>) {
        let started = Instant::now();
        let count = hits.len().min(self.shortlist);
        let compute = |(hit, points): &(ShotChoice, &'a [Point])| -> Option<PathFeatures> {
            let victim = hit.predicted_victim?;
            let planet_only_hit = if context.correction.is_some() {
                let observation = ShotObservation {
                    player_id: context.own,
                    angle_degrees: hit.angle_degrees,
                    velocity: f64::from(hit.velocity),
                    points: vec![context.launch.clone()],
                };
                let planet_path = simulate_corrected_targeting_shot(
                    context.map,
                    None,
                    &observation,
                    context.world,
                    context.max_samples,
                    context.roster,
                    context.target_radius,
                )
                .ok()?;
                planet_path.termination == Termination::PlayerCollision(victim)
            } else {
                true
            };
            Some(measure(
                context.map,
                points,
                context.covered,
                context.correction,
                planet_only_hit,
            ))
        };
        let features = if parallel && context.correction.is_some() && count > 1 {
            hits[..count]
                .par_iter()
                .map(compute)
                .collect::<Vec<_>>()
                .into_iter()
                .collect::<Option<Vec<_>>>()
        } else {
            hits[..count]
                .iter()
                .map(compute)
                .collect::<Option<Vec<_>>>()
        };
        let mut record = Rerank {
            shortlist: count,
            applied: false,
            feature_us: 0,
            chosen_probability: None,
        };
        let Some(features) = features else {
            record.feature_us = started.elapsed().as_micros() as u64;
            return (record, Vec::new());
        };
        let mut scored: Vec<(f64, ShotChoice, &'a [Point], f64)> = hits[..count]
            .iter()
            .zip(features)
            .map(|((hit, points), path)| {
                let probability = self.probability(&Inputs {
                    flight_ticks: hit.flight_ticks.saturating_sub(1) as f64,
                    miss_distance: hit.miss_distance,
                    velocity: f64::from(hit.velocity),
                    noise_scale: context.noise_scale,
                    paths_fitted: context.paths_fitted,
                    path: Some(path),
                });
                let score =
                    cost(hit) - HIT_TICKS_PER_EFOLD * probability.max(self.probability_floor).ln();
                (score, *hit, *points, probability)
            })
            .collect();
        // Stable: equal scores keep the heuristic order after the cheaper launch.
        scored.sort_by(|left, right| {
            left.0
                .total_cmp(&right.0)
                .then_with(|| left.1.velocity.cmp(&right.1.velocity))
        });
        let probabilities = scored.iter().map(|(_, _, _, p)| *p).collect();
        for (slot, (_, hit, points, _)) in hits.iter_mut().zip(scored) {
            *slot = (hit, points);
        }
        record.applied = true;
        record.feature_us = started.elapsed().as_micros() as u64;
        (record, probabilities)
    }

    #[cfg(test)]
    fn apply_rerank(
        &self,
        hits: &mut [ShotChoice],
        count: usize,
        features: Option<Vec<PathFeatures>>,
        context: &Context,
        cost: impl Fn(&ShotChoice) -> f64,
        started: Instant,
    ) -> (Rerank, Vec<f64>) {
        let mut record = Rerank {
            shortlist: count,
            applied: false,
            feature_us: 0,
            chosen_probability: None,
        };
        let Some(features) = features else {
            record.feature_us = started.elapsed().as_micros() as u64;
            return (record, Vec::new());
        };
        let mut scored: Vec<(f64, ShotChoice, f64)> = hits[..count]
            .iter()
            .zip(features)
            .map(|(hit, path)| {
                let probability = self.probability(&Inputs {
                    flight_ticks: hit.flight_ticks.saturating_sub(1) as f64,
                    miss_distance: hit.miss_distance,
                    velocity: f64::from(hit.velocity),
                    noise_scale: context.noise_scale,
                    paths_fitted: context.paths_fitted,
                    path: Some(path),
                });
                let score =
                    cost(hit) - HIT_TICKS_PER_EFOLD * probability.max(self.probability_floor).ln();
                (score, *hit, probability)
            })
            .collect();
        // Stable: equal scores keep the heuristic order after the cheaper launch.
        scored.sort_by(|left, right| {
            left.0
                .total_cmp(&right.0)
                .then_with(|| left.1.velocity.cmp(&right.1.velocity))
        });
        let probabilities = scored.iter().map(|(_, _, p)| *p).collect();
        for (slot, (_, hit, _)) in hits.iter_mut().zip(scored) {
            *slot = hit;
        }
        record.applied = true;
        record.feature_us = started.elapsed().as_micros() as u64;
        (record, probabilities)
    }
}

/// What a decision's rerank needs besides the hits.
pub(super) struct Context<'a> {
    pub map: &'a PlanetMap,
    pub correction: Option<&'a ResidualCorrection>,
    pub world: WorldParameters,
    pub own: u32,
    pub launch: &'a Point,
    pub roster: &'a [(u32, Vec2)],
    pub covered: &'a BTreeSet<(i32, i32)>,
    pub max_samples: usize,
    pub target_radius: f64,
    pub noise_scale: f64,
    pub paths_fitted: usize,
}

/// A decision's model rerank, for the decision record.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Rerank {
    /// Hits the model scored (the heuristic order's prefix).
    pub shortlist: usize,
    /// False when the order was left unchanged (features or the belief's residual model and
    /// path count unavailable).
    pub applied: bool,
    /// Feature simulation and model time.
    pub feature_us: u64,
    /// The model probability of the chosen hit (first not doomed), when it was scored.
    pub chosen_probability: Option<f64>,
}

impl Rerank {
    pub(super) fn unavailable() -> Self {
        Self {
            shortlist: 0,
            applied: false,
            feature_us: 0,
            chosen_probability: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_features_measure_clearance_and_dispatch_coverage() {
        let map = PlanetMap {
            planets: vec![crate::protocol::Planet {
                x: 130.0,
                y: 120.0,
                radius: 5.0,
                mass: 100.0,
            }],
        };
        let points = [Point { x: 101.0, y: 100.0 }, Point { x: 160.0, y: 100.0 }];
        let features = measure(&map, &points, &[(6, 5)].into(), None, true);
        assert_eq!(features.minimum_clearance, 15.0);
        assert_eq!(features.covered_fraction, 1.0 / 3.0);
        assert_eq!(features.residual_rms, None);
    }

    #[derive(serde::Deserialize)]
    struct ParityRow {
        flight_ticks: f64,
        miss_distance: f64,
        velocity: f64,
        noise_scale: f64,
        paths_fitted: usize,
        path: Option<PathFeatures>,
        features: Vec<f64>,
        probability: f64,
    }

    /// Exported rows with the features and probabilities `aim_ranker.py freeze` computed.
    #[test]
    fn the_frozen_model_matches_the_python_features_and_probabilities() {
        let rows: Vec<ParityRow> = serde_json::from_str(include_str!(
            "../../scripts/neural/weights/aim-ranker-v1-parity.json"
        ))
        .unwrap();
        let model = HitModel::frozen();
        assert!(rows.len() >= 32);
        for row in rows {
            let inputs = Inputs {
                flight_ticks: row.flight_ticks,
                miss_distance: row.miss_distance,
                velocity: row.velocity,
                noise_scale: row.noise_scale,
                paths_fitted: row.paths_fitted,
                path: row.path,
            };
            let features: Vec<f64> = model.features.iter().map(|&f| inputs.value(f)).collect();
            // serde_json's default float parsing may differ from Python's by an ulp.
            for (rust, python) in features.iter().zip(&row.features) {
                assert!((rust - python).abs() <= 1e-12 * python.abs().max(1.0));
            }
            assert_eq!(features.len(), row.features.len());
            let probability = model.probability(&inputs);
            assert!(
                (probability - row.probability).abs() < 1e-9,
                "{probability} vs {}",
                row.probability
            );
        }
    }
}
