//! Pair a paced replay with fresh fits of the exact prefixes, never charging
//! the offline searches to the timed estimator.
use crate::{
    eval,
    schedule::observe_path,
    targeting,
    world::{self, World},
};
use einsteinbot::{
    estimator::{Estimator, Settings, shot_position_rmse},
    event_store::read_target_decision,
    map::PlanetMap,
    simulation::WorldParameters,
    strategy::{BotState, MapBelief, TargetingPolicy, TargetingSettings},
};
use serde_json::{Value, json};
use std::sync::atomic::AtomicBool;

fn fit(world: &World, total: usize, mut settings: Settings) -> Vec<(MapBelief, f64)> {
    settings.slice_ceiling = None;
    settings.audit_enabled = false;
    settings.threads = 1;
    let never = AtomicBool::new(false);
    let mut estimator = Estimator::new(settings);
    let mut cursor = 0;
    let mut fits = Vec::new();
    for (i, _) in world.paths().into_iter().take(total) {
        let start = eval::cpu_seconds();
        observe_path(
            &mut estimator,
            world.events[cursor..i].iter().map(|e| &e.event),
            &world.events[i].event,
            &never,
        );
        while estimator.search_pending() || estimator.recovery_pending() {
            estimator.step(&never);
        }
        let b = estimator.belief().expect("valid completed path");
        fits.push((b.clone(), (eval::cpu_seconds() - start) * 1000.));
        cursor = i + 1;
    }
    fits
}

pub(super) fn report(
    world: &World,
    db: &str,
    settings: &Settings,
    offsets: &[u64],
    timed: &[(f64, MapBelief)],
    checkpoints: &[usize],
) -> Result<Value, String> {
    let total = offsets.len();
    let paths = world.paths();
    let start = world.events[paths[0].0].ts;
    let observations: Vec<_> = paths.into_iter().map(|(_, obs)| obs).collect();
    let truth = PlanetMap {
        planets: world.truth.clone(),
    };
    let exact = MapBelief::new(truth.clone(), None);
    let flat = MapBelief::new(PlanetMap { planets: vec![] }, None);
    let mut deep = settings.clone();
    deep.slices_per_path *= 16;
    let mut wide = deep.clone();
    wide.search.joint_refits = 3;
    wide.search.max_seeds *= 2;
    wide.search.max_candidates *= 2;
    wide.search.row_cap *= 4;
    wide.search.max_rounds *= 2;
    let fits = [
        ("settled", settings.clone()),
        ("deep", deep),
        ("wide", wide),
    ]
    .map(|(name, s)| (name, fit(world, total, s)));
    let mut scores = Vec::new();
    for &n in checkpoints.iter().filter(|&&n| n > 0 && n < total) {
        let mut row = json!({"paths":n,"deadline_ms":offsets[n]});
        let paced = timed
            .iter()
            .rev()
            .find(|(t, _)| *t <= offsets[n] as f64)
            .map_or(&flat, |p| &p.1);
        for (name, b) in [("paced", paced)]
            .into_iter()
            .chain(fits.iter().map(|(name, f)| (*name, &f[n - 1].0)))
        {
            let mut score = eval::score_map(world, &b.map.planets, &observations[..n]);
            score["fitted"] = json!(b.paths_fitted);
            score["future_rmse"] = json!(
                observations
                    .iter()
                    .skip(n)
                    .take(8)
                    .map(
                        |obs| shot_position_rmse(&b.map, obs, WorldParameters::default())
                            .ok()
                            .flatten()
                    )
                    .collect::<Vec<_>>()
            );
            row[name] = score;
        }
        for (name, f) in &fits {
            row[name]["cpu_ms"] = json!(f[..n].iter().map(|p| p.1).sum::<f64>());
        }
        scores.push(row);
    }
    let mut decisions = Vec::new();
    let policy = TargetingPolicy::new(TargetingSettings {
        angle_step_degrees: 8,
        ..Default::default()
    });
    if world.is_capture() {
        let id = world
            .id
            .split(':')
            .nth(1)
            .and_then(|s| s.parse().ok())
            .ok_or("missing capture id")?;
        let db = world::open(db)?;
        for d in &world.decisions {
            let Some(clock) = d.data["bot_state"]["clock_ms"].as_i64() else {
                continue;
            };
            let elapsed = clock - start;
            let n = offsets.partition_point(|&ms| (ms as i64) <= elapsed);
            if n == 0 || n >= total {
                continue;
            }
            let data = read_target_decision(&db, id, d.seq).map_err(|e| e.to_string())?;
            let mut state = BotState::from_diagnostic_snapshot(&data["bot_state"])
                .map_err(|e| e.to_string())?;
            let energy = data["energy"].as_f64().ok_or("missing energy")?;
            let mut row = json!({"seq":d.seq,"paths":n});
            let paced = timed
                .iter()
                .rev()
                .find(|(t, _)| *t <= elapsed as f64)
                .map(|p| &p.1);
            let mut aim = |b: Option<&MapBelief>| {
                state.set_map_belief(b.cloned());
                let o = targeting::fly_choice(&truth, &state, policy.choose(&state, energy));
                json!({"hit":o.hit,"fired":o.fired,"v":o.velocity,"fitted":b.and_then(|b|b.paths_fitted)})
            };
            row["paced"] = aim(paced);
            row["oracle"] = aim(Some(&exact));
            for (name, f) in &fits {
                row[*name] = aim(Some(&f[n - 1].0));
                if n + 15 <= total {
                    row[format!("{name}_later")] = aim(Some(&f[n + 14].0));
                }
            }
            decisions.push(row);
        }
    }
    Ok(json!({"scores":scores,"decisions":decisions}))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disclosure_and_future_paths_cannot_change_a_prefix_fit() {
        let mut world = crate::world::load("synth:7001", 5, "").unwrap();
        let a = fit(&world, 5, Settings::default());
        let index = world.paths()[3].0;
        world.events.truncate(index);
        world.truth.clear();
        let b = fit(&world, 3, Settings::default());
        assert_eq!(b.len(), 3);
        assert!(!a[2].0.map.planets.is_empty());
        for (i, (belief, _)) in b.iter().enumerate() {
            assert_eq!(belief.paths_fitted, Some(i + 1));
            assert_eq!(belief.map, a[i].0.map);
        }
    }
}
