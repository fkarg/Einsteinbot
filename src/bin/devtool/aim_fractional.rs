//! Paired offline probe for sub-integer launch velocity on recorded shot menus.

use crate::{
    aim_rank::{Candidate, DispatchRoster},
    targeting::PLAYER_RADIUS,
    world,
};
use einsteinbot::{
    map::{PlanetMap, Vec2},
    protocol::Point,
    simulation::{
        PredictedTrajectory, ShotObservation, Termination, WorldParameters, simulate_targeting_shot,
    },
    strategy::TargetingSettings,
};
use serde::Serialize;
use serde_json::json;

const USAGE: &str = "Usage: devtool aim-fractional-data CAPTURE:MAP [DB]";
const ANGLE_OFFSETS: [f64; 5] = [0.0, -0.5, 0.5, -1.0, 1.0];
// Match the ordinary geometric hit score's weight for the estimated impact offset.
const IMPACT_OFFSET_TICKS: f64 = 5.0;

fn extra_speeds(seed: f64, energy: f64) -> impl Iterator<Item = (f64, f64)> {
    [-1.0, 1.0].into_iter().filter_map(move |direction| {
        let integer = seed + direction;
        let fractional = seed + direction * 0.5;
        let affordable = 2.0..=energy.min(50.0);
        (affordable.contains(&integer) && affordable.contains(&fractional))
            .then_some((integer, fractional))
    })
}

fn fly(
    map: &PlanetMap,
    roster: &DispatchRoster,
    players: &[(u32, Vec2)],
    velocity: f64,
    angle: f64,
) -> Option<PredictedTrajectory> {
    let shot = ShotObservation {
        player_id: roster.own_id,
        angle_degrees: angle,
        velocity,
        points: vec![roster.player_positions.get(&roster.own_id)?.clone()],
    };
    simulate_targeting_shot(
        map,
        &shot,
        WorldParameters::default(),
        TargetingSettings::default().max_simulation_ticks,
        players,
        PLAYER_RADIUS,
    )
    .ok()
}

#[derive(Clone, Copy)]
struct Proposed {
    velocity: f64,
    angle: f64,
    ticks: usize,
    score: f64,
}

fn proposal(
    path: &PredictedTrajectory,
    velocity: f64,
    angle: f64,
    victim: u32,
    target: &Point,
) -> Option<Proposed> {
    if path.termination != Termination::PlayerCollision(victim) {
        return None;
    }
    let [.., previous, end] = path.points.as_slice() else {
        return None;
    };
    let dx = f64::from(end.x - previous.x);
    let dy = f64::from(end.y - previous.y);
    let tx = f64::from(target.x - end.x);
    let ty = f64::from(target.y - end.y);
    let length = dx.hypot(dy);
    let offset = if length > 0.0 {
        (tx * dy - ty * dx).abs() / length
    } else {
        tx.hypot(ty)
    };
    let ticks = path.points.len() - 1;
    Some(Proposed {
        velocity,
        angle,
        ticks,
        score: ticks as f64 + IMPACT_OFFSET_TICKS * offset,
    })
}

#[derive(Default, Serialize)]
struct Totals {
    oracle_hits: usize,
    gained_vs_seed: usize,
    lost_vs_seed: usize,
    energy: f64,
    predicted_ticks: usize,
    oracle_hit_ticks: usize,
    selected_changes: usize,
}

impl Totals {
    fn record(
        &mut self,
        seed: Proposed,
        selected: Proposed,
        seed_hit: bool,
        hit_ticks: Option<usize>,
    ) {
        let hit = hit_ticks.is_some();
        self.oracle_hits += usize::from(hit);
        self.gained_vs_seed += usize::from(hit && !seed_hit);
        self.lost_vs_seed += usize::from(!hit && seed_hit);
        self.energy += selected.velocity;
        self.predicted_ticks += selected.ticks;
        self.oracle_hit_ticks += hit_ticks.unwrap_or(0);
        self.selected_changes +=
            usize::from(seed.velocity != selected.velocity || seed.angle != selected.angle);
    }
}

pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let capture = args.next().ok_or(USAGE)?;
    if capture == "--help" || capture == "-h" {
        println!("{USAGE}");
        return Ok(());
    }
    let db = args.next().unwrap_or_else(|| "einsteinbot.sqlite3".into());
    if args.next().is_some() {
        return Err(USAGE.into());
    }
    let world = world::load(&format!("capture:{capture}"), 0, &db)?;
    let truth = PlanetMap {
        planets: world.truth,
    };
    let mut baseline = Totals::default();
    let mut integer = Totals::default();
    let mut fractional = Totals::default();
    let mut candidate_decisions = 0;
    let mut compared_decisions = 0;
    let mut rejected_seeds = 0;
    let mut no_matched_extras = 0;
    let mut paired_evaluations = 0;
    let mut extra_ticks = [0; 2];
    let mut integer_verified = 0;
    let mut fractional_verified = 0;
    let mut fractional_gains = 0;
    let mut fractional_losses = 0;
    for decision in world.decisions {
        let data = decision.data;
        if !matches!(data["map_source"].as_str(), Some("online" | "sparse")) {
            continue;
        }
        let Ok(roster) = serde_json::from_value::<DispatchRoster>(data["bot_state"].clone()) else {
            continue;
        };
        let Some(energy) = data["energy"].as_f64() else {
            continue;
        };
        let Ok(candidates) =
            serde_json::from_value::<Vec<Candidate>>(data["decision"]["top_hits"].clone())
        else {
            continue;
        };
        let Some(candidate) = candidates.into_iter().find(|candidate| {
            (2..=50).contains(&candidate.velocity)
                && f64::from(candidate.velocity) <= energy
                && candidate.victim != roster.own_id
                && roster.player_positions.contains_key(&candidate.victim)
        }) else {
            continue;
        };
        let Ok(planets) = serde_json::from_value(data["map_belief"]["planets"].clone()) else {
            continue;
        };
        candidate_decisions += 1;
        let estimated = PlanetMap { planets };
        let players: Vec<_> = roster
            .player_positions
            .iter()
            .map(|(&id, p)| (id, Vec2::new(f64::from(p.x), f64::from(p.y))))
            .collect();
        let target = &roster.player_positions[&candidate.victim];
        let Some(seed) = fly(
            &estimated,
            &roster,
            &players,
            f64::from(candidate.velocity),
            candidate.angle_degrees,
        )
        .and_then(|path| {
            proposal(
                &path,
                f64::from(candidate.velocity),
                candidate.angle_degrees,
                candidate.victim,
                target,
            )
        }) else {
            rejected_seeds += 1;
            continue;
        };
        let mut selected = [seed; 2];
        let mut pairs = extra_speeds(seed.velocity, energy)
            .flat_map(|(integer_speed, fractional_speed)| {
                ANGLE_OFFSETS.into_iter().filter_map(move |offset| {
                    let angle = seed.angle + offset;
                    // This combination is classified as debris by Einsteinbot.
                    (!(integer_speed == 3.0 && angle.fract() != 0.0))
                        .then_some(([integer_speed, fractional_speed], angle))
                })
            })
            .peekable();
        if pairs.peek().is_none() {
            no_matched_extras += 1;
            continue;
        }
        compared_decisions += 1;
        for (velocities, angle) in pairs {
            paired_evaluations += 1;
            for (arm, velocity) in velocities.into_iter().enumerate() {
                let Some(path) = fly(&estimated, &roster, &players, velocity, angle) else {
                    continue;
                };
                extra_ticks[arm] += path.points.len().saturating_sub(1);
                let Some(trial) = proposal(&path, velocity, angle, candidate.victim, target) else {
                    continue;
                };
                if arm == 0 {
                    integer_verified += 1;
                } else {
                    fractional_verified += 1;
                }
                let current = &mut selected[arm];
                if trial
                    .score
                    .total_cmp(&current.score)
                    .then_with(|| trial.velocity.total_cmp(&current.velocity))
                    .is_lt()
                {
                    *current = trial;
                }
            }
        }
        // The disclosed map labels the winners after both choices are fixed.
        let oracle = |shot: Proposed| {
            let path = fly(&truth, &roster, &players, shot.velocity, shot.angle)?;
            (path.termination == Termination::PlayerCollision(candidate.victim))
                .then_some(path.points.len() - 1)
        };
        let seed_ticks = oracle(seed);
        let int_ticks = oracle(selected[0]);
        let frac_ticks = oracle(selected[1]);
        let seed_hit = seed_ticks.is_some();
        baseline.record(seed, seed, seed_hit, seed_ticks);
        integer.record(seed, selected[0], seed_hit, int_ticks);
        fractional.record(seed, selected[1], seed_hit, frac_ticks);
        fractional_gains += usize::from(frac_ticks.is_some() && int_ticks.is_none());
        fractional_losses += usize::from(frac_ticks.is_none() && int_ticks.is_some());
    }
    if compared_decisions == 0 {
        return Err(format!("{} has no comparable shot menus", world.id));
    }
    println!(
        "{}",
        json!({
            "world": world.id,
            "candidate_decisions": candidate_decisions,
            "compared_decisions": compared_decisions,
            "rejected_seeds": rejected_seeds,
            "no_matched_extras": no_matched_extras,
            "extra_evaluations_per_arm": paired_evaluations,
            "integer_extra_simulated_ticks": extra_ticks[0],
            "fractional_extra_simulated_ticks": extra_ticks[1],
            "integer_verified": integer_verified,
            "fractional_verified": fractional_verified,
            "fractional_gains_vs_integer": fractional_gains,
            "fractional_losses_vs_integer": fractional_losses,
            "baseline": baseline,
            "integer": integer,
            "fractional": fractional,
        })
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_arms_skip_a_direction_if_only_one_speed_is_affordable() {
        assert_eq!(
            extra_speeds(10.0, 10.75).collect::<Vec<_>>(),
            vec![(9.0, 9.5)]
        );
        assert_eq!(extra_speeds(2.0, 3.0).collect::<Vec<_>>(), vec![(3.0, 2.5)]);
    }

    #[test]
    fn a_fractional_shot_hitting_a_blocker_cannot_be_selected_for_the_victim() {
        let map = PlanetMap { planets: vec![] };
        let roster: DispatchRoster = serde_json::from_value(json!({
            "own_id": 1,
            "player_positions": {
                "1": {"x": 100.0, "y": 100.0},
                "2": {"x": 120.0, "y": 100.0},
                "3": {"x": 140.0, "y": 100.0}
            }
        }))
        .unwrap();
        let players = [
            (1, Vec2::new(100.0, 100.0)),
            (2, Vec2::new(120.0, 100.0)),
            (3, Vec2::new(140.0, 100.0)),
        ];
        let path = fly(&map, &roster, &players, 2.5, 0.0).unwrap();
        assert_eq!(path.termination, Termination::PlayerCollision(2));
        assert!(proposal(&path, 2.5, 0.0, 3, &roster.player_positions[&3]).is_none());
    }
}
