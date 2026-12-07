//! Matched offline first-wave replay. Capture decisions sample the published
//! beliefs, so the latest decision before placement is a proxy for the field
//! available at spawn. Warmup models a spare worker using the measured build time;
//! this replay cannot measure scheduling contention or live send latency.
//! Placement receipt and dispatch clocks can come from different client streams.
//! Exact checks use a frozen roster and the ordinary substep count. Disclosed
//! planets score the confirmed controls. In-flight races are outside this replay.
mod batch;
mod fmm;
mod grid;
mod live;
mod progressive;
mod tiles;

use crate::targeting::BeliefRecord;
use crate::world::{self, World};
use einsteinbot::map::{PlanetMap, Vec2};
use einsteinbot::protocol::{Point, ServerEvent};
use einsteinbot::simulation::{
    ShotObservation, Termination, WorldParameters, simulate_corrected_targeting_shot,
};
use einsteinbot::strategy::{MapBelief, TargetingSettings};
use einsteinbot::wave::{quadtree, rays, spawn};
use fmm::{Field, Fmm};
use grid::Grid;
use quadtree::Quadtree;
use rays::{BASELINE, DENSITIES, Density, Wave};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write;
use std::time::Instant;
use tiles::Tiles;

pub(super) use live::{play, prepare_with_samples};

const MATURE_PATHS: u64 = 96;

const USAGE: &str =
    "Usage: devtool wave-replay [--db PATH] [--repeats N] [--limit-per-phase N] capture:ID[:MAP]...
  Compare direct, cold lazy tiles and spawn-warmed tiles on first decisions after placement.
  Outputs matched JSON lines. Warmup availability is estimated from recorded decision snapshots.
  --progressive-spawn Compare incremental dense waves with and without spawn filtering.
  --density-sweep     Compare the baseline with denser heading and speed grids.
  --quadtree          Compare the shallow custom quadtree against direct force.
  --quadtree-switch   Compare direct force with switching to the quadtree at 96 fitted paths.
  --fmm-library PATH  Compare native FMM3D (lfmm3d_ndiv_) for per-substep batches and eager grids.
  --fmm-grid-only     Skip the per-substep FMM and matched batch-direct arms.
  --fmm-leaf N        Maximum sources or targets per FMM box (default 32).
  --fmm-eps N         Requested FMM precision (default 1e-6).
  --limit-per-phase N Replay at most N cases per capture on each side of 96 fitted paths.";

pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let mut db = "einsteinbot.sqlite3".to_owned();
    let mut repeats = 1;
    let mut specs = Vec::new();
    let mut fmm_path = None;
    let mut leaf_size = 32;
    let mut epsilon = 1e-6;
    let mut limit = usize::MAX;
    let mut grid_only = false;
    let mut quadtree_arm = None;
    let mut density_sweep = false;
    let mut progressive_spawn = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--db" => db = args.next().ok_or(USAGE)?,
            "--repeats" => {
                repeats = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|&n| n > 0)
                    .ok_or(USAGE)?;
            }
            "--progressive-spawn" => progressive_spawn = true,
            "--density-sweep" => density_sweep = true,
            "--quadtree" | "--quadtree-switch" => {
                let arm = if arg == "--quadtree" {
                    "quadtree"
                } else {
                    "quadtree_switch"
                };
                if quadtree_arm.replace(arm).is_some() {
                    return Err(USAGE.into());
                }
            }
            "--fmm-grid-only" => grid_only = true,
            "--fmm-library" => fmm_path = Some(args.next().ok_or(USAGE)?),
            "--fmm-leaf" => {
                leaf_size = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|&n| n > 0)
                    .ok_or(USAGE)?;
            }
            "--fmm-eps" => {
                epsilon = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|&n| 0.0 < n && n < 1.0)
                    .ok_or(USAGE)?;
            }
            "--limit-per-phase" => {
                limit = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|&n| n > 0)
                    .ok_or(USAGE)?;
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            _ if arg.starts_with("capture:") => specs.push(arg),
            _ => return Err(USAGE.into()),
        }
    }
    if specs.is_empty()
        || (progressive_spawn && (density_sweep || quadtree_arm.is_some() || fmm_path.is_some()))
        || (grid_only && fmm_path.is_none())
        || (quadtree_arm.is_some() && fmm_path.is_some())
    {
        return Err(USAGE.into());
    }
    let fmm = fmm_path
        .as_deref()
        .map(|path| Fmm::load(path, leaf_size, epsilon))
        .transpose()?;
    if let Some(fmm) = &fmm {
        Field::verify(fmm)?;
    }
    let quadtree_names = quadtree_arm.map(|arm| ["direct", arm]);
    let names: &[&str] = if let Some(names) = &quadtree_names {
        names
    } else if grid_only {
        &["direct", "cold", "warmed", "direct_grid", "fmm_grid"]
    } else if fmm.is_some() {
        &[
            "direct",
            "cold",
            "warmed",
            "batch_direct",
            "fmm",
            "direct_grid",
            "fmm_grid",
        ]
    } else {
        &["direct", "cold", "warmed"]
    };
    let densities = if progressive_spawn {
        progressive::DENSITIES
    } else if density_sweep {
        DENSITIES
    } else {
        &[BASELINE]
    };
    let mut out = std::io::stdout().lock();
    let mut count = 0;
    for spec in specs {
        let world = world::load(&spec, 0, &db)?;
        count += replay(
            &world,
            repeats,
            &mut out,
            fmm.as_ref(),
            limit,
            if progressive_spawn { &[] } else { names },
            densities,
        )?;
    }
    if count == 0 {
        return Err("no matched first decisions with a recorded fitted belief".into());
    }
    Ok(())
}

struct Placement {
    position: Point,
    ts: i64,
    seq: i64,
}

fn placements(world: &World, bot: &str, own: u32) -> Vec<Placement> {
    let mut placements = Vec::new();
    let mut last = None;
    for event in &world.events[world.start..] {
        if event.bot.as_deref().is_some_and(|name| name != bot) {
            continue;
        }
        match event.event {
            ServerEvent::PlayerPosition { player_id, x, y } if player_id == own => {
                let position = Point { x, y };
                if last.as_ref() != Some(&position) {
                    last = Some(position.clone());
                    placements.push(Placement {
                        position,
                        ts: event.ts,
                        seq: event.seq,
                    });
                }
            }
            ServerEvent::PlayerLeave { player_id } if player_id == own => last = None,
            _ => {}
        }
    }
    placements
}

struct Case<'a> {
    paths_fitted: u64,
    origin: Point,
    own: u32,
    players: Vec<(u32, Vec2)>,
    energy: f64,
    belief: MapBelief,
    truth: &'a PlanetMap,
    spawn_map: Option<&'a PlanetMap>,
    lead_us: u128,
}

fn point(p: &Point) -> Vec2 {
    Vec2::new(f64::from(p.x), f64::from(p.y))
}

#[derive(serde::Deserialize)]
struct RecordedRoster {
    own_id: u32,
    player_positions: BTreeMap<u32, Point>,
    clock_ms: Option<i64>,
}

fn replay(
    world: &World,
    repeats: usize,
    out: &mut impl Write,
    fmm: Option<&Fmm>,
    limit: usize,
    names: &[&'static str],
    densities: &[Density],
) -> Result<usize, String> {
    let paths = world.paths();
    let truth = PlanetMap {
        planets: world.truth.clone(),
    };
    let mut streams = HashMap::new();
    let mut seen = BTreeSet::new();
    let mut per_phase = [0; 2];
    let mut count = 0;
    let mut decisions: Vec<_> = world.decisions.iter().collect();
    decisions.sort_by_key(|d| {
        (
            d.data["bot_state"]["clock_ms"].as_i64().unwrap_or(d.ts),
            d.seq,
        )
    });
    for decision in decisions {
        let Ok(state) = RecordedRoster::deserialize(&decision.data["bot_state"]) else {
            continue;
        };
        let own = state.own_id;
        let clock = state.clock_ms;
        let snapshot_ts = clock.unwrap_or(decision.ts);
        let stream = streams
            .entry((decision.bot.as_str(), own))
            .or_insert_with(|| placements(world, &decision.bot, own));
        let Some(placement) = stream
            .iter()
            .rev()
            .find(|spawn| spawn.seq < decision.seq && spawn.ts <= snapshot_ts)
        else {
            continue;
        };
        let Placement {
            position: origin,
            ts: spawn_ts,
            seq: spawn_sequence,
        } = placement;
        if state.player_positions.get(&own) != Some(origin)
            || !seen.insert((decision.bot.as_str(), *spawn_sequence))
        {
            continue;
        }
        let epoch = decision.data["map_epoch"].as_u64();
        let data = &decision.data["map_belief"];
        let (Some(paths_fitted), Some(energy)) = (
            data["paths_fitted"].as_u64(),
            decision.data["energy"].as_f64(),
        ) else {
            continue;
        };
        if decision.data["map_source"] == "oracle" {
            continue;
        }
        let phase = usize::from(paths_fitted >= MATURE_PATHS);
        if per_phase[phase] >= limit {
            continue;
        }
        let record = BeliefRecord::recorded(&decision.data);
        let lead_us = snapshot_ts.saturating_sub(*spawn_ts) as u128 * 1000;
        // A decision recorded after the event cannot establish what was
        // available at spawn, even if its computation started earlier.
        let spawn_map = clock
            .and_then(|_| {
                world.decisions.iter().rev().find(|prior| {
                    prior.seq < *spawn_sequence
                        && prior.ts <= *spawn_ts
                        && prior.bot == decision.bot
                        && prior.data["map_epoch"].as_u64() == epoch
                        && prior.data["map_source"] != "oracle"
                        && prior.data["map_belief"]["paths_fitted"].is_u64()
                })
            })
            .map(|prior| PlanetMap {
                planets: BeliefRecord::recorded(&prior.data).planets,
            });
        let recorded_correction = data["residual_correction"].is_object();
        let belief = if recorded_correction {
            let prefix: Vec<_> = paths
                .iter()
                .filter(|(i, _)| {
                    world.events[*i].seq < decision.seq && world.events[*i].ts <= snapshot_ts
                })
                .take(paths_fitted as usize)
                .map(|(_, path)| path.clone())
                .collect();
            if prefix.len() != paths_fitted as usize {
                eprintln!(
                    "{}:{}: incomplete correction path prefix",
                    world.id, decision.seq
                );
                continue;
            }
            let belief = record.belief(&prefix);
            if belief.residual_correction.is_none() {
                eprintln!(
                    "{}:{}: could not reconstruct recorded correction",
                    world.id, decision.seq
                );
                continue;
            }
            belief
        } else {
            MapBelief::new(
                PlanetMap {
                    planets: record.planets,
                },
                None,
            )
        };
        let case = Case {
            paths_fitted,
            origin: origin.clone(),
            own,
            players: state
                .player_positions
                .iter()
                .map(|(&id, p)| (id, point(p)))
                .collect(),
            energy,
            truth: &truth,
            spawn_map: spawn_map.as_ref(),
            lead_us,
            belief,
        };
        let future_spawn = names
            .is_empty()
            .then(|| {
                let from = world
                    .events
                    .partition_point(|event| event.seq <= decision.seq);
                world.events[from..].iter().find_map(|event| {
                    if event.bot.as_deref().is_some_and(|bot| bot != decision.bot) {
                        return None;
                    }
                    let ServerEvent::PlayerPosition { player_id, x, y } = event.event else {
                        return None;
                    };
                    let position = Vec2::new(f64::from(x), f64::from(y));
                    (player_id != own
                        && !case.players.contains(&(player_id, position))
                        && (position.x - f64::from(origin.x))
                            .hypot(position.y - f64::from(origin.y))
                            > spawn::SPAWN_SPACING)
                        .then_some((player_id, position))
                })
            })
            .flatten();
        for repeat in 0..repeats {
            for i in 0..densities.len() {
                let density = densities[(i + count + repeat) % densities.len()];
                let rotation = count + repeat + i;
                let arms = if names.is_empty() {
                    progressive::compare(&case, rotation, density, future_spawn)
                } else {
                    compare(&case, rotation, fmm, names, density)?
                };
                writeln!(out, "{}", json!({
                "world": world.id, "bot": decision.bot, "decision_sequence": decision.seq,
                "spawn_sequence": spawn_sequence, "initial_placement": stream.first().is_some_and(|p| p.seq == *spawn_sequence),
                "repeat": repeat, "paths_fitted": paths_fitted,
                "density": density.label, "angles": density.angles, "speeds": density.speeds,
                "planet_count": case.belief.map.planets.len(), "energy": energy,
                "spawn_to_snapshot_ms": lead_us / 1000, "dispatch_clock_available": clock.is_some(),
                "belief_version": decision.data["map_belief_version"],
                "correction_rebuilt": recorded_correction, "arms": arms,
            })).map_err(|e| e.to_string())?;
            }
        }
        count += 1;
        per_phase[phase] += 1;
    }
    Ok(count)
}

type Hit = (u32, i32, i32);

struct Arm {
    name: &'static str,
    wave: Wave,
    exact_hits: BTreeSet<Hit>,
    oracle_hits: BTreeSet<Hit>,
    measurements: Value,
}

fn compare(
    case: &Case<'_>,
    rotation: usize,
    fmm: Option<&Fmm>,
    names: &[&'static str],
    density: Density,
) -> Result<Vec<Value>, String> {
    let rotation = rotation % names.len();
    let mut arms: Vec<_> = (0..names.len())
        .map(|i| run_arm(case, names[(i + rotation) % names.len()], fmm, density))
        .collect::<Result<_, _>>()?;
    arms.rotate_right(rotation);
    let direct = &arms[0];
    Ok(arms
        .iter()
        .map(|arm| {
            let mut row = arm.measurements.clone();
            row["arm"] = json!(arm.name);
            row["lost_exact_controls"] =
                json!(direct.exact_hits.difference(&arm.exact_hits).count());
            row["added_exact_controls"] =
                json!(arm.exact_hits.difference(&direct.exact_hits).count());
            row["lost_oracle_controls"] =
                json!(direct.oracle_hits.difference(&arm.oracle_hits).count());
            row["added_oracle_controls"] =
                json!(arm.oracle_hits.difference(&direct.oracle_hits).count());
            let victims = |hits: &BTreeSet<Hit>| hits.iter().map(|h| h.0).collect::<BTreeSet<_>>();
            let reference = victims(&direct.oracle_hits);
            let current = victims(&arm.oracle_hits);
            row["lost_oracle_victims"] = json!(reference.difference(&current).collect::<Vec<_>>());
            row["added_oracle_victims"] = json!(current.difference(&reference).collect::<Vec<_>>());
            row["changed_ray_terminations"] = json!(
                direct
                    .wave
                    .rays
                    .iter()
                    .zip(&arm.wave.rays)
                    .filter(|(a, b)| a.termination != b.termination)
                    .count()
            );
            row
        })
        .collect())
}

fn run_arm(
    case: &Case<'_>,
    name: &'static str,
    fmm: Option<&Fmm>,
    density: Density,
) -> Result<Arm, String> {
    let backend = match name {
        "quadtree_switch" if case.paths_fitted >= MATURE_PATHS => "quadtree",
        "quadtree_switch" => "direct",
        _ => name,
    };
    let world = WorldParameters::default();
    let mut warm_us = 0;
    let mut warm_built = 0;
    let mut cache = None;
    let mut warm_state = "not_requested";
    if backend == "warmed" {
        warm_state = "no_prior_field";
        if let Some(map) = case.spawn_map {
            let started = Instant::now();
            let mut tiles = Tiles::new(map, world);
            tiles.warm(point(&case.origin));
            warm_us = started.elapsed().as_micros();
            warm_built = tiles.counts.built;
            warm_state = if *map != case.belief.map {
                "field_changed"
            } else if warm_us > case.lead_us {
                "missed_deadline"
            } else {
                cache = Some(tiles);
                "reused"
            };
        }
    }

    let mut grid_build_us = 0;
    let mut grid_nodes = 0;
    let mut quadtree_counts = None;
    let mut quadtree_build_us = None;
    let started = Instant::now();
    let (wave, batch_stats) = if matches!(backend, "fmm" | "batch_direct") {
        let (wave, stats) = batch::build(
            &case.origin,
            &case.belief,
            world,
            density,
            if backend == "fmm" { fmm } else { None },
        )?;
        (wave, Some(stats))
    } else if backend == "quadtree" {
        let mut tree = Quadtree::new(&case.belief.map, world);
        quadtree_build_us = Some(started.elapsed().as_micros());
        let wave = Wave::build(
            case.own,
            case.origin.clone(),
            &case.belief,
            world,
            density,
            |p| tree.sample(p),
        );
        quadtree_counts = Some(tree.counts);
        (wave, None)
    } else if matches!(backend, "direct_grid" | "fmm_grid") {
        let grid = Grid::build(
            &case.belief.map,
            world,
            if backend == "fmm_grid" { fmm } else { None },
        )?;
        grid_build_us = started.elapsed().as_micros();
        grid_nodes = grid.nodes();
        let wave = Wave::build(
            case.own,
            case.origin.clone(),
            &case.belief,
            world,
            density,
            |p| grid.sample(p),
        );
        (wave, None)
    } else {
        if backend != "direct" && cache.is_none() {
            cache = Some(Tiles::new(&case.belief.map, world));
        }
        let wave = Wave::build(
            case.own,
            case.origin.clone(),
            &case.belief,
            world,
            density,
            |p| cache.as_mut().and_then(|tiles| tiles.sample(p)),
        );
        (wave, None)
    };
    let wave_us = started.elapsed().as_micros();
    let started = Instant::now();
    let shortlist = wave.shortlist(case.energy, &case.players, case.own);
    let shortlist_us = started.elapsed().as_micros();
    let settings = TargetingSettings::default();
    let confirm = |map, correction, &(victim, speed, angle): &Hit| {
        let shot = ShotObservation {
            player_id: case.own,
            velocity: f64::from(speed),
            angle_degrees: f64::from(angle) / 1000.0,
            points: vec![case.origin.clone()],
        };
        simulate_corrected_targeting_shot(
            map,
            correction,
            &shot,
            world,
            rays::HORIZON + 1,
            &case.players,
            settings.target_radius,
        )
        .ok()
        .filter(|path| path.termination == Termination::PlayerCollision(victim))
        .map(|path| path.points.len() - 1)
    };

    let started = Instant::now();
    let confirmed: Vec<_> = shortlist
        .iter()
        .filter_map(|control| {
            confirm(
                &case.belief.map,
                case.belief.residual_correction.as_ref(),
                control,
            )
            .map(|ticks| (ticks, *control))
        })
        .collect();
    let confirm_us = started.elapsed().as_micros();
    let exact_hits = confirmed.iter().map(|&(_, control)| control).collect();
    let oracle_hits: BTreeSet<_> = confirmed
        .iter()
        .map(|&(_, control)| control)
        .filter(|control| confirm(case.truth, None, control).is_some())
        .collect();
    let choice = confirmed.iter().min().map(|&(ticks, control)| {
        json!({
            "victim": control.0, "speed": control.1, "angle_millidegrees": control.2,
            "flight_ticks": ticks, "oracle_hit": oracle_hits.contains(&control),
        })
    });
    let measurements = json!({
        "wave_backend": backend,
        "wave_us": wave_us, "shortlist_us": shortlist_us, "confirm_us": confirm_us,
        "decision_work_us": wave_us + shortlist_us + confirm_us,
        "total_work_us": warm_us + wave_us + shortlist_us + confirm_us,
        "warmup_us": warm_us, "warmup_status": warm_state, "warmup_tiles_built": warm_built,
        "tiles": cache.map(|tiles| tiles.counts),
        "batch": batch_stats,
        "quadtree": quadtree_counts, "quadtree_build_us": quadtree_build_us,
        "grid_build_us": grid_build_us, "grid_nodes": grid_nodes,
        "wave_with_ready_grid_us": (grid_nodes > 0).then(|| wave_us - grid_build_us),
        "fmm_leaf_size": fmm.filter(|_| matches!(backend, "fmm" | "fmm_grid")).map(|fmm| fmm.leaf_size),
        "fmm_epsilon": fmm.filter(|_| matches!(backend, "fmm" | "fmm_grid")).map(|fmm| fmm.epsilon),
        "rays": wave.rays.len(), "segments": wave.segments, "index_entries": wave.indexed,
        "shortlisted": shortlist.len(), "exact_hits": confirmed.len(), "oracle_hits": oracle_hits.len(),
        "choice": choice,
    });
    Ok(Arm {
        name,
        wave,
        exact_hits,
        oracle_hits,
        measurements,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use einsteinbot::protocol::Planet;

    #[test]
    fn recorded_completion_after_a_new_spawn_still_uses_its_dispatch_placement() {
        let placement = |seq, ts, x| world::Ev {
            seq,
            ts,
            bot: None,
            event: ServerEvent::PlayerPosition {
                player_id: 1,
                x,
                y: 100.0,
            },
        };
        let decision = |seq, ts, clock, x, paths_fitted| world::Decision {
            seq,
            ts,
            bot: "Einstein".into(),
            data: json!({
                "bot_state": {
                    "own_id": 1, "clock_ms": clock, "player_positions": {
                        "1": {"x": x, "y": 100.0}, "2": {"x": 400.0, "y": 100.0}
                    },
                },
                "map_epoch": 1, "energy": 24.0, "map_belief": {"paths_fitted": paths_fitted, "planets": []},
            }),
        };
        let world = World {
            id: "capture:test".into(),
            truth: Vec::new(),
            start: 0,
            end_ts: i64::MAX,
            intended: Vec::new(),
            events: vec![placement(1, 100, 100.0), placement(2, 200, 200.0)],
            decisions: vec![
                decision(3, 250, 150, 100.0, 95),
                decision(4, 300, 225, 200.0, 96),
            ],
        };
        let mut output = Vec::new();
        assert_eq!(
            replay(
                &world,
                1,
                &mut output,
                None,
                usize::MAX,
                &["direct", "cold", "warmed", "quadtree_switch"],
                &[BASELINE]
            )
            .unwrap(),
            2
        );
        let rows: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows[0]["spawn_sequence"], 1);
        assert_eq!(rows[1]["spawn_sequence"], 2);
        for (row, backend) in rows.iter().zip(["direct", "quadtree"]) {
            assert_eq!(row["arms"][3]["arm"], "quadtree_switch");
            assert_eq!(row["arms"][3]["wave_backend"], backend);
        }
        // The first result was still running when the second spawn arrived.
        assert_eq!(rows[1]["arms"][2]["warmup_status"], "no_prior_field");
    }

    #[test]
    fn warming_reuses_identical_physics_and_discards_same_count_changes() {
        let map = PlanetMap {
            planets: vec![Planet {
                x: 900.0,
                y: 900.0,
                radius: 25.0,
                mass: 1000.0,
            }],
        };
        let mut case = Case {
            paths_fitted: 96,
            origin: Point { x: 100.0, y: 100.0 },
            own: 1,
            players: vec![(1, Vec2::new(100.0, 100.0)), (2, Vec2::new(280.0, 100.0))],
            energy: 24.0,
            belief: MapBelief::new(map.clone(), None),
            truth: &map,
            spawn_map: Some(&map),
            lead_us: u128::MAX,
        };
        let [direct, cold, warm] = compare(&case, 2, None, &["direct", "cold", "warmed"], BASELINE)
            .unwrap()
            .try_into()
            .unwrap();
        assert_eq!(direct["arm"], "direct");
        assert_eq!(cold["arm"], "cold");
        assert_eq!(warm["warmup_status"], "reused");
        assert_eq!(warm["choice"], cold["choice"]);
        assert_eq!(warm["oracle_hits"], cold["oracle_hits"]);
        assert_eq!(warm["choice"]["victim"], 2);
        assert!(warm["tiles"]["warmed_used"].as_u64().unwrap() > 0);

        case.belief.map.planets[0].mass += 1.0;
        let warmed = run_arm(&case, "warmed", None, BASELINE).unwrap();
        assert_eq!(warmed.measurements["warmup_status"], "field_changed");
        assert_eq!(warmed.measurements["tiles"]["warmed_used"], 0);
        assert_eq!(
            warmed.exact_hits,
            run_arm(&case, "cold", None, BASELINE).unwrap().exact_hits
        );
    }
}
