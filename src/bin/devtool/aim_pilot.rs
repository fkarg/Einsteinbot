//! Paired fixed-roster oracle search on synthetic maps.
use crate::targeting::{Situation, fly, situations};
use einsteinbot::estimator::synthetic_world;
use einsteinbot::map::PlanetMap;
use einsteinbot::simulation::Termination;
use einsteinbot::strategy::{BotState, MapBelief, TargetingPolicy, TargetingSettings};
use serde::Serialize;
use serde_json::json;
use std::time::Instant;

const USAGE: &str = "Usage: devtool aim-pilot SEED [SITUATIONS [ENERGY_CAP]]";
const WIDE_ANGLE_STEP: u16 = 2;

#[derive(Serialize)]
struct VerifiedShot {
    velocity: i32,
    angle_degrees: f64,
    hit_player: Option<u32>,
    impact_ticks: Option<usize>,
}

#[derive(Serialize)]
struct Arm {
    shot: Option<VerifiedShot>,
    search_ms: f64,
}

impl Arm {
    fn hit(&self) -> bool {
        self.shot
            .as_ref()
            .is_some_and(|shot| shot.hit_player.is_some())
    }
}

#[derive(Serialize)]
struct Comparison {
    default: Arm,
    wide: Arm,
}

fn wide_policy() -> TargetingPolicy {
    TargetingPolicy::new(TargetingSettings {
        angle_step_degrees: WIDE_ANGLE_STEP,
        ..TargetingSettings::default()
    })
}

fn search(
    policy: &TargetingPolicy,
    map: &PlanetMap,
    state: &BotState,
    situation: &Situation,
    max_samples: usize,
) -> Arm {
    let start = Instant::now();
    let choice = policy.choose(state, situation.energy);
    let search_ms = start.elapsed().as_secs_f64() * 1_000.0;
    let shot = choice.map(|choice| {
        let path = fly(
            map,
            state,
            situation.own,
            choice.velocity,
            choice.angle_degrees,
            max_samples,
        );
        let impact = path.and_then(|(path, _)| match path.termination {
            Termination::PlayerCollision(player) if player != situation.own => {
                Some((player, path.points.len() - 1))
            }
            _ => None,
        });
        VerifiedShot {
            velocity: choice.velocity,
            angle_degrees: choice.angle_degrees,
            hit_player: impact.map(|(player, _)| player),
            impact_ticks: impact.map(|(_, ticks)| ticks),
        }
    });
    Arm { shot, search_ms }
}

fn compare(
    map: &PlanetMap,
    situation: &Situation,
    default: &TargetingPolicy,
    wide: &TargetingPolicy,
    max_samples: usize,
    wide_first: bool,
) -> Comparison {
    let mut state = situation.state(&[]);
    state.set_map_belief(Some(MapBelief::new(map.clone(), None)));
    let run_default = || search(default, map, &state, situation, max_samples);
    let run_wide = || search(wide, map, &state, situation, max_samples);
    let (default, wide) = if wide_first {
        let wide = run_wide();
        (run_default(), wide)
    } else {
        (run_default(), run_wide())
    };
    Comparison { default, wide }
}

pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let seed = args.next().ok_or(USAGE)?;
    if seed == "--help" || seed == "-h" {
        println!("{USAGE}");
        return Ok(());
    }
    let seed = seed.parse::<u64>().map_err(|_| USAGE)?;
    let count = args
        .next()
        .as_deref()
        .unwrap_or("8")
        .parse::<usize>()
        .map_err(|_| USAGE)?;
    let energy_cap = args
        .next()
        .map(|value| value.parse::<f64>().map_err(|_| USAGE))
        .transpose()?;
    if count == 0
        || energy_cap.is_some_and(|cap| !(2.0..=52.0).contains(&cap))
        || args.next().is_some()
    {
        return Err(USAGE.into());
    }
    let (planets, _) = synthetic_world(seed, 24, 0);
    let map = PlanetMap { planets };
    let default = TargetingPolicy::default();
    let wide = wide_policy();
    let mut situations = situations(seed, &map.planets, count);
    if let Some(cap) = energy_cap {
        for case in &mut situations {
            case.energy = case.energy.min(cap);
        }
    }
    let max_samples = TargetingSettings::default().max_simulation_ticks;
    let comparisons = situations
        .iter()
        .enumerate()
        .map(|(index, case)| compare(&map, case, &default, &wide, max_samples, index % 2 == 1))
        .collect::<Vec<_>>();
    let cases = situations
        .iter()
        .zip(&comparisons)
        .map(|(case, result)| {
            json!({
                "shooter": case.own,
                "players": case.players,
                "energy": case.energy,
                "searches": result,
            })
        })
        .collect::<Vec<_>>();
    let default_only = comparisons
        .iter()
        .filter(|case| case.default.hit() && !case.wide.hit())
        .count();
    let wide_only = comparisons
        .iter()
        .filter(|case| case.wide.hit() && !case.default.hit())
        .count();
    let both = comparisons
        .iter()
        .filter(|case| case.default.hit() && case.wide.hit())
        .count();
    let report = json!({
        "seed": seed,
        "field": "oracle",
        "planets": map.planets,
        "default_angle_step_degrees": TargetingSettings::default().angle_step_degrees,
        "wide_angle_step_degrees": WIDE_ANGLE_STEP,
        "energy_cap": energy_cap,
        "max_flight_ticks": max_samples - 1,
        "hits": {
            "both": both,
            "default_only": default_only,
            "wide_only": wide_only,
            "neither": count - both - default_only - wide_only,
        },
        "cases": cases,
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use einsteinbot::protocol::Point;

    #[test]
    fn reports_verified_controls_for_both_searches_on_the_same_oracle_case() {
        let situation = Situation {
            own: 1,
            players: vec![
                (1, Point { x: 100.0, y: 100.0 }),
                (2, Point { x: 139.9, y: 100.0 }),
            ],
            energy: 2.9,
        };
        let map = PlanetMap { planets: vec![] };
        let case = compare(
            &map,
            &situation,
            &TargetingPolicy::default(),
            &wide_policy(),
            TargetingSettings::default().max_simulation_ticks,
            false,
        );

        for result in [&case.default, &case.wide] {
            let shot = result.shot.as_ref().unwrap();
            assert_eq!(shot.velocity, 2);
            assert_eq!(shot.angle_degrees, 0.0);
            assert_eq!(shot.hit_player, Some(2));
            assert_eq!(shot.impact_ticks, Some(18));
        }
    }
}
