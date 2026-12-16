//! Re-aim on the belief available at the recorded dispatch clock, after
//! timing the estimator. Hold the roster, energy and targeting settings
//! fixed. No preparation, waiting, later respawns or simulated feedback.
use crate::{
    targeting,
    world::{self, World},
};
use einsteinbot::event_store::read_target_decision;
use einsteinbot::map::PlanetMap;
use einsteinbot::simulation::Termination;
use einsteinbot::strategy::{BotState, MapBelief, TargetingPolicy, TargetingSettings};
use serde_json::{Value, json};

type Publication = (f64, MapBelief);

// Lag is additional to the estimator's actual backlog. When publications
// skip path counts, choose the newest map at least this many paths older.
fn snapshot(pubs: &[Publication], deadline: f64, lag: usize) -> Option<&Publication> {
    let available = &pubs[..pubs.partition_point(|(t, _)| *t <= deadline)];
    let cap = available.last()?.1.paths_fitted?.checked_sub(lag)?;
    available
        .iter()
        .rev()
        .find(|(_, b)| b.paths_fitted.is_some_and(|n| n <= cap))
}

pub fn report(
    world: &World,
    publications: &[Publication],
    lags: &[usize],
    threads: usize,
    db: &str,
    total: usize,
    oracle: bool,
) -> Result<Value, String> {
    let capture = world
        .id
        .split(':')
        .nth(1)
        .and_then(|id| id.parse().ok())
        .ok_or("target replay requires a capture")?;
    let db = world::open(db)?;
    let arrivals: Vec<_> = world
        .paths()
        .iter()
        .take(total)
        .map(|(i, _)| world.events[*i].ts)
        .collect();
    let start = *arrivals.first().ok_or("target replay needs paths")?;
    let mut cases = Vec::new();
    let mut skipped = 0;
    for d in &world.decisions {
        let Some(clock) = d.data["bot_state"]["clock_ms"].as_i64() else {
            skipped += 1;
            continue;
        };
        if clock < start || clock >= arrivals[total - 1] {
            continue;
        }
        let data = read_target_decision(&db, capture, d.seq).map_err(|e| e.to_string())?;
        let (Ok(state), Some(energy)) = (
            BotState::from_diagnostic_snapshot(&data["bot_state"]),
            data["energy"].as_f64(),
        ) else {
            skipped += 1;
            continue;
        };
        let Some(own) = state
            .own_id()
            .filter(|id| state.player_positions().contains_key(id))
        else {
            skipped += 1;
            continue;
        };
        cases.push((d.seq, clock, state, energy, own));
    }
    let truth = PlanetMap {
        planets: world.truth.clone(),
    };
    let exact = oracle.then(|| MapBelief::new(truth.clone(), None));
    let policy = TargetingPolicy::new(TargetingSettings::default());
    let rows = targeting::par_map(cases.len(), threads, |i| {
        let (seq, clock, state, energy, own) = &cases[i];
        let mut current = state.clone();
        let mut aim = |belief: Option<&MapBelief>| {
            current.set_map_belief(belief.cloned());
            let Some(c) = policy.choose(&current, *energy) else {
                return Value::Null;
            };
            let Some((path, players)) = targeting::fly(
                &truth,
                &current,
                *own,
                c.velocity,
                c.angle_degrees,
                targeting::REPLAY_SAMPLES,
            ) else {
                return json!({"invalid":true});
            };
            let hit = matches!(path.termination, Termination::PlayerCollision(id) if id != *own);
            let miss =
                targeting::miss_distance(&path.points, &players, *own, c.predicted_victim, hit);
            json!({
                "velocity": c.velocity, "angle": c.angle_degrees,
                "hit": hit, "ticks": path.points.len().saturating_sub(1),
                "predicted": c.predicted_hit, "miss": miss,
                "termination": format!("{:?}", path.termination)
            })
        };
        let elapsed = (clock - start) as f64;
        let mut shots = json!({});
        for &lag in lags {
            let at = snapshot(publications, elapsed, lag);
            if lag > 0 && at.is_none() {
                continue;
            }
            shots[lag.to_string()] = json!({
                "paths_fitted": at.and_then(|(_, b)| b.paths_fitted).unwrap_or(0),
                "published_ms": at.map(|p| p.0),
                "choice": aim(at.map(|p| &p.1))
            });
        }
        if let Some(b) = &exact {
            shots["oracle"] = json!({"choice":aim(Some(b))});
        }
        json!({
            "seq": seq, "ms": elapsed, "paths": arrivals.partition_point(|t| t <= clock),
            "energy": energy, "shots": shots
        })
    });
    Ok(json!({"skipped":skipped,"decisions":rows}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staleness_counts_paths_from_the_last_available_publication() {
        let map = |n| {
            let mut b = MapBelief::new(PlanetMap { planets: vec![] }, None);
            b.paths_fitted = Some(n);
            b
        };
        let pubs = [
            (1., map(1)),
            (2., map(2)),
            (3., map(2)),
            (4., map(4)),
            (5., map(5)),
        ];
        assert_eq!(snapshot(&pubs, 4., 0).unwrap().0, 4.);
        assert_eq!(snapshot(&pubs, 4., 1).unwrap().0, 3.);
        assert_eq!(snapshot(&pubs, 4., 3).unwrap().0, 1.);
        assert!(snapshot(&pubs, 4., 4).is_none());
        assert!(snapshot(&pubs, 0., 0).is_none());
    }
}
