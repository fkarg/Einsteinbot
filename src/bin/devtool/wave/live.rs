use super::fmm::{Field, Fmm};
use super::grid::Grid;
use super::point;
use super::progressive::{CHECKPOINTS, LIVE_DENSITY};
use super::quadtree::Quadtree;
use super::rays::{Density, Wave};
use super::spawn::SpawnCells;
use einsteinbot::client::RoutePreparation;
use einsteinbot::map::PlanetMap;
use einsteinbot::simulation::WorldParameters;
use einsteinbot::strategy::{
    BotState, MapBelief, PreparedRoute, TargetingPolicy, TargetingSettings,
};
use std::collections::BTreeSet;
use std::time::Instant;

const LIVE_SAMPLES: usize = 145;

pub(crate) fn play(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let mut client_args = Vec::new();
    let mut backend = None;
    while let Some(arg) = args.next() {
        let grid = match arg.as_str() {
            "--direct-grid" => GridCache::new(None),
            "--fmm-library" => {
                let path = args.next().ok_or("--fmm-library requires a path")?;
                let fmm = Fmm::load(&path, 96, 1e-3)?;
                Field::verify(&fmm)?;
                GridCache::new(Some(fmm))
            }
            _ => {
                client_args.push(arg);
                continue;
            }
        };
        if backend.replace(grid).is_some() {
            return Err("select at most one wave grid backend".into());
        }
    }
    let Some(mut config) = einsteinbot::config::load_args(client_args.into_iter())? else {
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
    let producer = RoutePreparation::new(LIVE_SAMPLES, move |settings, state, publish| {
        prepare_wave(settings, state, LIVE_SAMPLES, &mut backend, publish)
    });
    einsteinbot::client::run_with_route_preparation(&config, Some(producer))
        .map_err(|error| error.to_string())
}

struct GridCache {
    fmm: Option<Fmm>,
    grid: Option<(PlanetMap, Grid)>,
}

impl GridCache {
    fn new(fmm: Option<Fmm>) -> Self {
        Self { fmm, grid: None }
    }

    fn get(&mut self, map: &PlanetMap, world: WorldParameters) -> Option<&Grid> {
        if map.planets.is_empty() {
            return None;
        }
        let backend = if self.fmm.is_some() { "fmm" } else { "direct" };
        if self
            .grid
            .as_ref()
            .is_some_and(|(previous, _)| previous == map)
        {
            eprintln!("WaveGrid backend={backend} status=reused");
        } else {
            let started = Instant::now();
            let grid = match Grid::build(map, world, self.fmm.as_ref()) {
                Ok(grid) => grid,
                Err(error) => {
                    eprintln!("WaveGrid backend={backend} status=fallback error={error}");
                    return None;
                }
            };
            eprintln!(
                "WaveGrid backend={backend} status=built elapsed_us={}",
                started.elapsed().as_micros()
            );
            self.grid = Some((map.clone(), grid));
        }
        self.grid.as_ref().map(|(_, grid)| grid)
    }
}

pub(crate) fn prepare_with_samples(
    settings: TargetingSettings,
    state: &BotState,
    samples: usize,
    publish: &mut dyn FnMut(Vec<PreparedRoute>, usize) -> bool,
) -> (Vec<PreparedRoute>, Option<usize>) {
    prepare_wave(settings, state, samples, &mut None, publish)
}

fn prepare_wave(
    settings: TargetingSettings,
    state: &BotState,
    samples: usize,
    backend: &mut Option<GridCache>,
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
    let mut grid: Option<&Grid> = None;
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
            &mut |p| match grid {
                Some(grid) => grid.sample(p),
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
            grid = backend
                .as_mut()
                .and_then(|cache| cache.get(&belief.map, world));
        }
        start = end;
    }
    unreachable!("last checkpoint uses the full launch grid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use einsteinbot::map::Vec2;
    use einsteinbot::protocol::{Planet, Point, ServerEvent};

    #[test]
    fn first_wave_checkpoint_can_offer_a_long_shot_before_the_first_fit() {
        let settings = TargetingSettings::default();
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        state.set_player_position(2, Point { x: 600.0, y: 100.0 });
        let mut first = None;
        let (_, rows) = prepare_wave(
            settings,
            &state,
            LIVE_SAMPLES,
            &mut None,
            &mut |routes, rows| {
                assert_eq!(rows, 4);
                first = Some(routes);
                false
            },
        );
        assert!(
            rows.is_none(),
            "stop after the first checkpoint was observed"
        );
        let routes = first.unwrap();
        let policy = TargetingPolicy::new(settings).with_prepared_route_samples(LIVE_SAMPLES);
        let (verified, _) = policy.verify_routes(&state, 4.0, &routes, false, None);
        let hit = verified.unwrap().choose(&state, 4.0, 0).choice.unwrap();
        assert_eq!(hit.predicted_victim, Some(2));
        assert_eq!(hit.velocity, 4);
        assert!(hit.flight_ticks > 49 && hit.flight_ticks <= LIVE_SAMPLES);
    }

    #[test]
    fn a_changed_planet_radius_rebuilds_grid_collision_guards() {
        let mut cache = GridCache::new(None);
        let world = WorldParameters::default();
        let probe = Vec2::new(169.0, 100.0);
        let mut map = PlanetMap {
            planets: vec![Planet {
                x: 100.0,
                y: 100.0,
                radius: 10.0,
                mass: 1000.0,
            }],
        };
        assert!(cache.get(&map, world).unwrap().sample(probe).is_some());
        map.planets[0].radius = 50.0;
        assert!(cache.get(&map, world).unwrap().sample(probe).is_none());
    }
}
