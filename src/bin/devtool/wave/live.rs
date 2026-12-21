use super::fmm::{Field, Fmm};
use super::grid::Grid;
use einsteinbot::client::RoutePreparation;
use einsteinbot::map::PlanetMap;
use einsteinbot::simulation::WorldParameters;
#[cfg(test)]
use einsteinbot::wave::prepare_with_backend;
pub(crate) use einsteinbot::wave::prepare_with_samples;
use einsteinbot::wave::{LIVE_SAMPLES, WaveCache};
use std::time::Instant;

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
    let Some(config) = einsteinbot::config::load_args(client_args.into_iter())? else {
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
    let mut wave_cache = WaveCache::default();
    let producer = RoutePreparation::new(move |key, settings, state, publish| {
        let backend = backend.as_mut();
        wave_cache.prepare_with_backend(
            key,
            settings,
            state,
            LIVE_SAMPLES,
            move |map, world| backend?.get(map, world).map(|grid| move |p| grid.sample(p)),
            publish,
        )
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

#[cfg(test)]
mod tests {
    use super::*;
    use einsteinbot::map::Vec2;
    use einsteinbot::protocol::{Planet, Point, ServerEvent};
    use einsteinbot::strategy::{BotState, TargetingPolicy, TargetingSettings};
    use std::cell::Cell;

    #[test]
    fn first_wave_checkpoint_can_offer_a_long_shot_before_the_first_fit() {
        let settings = TargetingSettings::default();
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        state.set_player_position(2, Point { x: 600.0, y: 100.0 });
        let mut first = None;
        let (_, rows) =
            prepare_with_samples(settings, &state, LIVE_SAMPLES, &mut |routes, rows| {
                assert_eq!(rows, 4);
                first = Some(routes);
                false
            });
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

    #[test]
    fn alternate_field_starts_after_the_first_checkpoint() {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        state.set_player_position(2, Point { x: 300.0, y: 100.0 });
        let checkpoint = Cell::new(0);
        let sampled = Cell::new(false);
        let (_, final_rows) = prepare_with_backend(
            TargetingSettings::default(),
            &state,
            LIVE_SAMPLES,
            |_, _| {
                assert_eq!(checkpoint.get(), 4);
                Some(|_| {
                    sampled.set(true);
                    Some(Vec2::new(0.0, 0.0))
                })
            },
            &mut |_, rows| {
                assert_eq!(sampled.get(), rows > 4);
                checkpoint.set(rows);
                rows == 4
            },
        );
        assert_eq!(checkpoint.get(), 8);
        assert_eq!(final_rows, None);
    }
}
