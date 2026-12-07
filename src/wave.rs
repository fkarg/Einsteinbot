//! Progressive launch proposals and their spatial index.
pub mod quadtree;
pub mod rays;
pub mod spawn;

use crate::map::{PlanetMap, Vec2};
use crate::protocol::Point;
use crate::simulation::WorldParameters;
use crate::strategy::{BotState, MapBelief, PreparedRoute, TargetingPolicy, TargetingSettings};
use quadtree::Quadtree;
use rays::{Density, Wave};
use spawn::SpawnCells;
use std::collections::BTreeSet;

pub const LIVE_SAMPLES: usize = 145;
pub const LIVE_DENSITY: Density = Density {
    label: "progressive_1_25deg",
    angles: 288,
    speeds: &[
        4, 8, 12, 18, 24, 30, 40, 50, 5, 6, 7, 10, 15, 21, 27, 35, 45,
    ],
};
pub const CHECKPOINTS: [usize; 3] = [4, 8, 17];

fn point(p: &Point) -> Vec2 {
    Vec2::new(f64::from(p.x), f64::from(p.y))
}

pub fn prepare_with_samples(
    settings: TargetingSettings,
    state: &BotState,
    samples: usize,
    publish: &mut dyn FnMut(Vec<PreparedRoute>, usize) -> bool,
) -> (Vec<PreparedRoute>, Option<usize>) {
    prepare_with_backend(
        settings,
        state,
        samples,
        |_, _| None::<fn(Vec2) -> Option<Vec2>>,
        publish,
    )
}

pub fn prepare_with_backend<F: Fn(Vec2) -> Option<Vec2>>(
    settings: TargetingSettings,
    state: &BotState,
    samples: usize,
    warm: impl FnOnce(&PlanetMap, WorldParameters) -> Option<F>,
    publish: &mut dyn FnMut(Vec<PreparedRoute>, usize) -> bool,
) -> (Vec<PreparedRoute>, Option<usize>) {
    let Some((own, origin)) = state
        .own_id()
        .and_then(|own| Some((own, state.player_positions().get(&own)?)))
    else {
        return (Vec::new(), None);
    };
    let flat;
    let belief = if let Some(belief) = state.map_belief() {
        belief
    } else {
        flat = MapBelief::new(
            PlanetMap {
                planets: Vec::new(),
            },
            None,
        );
        &flat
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
    let mut field: Option<F> = None;
    let mut warm = Some(warm);
    for end in CHECKPOINTS {
        let density = Density {
            speeds: &LIVE_DENSITY.speeds[start..end],
            ..LIVE_DENSITY
        };
        let rays = Wave::trace(
            own,
            origin,
            belief,
            world,
            density,
            samples,
            &mut |p| match &field {
                Some(sample) => sample(p),
                None => tree.sample(p),
            },
        );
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
        if start == 0 {
            // Publish early routes before a native grid build can consume a tick.
            field = warm.take().and_then(|warm| warm(&belief.map, world));
        }
        start = end;
    }
    unreachable!("last checkpoint uses the full launch grid")
}
