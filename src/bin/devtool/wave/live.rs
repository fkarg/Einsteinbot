use super::point;
use super::progressive::{CHECKPOINTS, LIVE_DENSITY};
use super::quadtree::Quadtree;
use super::rays::{Density, HORIZON, Wave};
use super::spawn::SpawnCells;
use einsteinbot::simulation::WorldParameters;
use einsteinbot::strategy::{BotState, PreparedRoute, TargetingPolicy, TargetingSettings};
use std::collections::BTreeSet;

pub(crate) fn play(args: impl Iterator<Item = String>) -> Result<(), String> {
    let Some(mut config) = einsteinbot::config::load_args(args)? else {
        return Ok(());
    };
    if !config.targeting
        || config.dummy
        || config.oracle_map_for_policy
        || config.targeting_settings.flex.needs_full_search()
        || !config.targeting_settings.residual_correction
    {
        return Err(
            "wave pilot requires ordinary online targeting with residual correction".into(),
        );
    }
    config.precompute_targets = true;
    einsteinbot::client::run_with_route_preparation(&config, Some(Box::new(prepare)))
        .map_err(|error| error.to_string())
}

pub(crate) fn prepare(
    settings: TargetingSettings,
    state: &BotState,
    publish: &mut dyn FnMut(Vec<PreparedRoute>, usize) -> bool,
) -> (Vec<PreparedRoute>, Option<usize>) {
    prepare_with_samples(settings, state, HORIZON + 1, publish)
}

pub(crate) fn prepare_with_samples(
    settings: TargetingSettings,
    state: &BotState,
    samples: usize,
    publish: &mut dyn FnMut(Vec<PreparedRoute>, usize) -> bool,
) -> (Vec<PreparedRoute>, Option<usize>) {
    let Some((own, origin, belief)) = state.own_id().and_then(|own| {
        Some((
            own,
            state.player_positions().get(&own)?,
            state.map_belief()?,
        ))
    }) else {
        return (Vec::new(), None);
    };
    let world = WorldParameters::default();
    let players: Vec<_> = state
        .player_positions()
        .iter()
        .map(|(&id, p)| (id, point(p)))
        .collect();
    let mask = SpawnCells::build(
        &belief.map,
        world,
        point(origin),
        players.iter().filter(|(id, _)| *id != own).map(|&(_, p)| p),
    );
    let mut tree = Quadtree::new(&belief.map, world);
    let mut wave = Wave::empty(origin.clone(), LIVE_DENSITY.angles);
    let policy = TargetingPolicy::new(settings).with_prepared_route_samples(samples);
    let mut checked = BTreeSet::new();
    let mut routes = Vec::new();
    let mut start = 0;
    for end in CHECKPOINTS {
        let density = Density {
            speeds: &LIVE_DENSITY.speeds[start..end],
            ..LIVE_DENSITY
        };
        let rays = Wave::trace(own, origin, belief, world, density, samples, &mut |p| {
            tree.sample(p)
        });
        wave.append(rays, Some(&mask));
        // Retain a shortlist at low energy even if faster rays crowd the full-cap list.
        let controls = [12.0, 24.0, 50.0]
            .into_iter()
            .flat_map(|energy| wave.shortlist(energy, &players, own))
            .filter(|&control| checked.insert(control));
        routes.extend(policy.prepare_route_controls(state, controls));
        if end == LIVE_DENSITY.speeds.len() {
            return (routes, Some(end));
        }
        if !publish(routes.clone(), end) {
            return (Vec::new(), None);
        }
        start = end;
    }
    unreachable!("last checkpoint uses the full launch grid")
}
