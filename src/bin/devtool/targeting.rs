//! Targeting scored on the true map (the P15/P17/P20 replay method): the policy chooses a shot
//! on a belief, the shot flies on the truth with the decision's player positions, and only a
//! real player collision counts as a hit. Truth never reaches the policy.
use crate::world::{Decision, World};
use einsteinbot::estimator::{ResidualModel, residual_correction};
use einsteinbot::in_flight::{FIRE_LATENCY_MS, FlightPaths};
use einsteinbot::map::{PlanetMap, Vec2};
use einsteinbot::protocol::{Planet, Point, ServerEvent};
use einsteinbot::simulation::{
    ShotObservation, Termination, WorldParameters, simulate_targeting_shot,
};
use einsteinbot::strategy::{BotState, MapBelief, ShotChoice, TargetingPolicy, TargetingSettings};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Instant;

pub const PLAYER_RADIUS: f64 = 4.0;
/// Energy gained per second of waiting in the replays (the server's rate, P20).
const ENERGY_RATE: f64 = 2.55;
/// Energy at which a waiting bot stops waiting (the replays' cap, P20).
const ENERGY_FULL: f64 = 52.0;
pub(super) const REPLAY_SAMPLES: usize = 2000;

/// One chosen shot flown on the truth.
#[derive(Clone, Debug, Default)]
pub struct Outcome {
    pub fired: bool,
    pub predicted_hit: bool,
    pub hit: bool,
    /// A true hit whose victim the recorded game killed (repositioned) before our impact.
    pub wasted: bool,
    pub velocity: f64,
    /// Closest approach of the true path to the predicted victim (or the nearest opponent).
    pub miss_distance: Option<f64>,
    pub wait_s: f64,
    pub choose_ms: f64,
    /// Capture replays: the fired shot's velocity and angle.
    pub shot: Option<(i32, f64)>,
    /// Capture replays: microseconds of each policy call's opponent forecast (switch on).
    pub forecast_us: Vec<u64>,
}

/// A decision situation without a recording (synthetic worlds and degradation ladders).
#[derive(Clone, Debug)]
pub struct Situation {
    pub own: u32,
    pub players: Vec<(u32, Point)>,
    pub energy: f64,
}

impl Situation {
    pub fn state(&self, history: &[ShotObservation]) -> BotState {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId {
            player_id: self.own,
        });
        for (id, p) in &self.players {
            state.observe(&ServerEvent::PlayerPosition {
                player_id: *id,
                x: p.x,
                y: p.y,
            });
        }
        for obs in history {
            state.observe(&ServerEvent::ShotFin {
                player_id: obs.player_id,
                angle: obs.angle_degrees,
                velocity: obs.velocity,
                points: obs.points.clone(),
            });
        }
        state
    }
}

/// `count` deterministic situations on a map: a shooter and three opponents clear of the
/// planets and of each other, energy 10-52.
pub fn situations(seed: u64, truth: &[Planet], count: usize) -> Vec<Situation> {
    let world = WorldParameters::default();
    let mut state = seed ^ 0x7461_7267_6574_7321;
    let mut uniform = || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    (0..count)
        .map(|_| {
            let mut players: Vec<(u32, Point)> = Vec::new();
            while players.len() < 4 {
                let p = Point {
                    x: (60.0 + (world.battlefield_width - 120.0) * uniform()) as f32,
                    y: (60.0 + (world.battlefield_height - 120.0) * uniform()) as f32,
                };
                let clear = truth
                    .iter()
                    .all(|t| (t.x - f64::from(p.x)).hypot(t.y - f64::from(p.y)) > t.radius + 15.0)
                    && players
                        .iter()
                        .all(|(_, q)| (q.x - p.x).hypot(q.y - p.y) > 80.0);
                if clear {
                    players.push((players.len() as u32 + 1, p));
                }
            }
            Situation {
                own: 1,
                players,
                energy: 10.0 + 42.0 * uniform(),
            }
        })
        .collect()
}

fn as_vec2(players: &BTreeLike) -> Vec<(u32, Vec2)> {
    players
        .iter()
        .map(|(id, p)| (*id, Vec2::new(f64::from(p.x), f64::from(p.y))))
        .collect()
}
type BTreeLike = std::collections::BTreeMap<u32, Point>;

/// Fly `choice`'s shot from the own position on the truth.
pub(super) fn fly(
    truth: &PlanetMap,
    state: &BotState,
    own: u32,
    velocity: i32,
    angle: f64,
    max_samples: usize,
) -> Option<(
    einsteinbot::simulation::PredictedTrajectory,
    Vec<(u32, Vec2)>,
)> {
    let launch = state.player_positions().get(&own).cloned()?;
    let players = as_vec2(state.player_positions());
    let shot = ShotObservation {
        player_id: own,
        angle_degrees: angle,
        velocity: f64::from(velocity),
        points: vec![launch],
    };
    let path = simulate_targeting_shot(
        truth,
        &shot,
        WorldParameters::default(),
        max_samples,
        &players,
        PLAYER_RADIUS,
    )
    .ok()?;
    Some((path, players))
}

/// Choose on the state's belief at `energy` and fly the shot on the truth (no waiting).
pub fn score_once(
    policy: &TargetingPolicy,
    truth: &PlanetMap,
    state: &BotState,
    energy: f64,
) -> Outcome {
    let started = Instant::now();
    let choice = policy.choose(state, energy);
    let ms = started.elapsed().as_secs_f64() * 1e3;
    Outcome {
        choose_ms: ms,
        ..fly_choice(truth, state, choice)
    }
}

/// Fly a chosen shot from the state's own position on the truth, against the state's players.
pub fn fly_choice(truth: &PlanetMap, state: &BotState, choice: Option<ShotChoice>) -> Outcome {
    let mut o = Outcome::default();
    let (Some(c), Some(own)) = (choice, state.own_id()) else {
        return o;
    };
    let Some((path, players)) = fly(
        truth,
        state,
        own,
        c.velocity,
        c.angle_degrees,
        REPLAY_SAMPLES,
    ) else {
        return o;
    };
    o.fired = true;
    o.predicted_hit = c.predicted_hit;
    o.velocity = f64::from(c.velocity);
    o.hit = matches!(path.termination, Termination::PlayerCollision(p) if p != own);
    o.miss_distance = miss_distance(&path.points, &players, own, c.predicted_victim, o.hit);
    o
}

pub(super) fn miss_distance(
    points: &[Point],
    players: &[(u32, Vec2)],
    own: u32,
    victim: Option<u32>,
    hit: bool,
) -> Option<f64> {
    if hit {
        return Some(0.0);
    }
    let targets: Vec<&Vec2> = players
        .iter()
        .filter(|(id, _)| *id != own && victim.is_none_or(|v| v == *id))
        .map(|(_, p)| p)
        .collect();
    targets
        .iter()
        .flat_map(|t| {
            points
                .iter()
                .skip(1)
                .map(move |p| (f64::from(p.x) - t.x).hypot(f64::from(p.y) - t.y))
        })
        .min_by(f64::total_cmp)
}

/// Totals of a set of outcomes.
pub fn summary(outcomes: &[Outcome]) -> Value {
    let fired: Vec<&Outcome> = outcomes.iter().filter(|o| o.fired).collect();
    let hits = fired.iter().filter(|o| o.hit && !o.wasted).count();
    let wasted = fired.iter().filter(|o| o.wasted).count();
    let predicted = fired.iter().filter(|o| o.predicted_hit).count();
    let energy: f64 = fired.iter().map(|o| o.velocity).sum();
    let mut misses: Vec<f64> = fired
        .iter()
        .filter(|o| !o.hit)
        .filter_map(|o| o.miss_distance)
        .collect();
    misses.sort_by(f64::total_cmp);
    let mut ms: Vec<f64> = outcomes.iter().map(|o| o.choose_ms).collect();
    ms.sort_by(f64::total_cmp);
    let q = |v: &[f64], q: f64| {
        (!v.is_empty()).then(|| v[((v.len() as f64 - 1.0) * q).round() as usize])
    };
    let n = outcomes.len().max(1) as f64;
    json!({
        "decisions": outcomes.len(),
        "fired": fired.len(),
        "true_hits": hits,
        "wasted": wasted,
        "predicted_hits": predicted,
        "energy": energy,
        "hits_per_100_energy": 100.0 * hits as f64 / energy.max(1.0),
        "hit_rate": hits as f64 / n,
        "predicted_hit_rate": predicted as f64 / n,
        // Predicted-hit rate minus true-hit rate: how much the belief overclaims.
        "overconfidence_gap": (predicted as f64 - hits as f64) / n,
        "median_miss_distance": q(&misses, 0.5),
        "wait_s": fired.iter().map(|o| o.wait_s).sum::<f64>(),
        "choose_ms_p50": q(&ms, 0.5),
        "choose_ms_p95": q(&ms, 0.95),
    })
}

/// Paired capture replays with the opponent forecast on and off (P9): how many decisions
/// changed, how the changed ones scored on the truth, and the forecast's cost per policy call.
pub fn forecast_comparison(on: &[Outcome], off: &[Outcome]) -> Value {
    assert_eq!(on.len(), off.len(), "paired replays");
    let changed: Vec<(&Outcome, &Outcome)> = on
        .iter()
        .zip(off)
        .filter(|(a, b)| (a.shot, a.wait_s) != (b.shot, b.wait_s))
        .collect();
    let count = |switch_on: bool, test: fn(&Outcome) -> bool| {
        changed
            .iter()
            .filter(|(on, off)| test(if switch_on { on } else { off }))
            .count()
    };
    let mut us: Vec<u64> = on.iter().flat_map(|o| o.forecast_us.clone()).collect();
    us.sort_unstable();
    let q = |q: f64| (!us.is_empty()).then(|| us[((us.len() as f64 - 1.0) * q).round() as usize]);
    json!({
        "changed": changed.len(),
        "changed_fired_on": count(true, |o| o.fired),
        "changed_fired_off": count(false, |o| o.fired),
        "changed_true_hits_on": count(true, |o| o.hit && !o.wasted),
        "changed_true_hits_off": count(false, |o| o.hit && !o.wasted),
        "changed_wasted_on": count(true, |o| o.wasted),
        "changed_wasted_off": count(false, |o| o.wasted),
        "forecast_calls": us.len(),
        "forecast_us_p50": q(0.5),
        "forecast_us_p95": q(0.95),
        "forecast_us_max": us.last(),
    })
}

pub(super) fn short_angle_comparison(full: &[Outcome], short: &[Outcome]) -> Value {
    assert_eq!(full.len(), short.len(), "paired replays");
    let angle_bytes = |outcomes: &[Outcome]| {
        outcomes
            .iter()
            .filter(|o| o.fired)
            .filter_map(|o| o.shot)
            .map(|(_, angle)| {
                einsteinbot::protocol::ClientCommand::SetAngle { angle }
                    .wire_line()
                    .unwrap()
                    .len()
            })
            .sum::<usize>()
    };
    let hit = |outcome: &Outcome| outcome.hit && !outcome.wasted;
    let (mut changed, mut hits_lost, mut hits_gained) = (0, 0, 0);
    for (a, b) in full.iter().zip(short) {
        changed += usize::from(a.shot != b.shot);
        hits_lost += usize::from(hit(a) && !hit(b));
        hits_gained += usize::from(!hit(a) && hit(b));
    }
    json!({
        "changed": changed,
        "angle_bytes_full": angle_bytes(full),
        "angle_bytes_short": angle_bytes(short),
        "hits_lost": hits_lost,
        "hits_gained": hits_gained,
    })
}

#[test]
fn short_angle_comparison_counts_wire_savings_and_changed_hits() {
    let shot = |angle, hit| Outcome {
        fired: true,
        hit,
        shot: Some((12, angle)),
        ..Outcome::default()
    };
    let full = [shot(-12.345, true), shot(80.55, false), shot(15.0, true)];
    let short = [shot(-12.3, false), shot(81.0, true), shot(15.0, true)];
    let report = short_angle_comparison(&full, &short);
    assert_eq!(report["changed"], 2);
    assert_eq!(report["angle_bytes_full"], 17);
    assert_eq!(report["angle_bytes_short"], 12);
    assert_eq!(report["hits_lost"], 1);
    assert_eq!(report["hits_gained"], 1);
}

/// What a recorded or replayed belief needs to be rebuilt as the live client had it.
#[derive(Clone, Debug)]
pub struct BeliefRecord {
    pub planets: Vec<Planet>,
    pub model: Option<ResidualModel>,
    /// Paths of the map the belief had fitted; `None` in captures that do not record it. The
    /// policy screens shots and ranks hits only on a belief that has it.
    pub paths_fitted: Option<usize>,
    /// From the sparse opening, which has no residual correction.
    pub sparse: bool,
}

impl BeliefRecord {
    pub fn recorded(data: &Value) -> Self {
        let belief = &data["map_belief"];
        Self {
            planets: serde_json::from_value(belief["planets"].clone()).unwrap_or_default(),
            model: serde_json::from_value(belief["residual_model"].clone()).ok(),
            paths_fitted: belief["paths_fitted"].as_u64().map(|n| n as usize),
            sparse: data["map_source"] == "sparse",
        }
    }

    /// The belief, with the residual correction of the paths it had fitted: the first
    /// `paths_fitted` of `paths`, the map's paths so far in order of arrival.
    pub fn belief(&self, paths: &[ShotObservation]) -> MapBelief {
        let map = PlanetMap {
            planets: self.planets.clone(),
        };
        let correction = if self.sparse {
            None
        } else {
            let fitted = self.paths_fitted.unwrap_or(paths.len()).min(paths.len());
            residual_correction(&map, &paths[..fitted], self.model)
                .1
                .ok()
        };
        let mut belief = MapBelief::new(map, None);
        belief.residual_correction = correction;
        belief.residual_model = self.model;
        belief.paths_fitted = self.paths_fitted;
        belief
    }
}

#[test]
fn recorded_beliefs_keep_what_the_policy_searches_with() {
    let model = json!({"scale":1e-3, "length":300.0, "white":1e-4, "total_planets":24});
    for source in ["sparse", "ordinary"] {
        let belief = BeliefRecord::recorded(&json!({
            "map_source": source,
            "map_belief": {"paths_fitted":40, "planets":[], "residual_model":model}
        }))
        .belief(&[]);
        assert_eq!(belief.paths_fitted, Some(40));
        assert_eq!(belief.residual_model.map(|m| m.length), Some(300.0));
        assert!(belief.residual_correction.is_none());
    }
}

/// Repositions per player: (time, the killer shot (shooter, begin time) when attributable).
pub type Repositions = HashMap<u32, Vec<(i64, Option<(u32, i64)>)>>;

/// A capture map's repositions and its distinct finished paths `(sequence, time, path)`.
pub fn history(world: &World) -> (Repositions, Vec<(i64, i64, ShotObservation)>) {
    let events = &world.events;
    let mut repos: Repositions = HashMap::new();
    let mut last_pos: HashMap<u32, (f32, f32)> = HashMap::new();
    let mut begins: Vec<(u32, f64, f64, i64)> = vec![];
    let mut fins: Vec<(i64, i64, ShotObservation)> = vec![];
    for (i, e) in events.iter().enumerate() {
        match &e.event {
            // Positions before the map keep `last_pos` current, so the first in-map reposition
            // can be attributed too.
            ServerEvent::PlayerPosition { player_id, x, y } if i < world.start => {
                last_pos.insert(*player_id, (*x, *y));
            }
            _ if i < world.start => {}
            ServerEvent::PlayerPosition { player_id, x, y } => {
                let old = last_pos.insert(*player_id, (*x, *y));
                let killer = old.and_then(|(ox, oy)| {
                    fins.iter()
                        .rev()
                        .take_while(|(_, fts, _)| e.ts - fts <= 300)
                        .find(|(_, _, o)| {
                            let end = o.points.last().unwrap();
                            f64::from(end.x - ox).hypot(f64::from(end.y - oy)) <= 4.5
                        })
                        .map(|(_, _, o)| {
                            let begun = begins
                                .iter()
                                .rev()
                                .find(|(p, a, v, _)| {
                                    *p == o.player_id && *a == o.angle_degrees && *v == o.velocity
                                })
                                .map_or(i64::MIN, |b| b.3);
                            (o.player_id, begun)
                        })
                });
                repos.entry(*player_id).or_default().push((e.ts, killer))
            }
            ServerEvent::ShotBegin {
                player_id,
                angle,
                velocity,
            } => begins.push((*player_id, *angle, *velocity, e.ts)),
            ev @ ServerEvent::ShotFin { .. } => {
                if let Ok(o) = ShotObservation::try_from(ev)
                    && !fins.iter().any(|(_, _, f)| *f == o)
                {
                    fins.push((e.seq, e.ts, o));
                }
            }
            _ => {}
        }
    }
    (repos, fins)
}

/// Whether `victim` is repositioned after `fire_ms` and before `impact_ms` by anything but an
/// own shot begun at or after `decided_ms` (a true hit then lands on nobody).
pub fn wasted(
    repos: &Repositions,
    victim: u32,
    own: u32,
    decided_ms: i64,
    fire_ms: i64,
    impact_ms: f64,
) -> bool {
    repos.get(&victim).is_some_and(|r| {
        r.iter().any(|(t, killer)| {
            (*t as f64) > fire_ms as f64
                && (*t as f64) < impact_ms
                && !killer.is_some_and(|(shooter, begun)| shooter == own && begun >= decided_ms)
        })
    })
}

/// Replay a capture map's recorded decisions with `settings` (P20 method). `beliefs[i]` is the
/// belief of decision `i`. Bot state comes from the recorded events; while the policy waits the
/// replay advances with the recorded game (one-second steps, energy +2.55/s, until 52). A true
/// hit whose victim the recorded game repositions before our impact by someone else's shot is
/// wasted.
pub fn replay_capture(
    world: &World,
    settings: TargetingSettings,
    beliefs: &[Option<BeliefRecord>],
    threads: usize,
) -> Vec<Outcome> {
    let events = &world.events;
    let decisions = &world.decisions;
    let truth = PlanetMap {
        planets: world.truth.clone(),
    };
    let (repos, fins) = history(world);
    // Each bot's state (shared world events and its own) at every decision.
    let mut states: HashMap<&str, (BotState, usize)> = HashMap::new();
    let mut at_decision: Vec<(BotState, usize)> = Vec::with_capacity(decisions.len());
    for d in decisions {
        let (st, cur) = states.entry(&d.bot).or_default();
        while *cur < events.len() && events[*cur].seq < d.seq {
            let e = &events[*cur];
            if e.bot.as_ref().is_none_or(|b| *b == d.bot) {
                st.observe_at(&e.event, e.ts);
            }
            *cur += 1;
        }
        at_decision.push((st.clone(), *cur));
    }
    let paths_before = |seq: i64| -> Vec<ShotObservation> {
        fins.iter()
            .filter(|(s, _, _)| *s < seq)
            .map(|(_, _, o)| o.clone())
            .collect()
    };
    let advance = |state: &BotState, bot: &str, mut cur: usize, until_ts: i64| -> BotState {
        let mut st = state.clone();
        let own = st.own_id();
        while cur < events.len() && events[cur].ts <= until_ts {
            let e = &events[cur];
            cur += 1;
            if e.bot.as_ref().is_some_and(|b| b != bot) {
                continue;
            }
            // Our recorded shots did not happen in this replay.
            if let ServerEvent::ShotBegin { player_id, .. } = &e.event
                && Some(*player_id) == own
            {
                continue;
            }
            st.observe_at(&e.event, e.ts);
        }
        st
    };
    // Beliefs with their residual corrections, built once per decision.
    let built: Vec<Option<MapBelief>> = par_map(decisions.len(), threads, |i| {
        beliefs[i]
            .as_ref()
            .map(|b| b.belief(&paths_before(decisions[i].seq)))
    });
    let run = |i: usize, flight_paths: &mut FlightPaths| -> Option<Outcome> {
        let Decision {
            ts: dts, bot, data, ..
        } = &decisions[i];
        let (st0, cur) = &at_decision[i];
        let own = st0.own_id()?;
        built[i].as_ref()?;
        let e0 = data["energy"].as_f64().unwrap_or(0.0);
        let mut o = Outcome::default();
        let mut k = 0;
        loop {
            let e = e0 + ENERGY_RATE * k as f64;
            let step_ts = dts + k * 1000;
            // The map ended while waiting: no shot in this map.
            if step_ts >= world.end_ts {
                break;
            }
            let mut st = if k == 0 {
                st0.clone()
            } else {
                advance(st0, bot, *cur, step_ts)
            };
            // The latest decision's belief at this time (the recorded game moved on).
            let latest = decisions.partition_point(|d| d.ts <= step_ts);
            let belief = (i..latest).rev().find_map(|j| built[j].as_ref())?;
            st.set_map_belief(Some(belief.clone()));
            st.set_clock_ms(step_ts);
            let mut policy_settings = settings;
            policy_settings.angle_step_degrees =
                data["angle_step_degrees"].as_u64().unwrap_or(10) as u16;
            let policy = TargetingPolicy::new(policy_settings);
            let started = Instant::now();
            let decision = policy.decide_with_flight_paths(&st, e, flight_paths);
            o.choose_ms += started.elapsed().as_secs_f64() * 1e3;
            o.forecast_us
                .extend(decision.opponent_forecast.map(|forecast| forecast.micros));
            if let Some(c) = decision.choice {
                o.shot = Some((c.velocity, c.angle_degrees));
                let Some((path, players)) = fly(
                    &truth,
                    &st,
                    own,
                    c.velocity,
                    c.angle_degrees,
                    REPLAY_SAMPLES,
                ) else {
                    break;
                };
                let fire = step_ts as f64 + FIRE_LATENCY_MS;
                let impact = fire + (path.points.len() - 1) as f64 * 1000.0 / st.step_rate();
                o.fired = true;
                o.predicted_hit = c.predicted_hit;
                o.velocity = f64::from(c.velocity);
                o.wait_s = k as f64;
                if let Termination::PlayerCollision(p) = path.termination
                    && p != own
                {
                    o.hit = true;
                    o.wasted = wasted(&repos, p, own, *dts, step_ts, impact);
                }
                o.miss_distance =
                    miss_distance(&path.points, &players, own, c.predicted_victim, o.hit);
                break;
            }
            if e >= ENERGY_FULL {
                break;
            }
            k += 1;
        }
        Some(o)
    };
    par_map_with(decisions.len(), threads, FlightPaths::default, run)
        .into_iter()
        .flatten()
        .collect()
}

/// `f(0..n)` on `threads` scoped threads, in order, with per-thread state from `init`.
fn par_map_with<S, T: Send>(
    n: usize,
    threads: usize,
    init: impl Fn() -> S + Sync,
    f: impl Fn(usize, &mut S) -> T + Sync,
) -> Vec<T> {
    let threads = threads.clamp(1, n.max(1));
    let mut out: Vec<Option<T>> = (0..n).map(|_| None).collect();
    let chunk = n.div_ceil(threads).max(1);
    std::thread::scope(|s| {
        for (t, slot) in out.chunks_mut(chunk).enumerate() {
            let init = &init;
            let f = &f;
            s.spawn(move || {
                let mut state = init();
                for (k, v) in slot.iter_mut().enumerate() {
                    *v = Some(f(t * chunk + k, &mut state));
                }
            });
        }
    });
    out.into_iter().map(|v| v.unwrap()).collect()
}

/// `f(0..n)` on `threads` scoped threads, in order.
pub fn par_map<T: Send>(n: usize, threads: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    par_map_with(n, threads, || (), |i, ()| f(i))
}

#[test]
#[ignore]
fn bench_capture_186_opponent_forecast_interleaved() {
    use einsteinbot::in_flight::predict_kills;

    let world = crate::world::load(
        "capture:186",
        4000,
        "/Users/felix/Coding/Einsteinbot/einsteinbot.sqlite3",
    )
    .unwrap();
    let (_, fins) = history(&world);
    let mut states: HashMap<&str, (BotState, usize)> = HashMap::new();
    let mut at_decision: Vec<(BotState, usize)> = Vec::with_capacity(world.decisions.len());
    for d in &world.decisions {
        let (st, cur) = states.entry(&d.bot).or_default();
        while *cur < world.events.len() && world.events[*cur].seq < d.seq {
            let e = &world.events[*cur];
            if e.bot.as_ref().is_none_or(|b| *b == d.bot) {
                st.observe_at(&e.event, e.ts);
            }
            *cur += 1;
        }
        at_decision.push((st.clone(), *cur));
    }
    let paths_before = |seq: i64| -> Vec<ShotObservation> {
        fins.iter()
            .filter(|(s, _, _)| *s < seq)
            .map(|(_, _, o)| o.clone())
            .collect()
    };
    let beliefs: Vec<Option<MapBelief>> = world
        .decisions
        .iter()
        .map(|d| {
            (!d.data["map_belief"].is_null())
                .then(|| BeliefRecord::recorded(&d.data).belief(&paths_before(d.seq)))
        })
        .collect();

    let mut fresh_seq_us = Vec::new();
    let mut cached_seq_us = Vec::new();
    let mut fresh_burst_us = Vec::new();
    let mut cached_burst_us = Vec::new();
    let settings = TargetingSettings::default();
    let mut same_belief_pairs = 0usize;
    let mut seq_cache = FlightPaths::default();
    let max_samples = settings.max_simulation_ticks;
    for (i, d) in world.decisions.iter().enumerate() {
        let Some(belief) = &beliefs[i] else { continue };
        let (st0, _) = &at_decision[i];
        if st0.own_id().is_none() {
            continue;
        }
        if i > 0
            && beliefs[i - 1]
                .as_ref()
                .is_some_and(|prev| prev.map == belief.map)
        {
            same_belief_pairs += 1;
        }
        let mut st = st0.clone();
        st.set_map_belief(Some(belief.clone()));
        st.set_clock_ms(d.ts);
        let players = as_vec2(st.player_positions());
        let all_in_flight: Vec<_> = serde_json::from_value::<
            Vec<einsteinbot::in_flight::InFlightShot>,
        >(st.diagnostic_snapshot()["in_flight"].clone())
        .unwrap();
        let others: Vec<_> = all_in_flight
            .iter()
            .filter(|s| Some(s.player_id) != st.own_id())
            .cloned()
            .collect();

        let t = Instant::now();
        let k_fresh = predict_kills(
            &belief.map,
            belief.residual_correction.as_ref(),
            &others,
            &players,
            d.ts,
            st.step_rate(),
            WorldParameters::default(),
            max_samples,
            settings.target_radius,
        );
        fresh_seq_us.push(t.elapsed().as_micros() as u64);

        let t = Instant::now();
        let k_cached = seq_cache.predict_kills(
            &belief.map,
            belief.residual_correction.as_ref(),
            &all_in_flight,
            &others,
            &players,
            d.ts,
            st.step_rate(),
            WorldParameters::default(),
            max_samples,
            settings.target_radius,
        );
        cached_seq_us.push(t.elapsed().as_micros() as u64);
        assert_eq!(k_fresh, k_cached);

        // Simulate 4 follow-up decisions (200ms, 400ms, 600ms, 800ms later) on the same belief
        // (e.g., energy waits, roster re-aims, or between estimator publications).
        for step in 1..=4_i64 {
            let now = d.ts + step * 200;
            let t = Instant::now();
            let k_f = predict_kills(
                &belief.map,
                belief.residual_correction.as_ref(),
                &others,
                &players,
                now,
                st.step_rate(),
                WorldParameters::default(),
                max_samples,
                settings.target_radius,
            );
            fresh_burst_us.push(t.elapsed().as_micros() as u64);

            let t = Instant::now();
            let k_c = seq_cache.predict_kills(
                &belief.map,
                belief.residual_correction.as_ref(),
                &all_in_flight,
                &others,
                &players,
                now,
                st.step_rate(),
                WorldParameters::default(),
                max_samples,
                settings.target_radius,
            );
            cached_burst_us.push(t.elapsed().as_micros() as u64);
            assert_eq!(k_f, k_c);
        }
    }
    let stats = |mut v: Vec<u64>| -> (u64, u64, u64, f64) {
        v.sort_unstable();
        let n = v.len();
        let q = |p: f64| v[((n as f64 - 1.0) * p).round() as usize];
        let sum: u64 = v.iter().sum();
        (q(0.5), q(0.95), *v.last().unwrap(), sum as f64 / 1000.0)
    };
    let (fp50, fp95, fmax, ftot) = stats(fresh_seq_us);
    let (cp50, cp95, cmax, ctot) = stats(cached_seq_us);
    let (bfp50, bfp95, bfmax, bftot) = stats(fresh_burst_us);
    let (bcp50, bcp95, bcmax, bctot) = stats(cached_burst_us);
    eprintln!(
        "CAPTURE_186_FORECAST (same_belief_pairs={same_belief_pairs}/290)\n\
         COLD/SEQ (belief changes): fresh p50={fp50}us p95={fp95}us max={fmax}us tot={ftot:.1}ms | cached p50={cp50}us p95={cp95}us max={cmax}us tot={ctot:.1}ms\n\
         WARM/BURST (same belief, +200..800ms): fresh p50={bfp50}us p95={bfp95}us max={bfmax}us tot={bftot:.1}ms | cached p50={bcp50}us p95={bcp95}us max={bcmax}us tot={bctot:.1}ms ({:.1}x faster)",
        bftot / bctot.max(0.001)
    );
}
