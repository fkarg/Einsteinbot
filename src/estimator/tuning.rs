//! Tunable constants of the live planet search (`search.rs`), so offline tools can load them from
//! a configuration file (`devtool eval --config`). The defaults are the production values; the
//! from-scratch cascade of the audit (`rebuild.rs`) keeps the defaults.
use super::search;
use std::time::Duration;

/// Offline trials of the cap's removal check without restricting later births.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtraRemoval {
    #[default]
    Off,
    At24,
    UnmatchedAt24,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SearchTuning {
    /// Windows less significant than this (whitened magnitude) never seed a planet.
    pub seed_significance: f64,
    /// Try a trajectory-supported seed constrained by an unmatched impact.
    pub contact_seeds: bool,
    /// Reserve one seed for a pair of residual directions from distinct paths.
    pub ray_seed: bool,
    /// Screen that proposal against surviving ticks and/or spawn clearance.
    pub ray_paths: bool,
    pub ray_spawns: bool,
    /// Downrank proposals that leave a wide potential spread at spawns.
    pub ray_potential: bool,
    /// Seeds (window positions) taken per seeding round.
    pub max_seeds: usize,
    /// Candidates kept between rounds (new seeds first, then the best fitted).
    pub max_candidates: usize,
    /// Best distinct candidates that go on to a joint refit.
    pub joint_refits: usize,
    /// Try the leading birth first while paths interrupt discovery.
    pub adaptive_joint: bool,
    /// Pilot a short exact joint fit before choosing which birth candidates get full refinement.
    pub probe_joint_births: bool,
    /// Pilot coefficients for ranking the widened birth shortlist. None keeps alone-fit order.
    pub learned_birth_weights: Option<[f64; 5]>,
    /// Offline only: print exact, separately budgeted candidate labels to stderr.
    pub trace_birth_labels: bool,
    /// Weakest planets tried as deaths after a birth (and at the cap).
    pub death_trials: usize,
    /// Skip non-cap death trials whose leave-one-out delta-chi2 exceeds this cap
    /// (unless the planet is near minimum radius, overlaps another planet, or crosses a path).
    pub death_delta_cap: Option<f64>,
    pub extra_removal: ExtraRemoval,
    /// Rows kept by the live search's thinning.
    pub row_cap: usize,
    /// A new path's local refit frees the planets within this distance of its rows.
    pub local_radius: f64,
    /// Evaluations of a new path's local refit.
    pub local_evaluations: u64,
    /// A joint partial still improving after this many slices of work counts as finished.
    pub max_rounds: usize,
    /// At fixed path checkpoints, polish a sparse proposal, strip LOO-weak planets, and adopt
    /// when Laplace evidence strictly improves.
    pub sparse_bridge: bool,
}

impl Default for SearchTuning {
    fn default() -> Self {
        Self {
            seed_significance: search::SEED_SIGNIFICANCE,
            contact_seeds: false,
            ray_seed: false,
            ray_paths: false,
            ray_spawns: false,
            ray_potential: false,
            max_seeds: search::MAX_SEEDS,
            max_candidates: search::MAX_CANDIDATES,
            joint_refits: 1,
            adaptive_joint: false,
            probe_joint_births: false,
            learned_birth_weights: None,
            trace_birth_labels: false,
            death_trials: 1,
            death_delta_cap: Some(search::DEATH_DELTA_CAP),
            extra_removal: ExtraRemoval::Off,
            row_cap: search::ROW_CAP,
            local_radius: search::LOCAL_RADIUS,
            local_evaluations: search::LOCAL_EVALUATIONS,
            max_rounds: search::MAX_ROUNDS,
            sparse_bridge: true,
        }
    }
}

/// `Option<Duration>` as whole milliseconds (`null`: none).
pub(super) mod optional_ms {
    use super::Duration;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &Option<Duration>, s: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(d) => s.serialize_some(&(d.as_millis() as u64)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Duration>, D::Error> {
        Ok(Option::<u64>::deserialize(d)?.map(Duration::from_millis))
    }
}
