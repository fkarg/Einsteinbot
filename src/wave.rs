//! Progressive launch proposals and their spatial index.
pub mod quadtree;
pub mod rays;
pub mod spawn;

use crate::estimator::ResidualCorrection;
use crate::map::{PlanetMap, Vec2};
use crate::protocol::{Planet, Point};
use crate::simulation::WorldParameters;
use crate::strategy::{BotState, MapBelief, PreparedRoute, TargetingPolicy, TargetingSettings};
use quadtree::Quadtree;
use rays::{Density, Wave};
use spawn::SpawnCells;
use std::collections::{BTreeMap, BTreeSet};

pub const LIVE_SAMPLES: usize = 145;
pub const LIVE_DENSITY: Density = Density {
    label: "progressive_1_25deg",
    angles: 288,
    speeds: &[
        4, 8, 12, 18, 24, 30, 40, 50, 5, 6, 7, 10, 15, 21, 27, 35, 45,
    ],
};
pub const CHECKPOINTS: [usize; 3] = [4, 8, 17];

/// Cache identity supplied by the route worker for wave reuse.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WaveKey {
    pub epoch: u64,
    pub life_generation: u64,
    pub belief_version: Option<u64>,
}

struct CachedWave {
    life_generation: u64,
    belief_version: Option<u64>,
    origin: Point,
    samples: usize,
    planets: Vec<Planet>,
    residual: Option<ResidualCorrection>,
    mask: SpawnCells,
    wave: Wave,
}

/// Worker-owned cache of completed `Wave` spatial indices keyed by map epoch and client.
/// Reused across opponent respawns while our placement and map belief stay unchanged.
#[derive(Default)]
pub struct WaveCache {
    epoch: Option<u64>,
    entries: BTreeMap<u32, CachedWave>,
}

fn point(p: &Point) -> Vec2 {
    Vec2::new(f64::from(p.x), f64::from(p.y))
}

fn same_residual(a: Option<&ResidualCorrection>, b: Option<&ResidualCorrection>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.same_field(b),
        _ => false,
    }
}

fn inferred_leaders(state: &BotState, own: u32) -> Vec<u32> {
    state
        .player_positions()
        .keys()
        .copied()
        .filter(|&id| id != own && state.player_bounty(id) == Some(1))
        .collect()
}

fn shortlist_target_positions(
    origin: Vec2,
    players: &[(u32, Vec2)],
    own: u32,
    leaders: &[u32],
) -> Vec<Vec2> {
    let mut targets: Vec<_> = players.iter().filter(|(id, _)| *id != own).collect();
    let dist_sq = |p: Vec2| {
        let dx = p.x - origin.x;
        let dy = p.y - origin.y;
        dx * dx + dy * dy
    };
    targets.sort_by(|a, b| dist_sq(a.1).total_cmp(&dist_sq(b.1)));
    let mut positions: Vec<Vec2> = targets.iter().take(4).map(|t| t.1).collect();
    if !leaders.is_empty() && targets.len() > 4 {
        for &target in &targets[4..] {
            if leaders.contains(&target.0) {
                positions.push(target.1);
            }
        }
    }
    positions
}

impl WaveCache {
    pub fn clear(&mut self) {
        self.epoch = None;
        self.entries.clear();
    }

    pub fn prepare_with_samples(
        &mut self,
        key: WaveKey,
        settings: TargetingSettings,
        state: &BotState,
        samples: usize,
        publish: &mut dyn FnMut(Vec<PreparedRoute>, usize) -> bool,
    ) -> (Vec<PreparedRoute>, Option<usize>, bool) {
        self.prepare_with_backend(
            key,
            settings,
            state,
            samples,
            |_, _| None::<fn(Vec2) -> Option<Vec2>>,
            publish,
        )
    }

    pub fn prepare_with_backend<F: Fn(Vec2) -> Option<Vec2>>(
        &mut self,
        key: WaveKey,
        settings: TargetingSettings,
        state: &BotState,
        samples: usize,
        warm: impl FnOnce(&PlanetMap, WorldParameters) -> Option<F>,
        publish: &mut dyn FnMut(Vec<PreparedRoute>, usize) -> bool,
    ) -> (Vec<PreparedRoute>, Option<usize>, bool) {
        if self.epoch != Some(key.epoch) {
            self.entries.clear();
            self.epoch = Some(key.epoch);
        }
        let Some((own, origin)) = state
            .own_id()
            .and_then(|own| Some((own, state.player_positions().get(&own)?)))
        else {
            return (Vec::new(), None, false);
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
        let players: Vec<_> = state
            .player_positions()
            .iter()
            .map(|(&id, p)| (id, point(p)))
            .collect();
        let leaders = inferred_leaders(state, own);
        let selected_targets = shortlist_target_positions(point(origin), &players, own, &leaders);
        let cache_hit = self.entries.get(&own).is_some_and(|cached| {
            cached.life_generation == key.life_generation
                && cached.belief_version == key.belief_version
                && cached.origin == *origin
                && cached.samples == samples
                && cached.planets == belief.map.planets
                && same_residual(
                    cached.residual.as_ref(),
                    belief.residual_correction.as_ref(),
                )
                && cached.mask.covers_targets(selected_targets.iter().copied())
        });
        if cache_hit {
            let cached = self.entries.get(&own).expect("cache hit verified");
            let policy = TargetingPolicy::new(settings).with_prepared_route_samples(samples);
            let mut checked = BTreeSet::new();
            let controls = cached
                .wave
                .shortlist_tiers_with_priority(&[12.0, 24.0, 50.0], &players, own, &leaders)
                .into_iter()
                .filter(|&control| checked.insert(control));
            let routes = policy.prepare_route_controls(state, controls);
            return (routes, Some(LIVE_DENSITY.speeds.len()), true);
        }
        // Drop any stale wave for this client before allocating its replacement.
        self.entries.remove(&own);
        let (routes, rows, built) = build_wave(
            own, origin, belief, &players, &leaders, settings, state, samples, warm, publish,
        );
        if let Some((mask, wave)) = built {
            self.entries.insert(
                own,
                CachedWave {
                    life_generation: key.life_generation,
                    belief_version: key.belief_version,
                    origin: origin.clone(),
                    samples,
                    planets: belief.map.planets.clone(),
                    residual: belief.residual_correction.clone(),
                    mask,
                    wave,
                },
            );
        }
        (routes, rows, false)
    }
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
    let players: Vec<_> = state
        .player_positions()
        .iter()
        .map(|(&id, p)| (id, point(p)))
        .collect();
    let leaders = inferred_leaders(state, own);
    let (routes, rows, _) = build_wave(
        own, origin, belief, &players, &leaders, settings, state, samples, warm, publish,
    );
    (routes, rows)
}

#[allow(clippy::too_many_arguments)]
fn build_wave<F: Fn(Vec2) -> Option<Vec2>>(
    own: u32,
    origin: &Point,
    belief: &MapBelief,
    players: &[(u32, Vec2)],
    leaders: &[u32],
    settings: TargetingSettings,
    state: &BotState,
    samples: usize,
    warm: impl FnOnce(&PlanetMap, WorldParameters) -> Option<F>,
    publish: &mut dyn FnMut(Vec<PreparedRoute>, usize) -> bool,
) -> (
    Vec<PreparedRoute>,
    Option<usize>,
    Option<(SpawnCells, Wave)>,
) {
    let world = WorldParameters::default();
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
        let controls = wave
            .shortlist_tiers_with_priority(&[12.0, 24.0, 50.0], players, own, leaders)
            .into_iter()
            .filter(|&control| checked.insert(control));
        routes.extend(policy.prepare_route_controls(state, controls));
        if end == LIVE_DENSITY.speeds.len() {
            return (routes, Some(end), Some((mask, wave)));
        }
        if !publish(routes.clone(), end) {
            return (Vec::new(), None, None);
        }
        if start == 0 {
            // Publish early routes before a native grid build can consume a tick.
            field = warm.take().and_then(|warm| warm(&belief.map, world));
        }
        start = end;
    }
    unreachable!("last checkpoint uses the full launch grid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::ServerEvent;

    fn base_state() -> BotState {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 200.0, y: 200.0 });
        state.set_player_position(2, Point { x: 600.0, y: 200.0 });
        state.set_map_belief(Some(MapBelief::new(
            PlanetMap {
                planets: vec![Planet {
                    x: 900.0,
                    y: 700.0,
                    radius: 25.0,
                    mass: 2000.0,
                }],
            },
            None,
        )));
        state
    }

    #[test]
    fn wave_cache_reuses_wave_on_opponent_respawn_and_invalidates_on_own_or_belief_change() {
        let settings = TargetingSettings::default();
        let mut cache = WaveCache::default();
        let mut state = base_state();
        let key = WaveKey {
            epoch: 1,
            life_generation: 0,
            belief_version: Some(3),
        };
        let (routes, rows, reused) =
            cache.prepare_with_samples(key, settings, &state, LIVE_SAMPLES, &mut |_, _| true);
        assert!(!reused);
        assert_eq!(rows, Some(LIVE_DENSITY.speeds.len()));
        assert!(!routes.is_empty());

        // Opponent 2 respawns far away while our origin and belief stay identical.
        state.set_player_position(2, Point { x: 750.0, y: 420.0 });
        let (routes, rows, reused) =
            cache.prepare_with_samples(key, settings, &state, LIVE_SAMPLES, &mut |_, _| true);
        assert!(reused, "opponent respawn should reuse the cached Wave");
        assert_eq!(rows, Some(LIVE_DENSITY.speeds.len()));
        assert!(!routes.is_empty());
        let policy = TargetingPolicy::new(settings).with_prepared_route_samples(LIVE_SAMPLES);
        let (verified, _) = policy.verify_routes(&state, 50.0, &routes, true, None);
        let hit = verified
            .expect("routes hit respawned opponent")
            .choose(&state, 50.0, 0)
            .choice
            .expect("choice hits respawned opponent");
        assert_eq!(hit.predicted_victim, Some(2));

        // Own placement change invalidates the cache.
        state.set_player_position(1, Point { x: 250.0, y: 200.0 });
        let (_, _, reused) =
            cache.prepare_with_samples(key, settings, &state, LIVE_SAMPLES, &mut |_, _| true);
        assert!(!reused, "own placement change must invalidate cached Wave");

        // Belief version change invalidates the cache.
        let (_, _, reused) = cache.prepare_with_samples(
            WaveKey {
                belief_version: Some(4),
                ..key
            },
            settings,
            &state,
            LIVE_SAMPLES,
            &mut |_, _| true,
        );
        assert!(!reused, "belief version change must invalidate cached Wave");

        // Sparse belief (belief_version == None) reuses when planets match and invalidates when they differ.
        let sparse_key = WaveKey {
            epoch: 1,
            life_generation: 0,
            belief_version: None,
        };
        let (_, _, reused) =
            cache
                .prepare_with_samples(sparse_key, settings, &state, LIVE_SAMPLES, &mut |_, _| true);
        assert!(!reused);
        state.set_player_position(2, Point { x: 820.0, y: 310.0 });
        let (_, _, reused) =
            cache
                .prepare_with_samples(sparse_key, settings, &state, LIVE_SAMPLES, &mut |_, _| true);
        assert!(reused, "unchanged sparse belief should reuse cached Wave");
        state.set_map_belief(Some(MapBelief::new(
            PlanetMap {
                planets: vec![Planet {
                    x: 910.0,
                    y: 700.0,
                    radius: 25.0,
                    mass: 2000.0,
                }],
            },
            None,
        )));
        let (_, _, reused) =
            cache
                .prepare_with_samples(sparse_key, settings, &state, LIVE_SAMPLES, &mut |_, _| true);
        assert!(
            !reused,
            "changed sparse planets must invalidate cached Wave"
        );

        // Epoch change invalidates the cache.
        let (_, _, reused) = cache.prepare_with_samples(
            WaveKey {
                epoch: 2,
                ..sparse_key
            },
            settings,
            &state,
            LIVE_SAMPLES,
            &mut |_, _| true,
        );
        assert!(!reused, "map epoch change must invalidate cached Wave");
    }

    #[test]
    fn wave_shortlist_includes_inferred_round_leader_outside_top_four_closest() {
        let mut state = BotState::default();
        state.observe_at(&ServerEvent::OwnId { player_id: 1 }, 1000);
        state.observe_at(
            &ServerEvent::PlayerPosition {
                player_id: 1,
                x: 200.0,
                y: 500.0,
            },
            1000,
        );
        state.observe_at(&ServerEvent::Planets { planets: vec![] }, 1000);
        // Place 5 opponents; player 6 is farthest (5th) and becomes round leader via a kill.
        let opponents = [
            (2, 500.0, 500.0),
            (3, 550.0, 620.0),
            (4, 600.0, 380.0),
            (5, 650.0, 620.0),
            (6, 1000.0, 500.0),
        ];
        for (id, x, y) in opponents {
            state.observe_at(
                &ServerEvent::PlayerPosition {
                    player_id: id,
                    x,
                    y,
                },
                1000,
            );
        }
        // Player 6 kills player 2 -> player 6 has bounty == Some(1).
        state.observe_at(
            &ServerEvent::ShotFin {
                player_id: 6,
                angle: 180.0,
                velocity: 20.0,
                points: vec![
                    Point {
                        x: 1000.0,
                        y: 500.0,
                    },
                    Point { x: 500.0, y: 500.0 },
                ],
            },
            1500,
        );
        state.observe_at(
            &ServerEvent::PlayerPosition {
                player_id: 2,
                x: 510.0,
                y: 440.0,
            },
            1500,
        );
        assert_eq!(state.player_bounty(6), Some(1));

        let mut cache = WaveCache::default();
        let (routes, _, _) = cache.prepare_with_samples(
            WaveKey {
                epoch: 1,
                life_generation: 0,
                belief_version: Some(1),
            },
            TargetingSettings::default(),
            &state,
            LIVE_SAMPLES,
            &mut |_, _| true,
        );
        assert!(
            routes.iter().any(|route| route.victim() == 6),
            "inferred round leader outside top 4 closest must receive wave routes"
        );
    }

    #[test]
    #[ignore]
    fn microbench_wave_respawn_rebuild_vs_cached_shortlist() {
        use std::time::Instant;

        let planets: Vec<Planet> = (0..20)
            .map(|i| Planet {
                x: 150.0 + ((i * 277) % 1600) as f64,
                y: 120.0 + ((i * 193) % 820) as f64,
                radius: 22.0 + (i % 5) as f64 * 3.0,
                mass: 1500.0 + (i % 7) as f64 * 500.0,
            })
            .collect();
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 120.0, y: 120.0 });
        state.set_player_position(2, Point { x: 700.0, y: 260.0 });
        state.set_player_position(
            3,
            Point {
                x: 1180.0,
                y: 520.0,
            },
        );
        state.set_player_position(
            4,
            Point {
                x: 1520.0,
                y: 310.0,
            },
        );
        state.set_player_position(5, Point { x: 860.0, y: 820.0 });
        state.set_map_belief(Some(MapBelief::new(PlanetMap { planets }, None)));

        let settings = TargetingSettings::default();
        let key = WaveKey {
            epoch: 1,
            life_generation: 0,
            belief_version: Some(1),
        };
        let mut cache = WaveCache::default();
        // Warm up initial wave build.
        let (initial, _, reused) =
            cache.prepare_with_samples(key, settings, &state, LIVE_SAMPLES, &mut |_, _| true);
        assert!(!reused);
        assert!(!initial.is_empty());

        let respawns = [
            Point { x: 640.0, y: 380.0 },
            Point {
                x: 1020.0,
                y: 210.0,
            },
            Point {
                x: 1350.0,
                y: 680.0,
            },
            Point { x: 480.0, y: 740.0 },
            Point {
                x: 1620.0,
                y: 460.0,
            },
        ];
        let mut full_ms = Vec::new();
        let mut cached_ms = Vec::new();
        for pos in &respawns {
            state.set_player_position(2, pos.clone());
            let t = Instant::now();
            let (fresh, _) = prepare_with_samples(settings, &state, LIVE_SAMPLES, &mut |_, _| true);
            full_ms.push(t.elapsed().as_secs_f64() * 1e3);

            let t = Instant::now();
            let (fast, _, reused) =
                cache.prepare_with_samples(key, settings, &state, LIVE_SAMPLES, &mut |_, _| true);
            cached_ms.push(t.elapsed().as_secs_f64() * 1e3);
            assert!(reused, "respawn at {pos:?} must hit cached Wave");
            assert!(!fresh.is_empty() && !fast.is_empty());
        }
        let avg = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        let full_avg = avg(&full_ms);
        let cached_avg = avg(&cached_ms);
        eprintln!(
            "WAVE_RESPAWN_BENCH (20 planets, 4 opponents): full_rebuild_avg={full_avg:.2}ms cached_shortlist_avg={cached_avg:.2}ms ({:.1}x faster) full={full_ms:.2?} cached={cached_ms:.2?}",
            full_avg / cached_avg
        );
    }
}
