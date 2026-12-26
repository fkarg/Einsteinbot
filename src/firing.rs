//! Firing control (P6): when to search, when to send a shot and when to ask for energy.
//!
//! Server step order (NewtonWars `main.c`: `stepNetwork`, then `stepSimulation`): a step first
//! reads every complete input line (an energy request is answered with the energy at that moment,
//! an angle line arms the shot), then fires an armed shot if `energy >= velocity` (deducting the
//! velocity), then adds `rate / 60`, capped at the limit. A shot armed before it is affordable
//! stays pending and fires on the first step with enough energy; death and a new map drop it
//! (energy 20); a new angle or velocity replaces it. Energy reached by the end-of-step increment
//! of step N therefore fires at step N + 1.
//!
//! [`StepClock`] maps local arrival times to server step indices. Energy replies and own
//! `ShotBegin`s of armed shots anchor it; steps run at exactly 1000/60 ms where the server is
//! pinned to 60 Hz (detected), otherwise the period is measured and every anchor re-anchors.
//! [`EnergyLedger`] repeats the server's double arithmetic from a reply's exact value, so the
//! first affordable step of a velocity is exact while nothing unseen changed our energy.
//! [`FiringController`] is the pure core of firing control: it takes events and time and says
//! when a search is wanted (with which energy), when a held shot is due to be sent (so that it
//! arrives at most `lead` ticks before its first affordable step), when to poll energy, and when
//! the session should wake next. Socket I/O, the targeting worker and the fire-time check stay in
//! the session (`client.rs`).

use crate::players::{ENERGY_LIMIT, SPAWN_ENERGY};
use crate::strategy::EnergyOutlook;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Server step length where the step loop is pinned to 60 Hz (upstream `main.c`).
pub const PINNED_STEP_MS: f64 = 1000.0 / 60.0;
/// D9: a shot is sent so it arrives this many ticks before its first affordable step, never more.
pub const MAX_ARM_LEAD_TICKS: i64 = 2;
/// A measured period this close to 1000/60 ms is taken as the pinned 60 Hz clock.
const PINNED_TOLERANCE: f64 = 0.003;
/// Anchors this many steps apart measure the period.
const PERIOD_MIN_STEPS: i64 = 300;
const ANCHOR_HISTORY: Duration = Duration::from_secs(10);
/// Without a pinned clock only recent anchors place the step boundaries (E2: the remote period
/// drifts by a step within 2-5 s).
const UNPINNED_REFERENCE_WINDOW: Duration = Duration::from_secs(2);
/// Search energy looks this far ahead, so a shot that becomes affordable soon competes with the
/// cheap shots affordable now (ranked by wait plus flight ticks).
pub const HORIZON_TICKS: i64 = 60;
/// A search for a held shot's refresh starts this long before the shot is due to be sent.
pub const SEARCH_LEAD: Duration = Duration::from_millis(100);
/// After a search without a shot, search again once the horizon energy rose by this much...
const ENERGY_STEP: f64 = 1.0;
/// ...or after this long.
const RESCORE_TIMEOUT: Duration = Duration::from_secs(1);
/// An armed shot whose `ShotBegin` is this many ticks overdue asks for a poll; twice as late
/// it is given up (the session searches again).
const ARMED_OVERDUE_TICKS: i64 = 30;
const FAST_POLL: Duration = Duration::from_millis(250);
const MIN_POLL_SPACING: Duration = Duration::from_millis(100);
const POLL_REPLY_TIMEOUT: Duration = Duration::from_secs(1);
const PERIODIC_POLL: Duration = Duration::from_secs(5);
const TIGHT_PERIODIC_POLL: Duration = Duration::from_secs(15);
/// Without a pinned clock, a held shot due within `PRESEND_POLL` asks for a poll when the
/// latest anchor would be older than `PRESEND_ANCHOR_AGE` at the send.
const PRESEND_POLL: Duration = Duration::from_millis(400);
const PRESEND_ANCHOR_AGE: Duration = Duration::from_millis(1500);
const FIXED_POLL: Duration = Duration::from_secs(1);
const TIGHT_FIXED_POLL: Duration = Duration::from_secs(3);
/// The step rate measured from flights replaces the clock's period beyond this disagreement;
/// arrival jitter alone moves their average by less.
const FLIGHT_RATE_TOLERANCE: f64 = 0.05;
/// Affordability is searched at most this many steps ahead.
const MAX_LOOKAHEAD_STEPS: i64 = 60 * 60;

fn shifted(base: Instant, ms: f64) -> Instant {
    let offset = Duration::from_secs_f64(ms.abs() / 1000.0);
    if ms >= 0.0 {
        base + offset
    } else {
        base.checked_sub(offset).unwrap_or(base)
    }
}

fn signed_ms(at: Instant, base: Instant) -> f64 {
    if at >= base {
        (at - base).as_secs_f64() * 1000.0
    } else {
        -(base - at).as_secs_f64() * 1000.0
    }
}

/// Server step index of local arrival times.
#[derive(Clone, Debug)]
pub struct StepClock {
    /// Arrival time of a message sent in a known step, oldest first, with its chain: steps of
    /// one chain are counted from each other (energy, armed shots); a step the clock labelled
    /// itself starts a new chain, since it may be off by one from the previous one.
    anchors: VecDeque<(Instant, i64, u64)>,
    chain: u64,
    period_ms: f64,
    pinned: bool,
    /// The period was measured (not the assumed 1000/60 ms).
    measured: bool,
    /// The period comes from flights, until a chain measures it again.
    from_flights: bool,
}

impl Default for StepClock {
    fn default() -> Self {
        Self {
            anchors: VecDeque::new(),
            chain: 0,
            period_ms: PINNED_STEP_MS,
            pinned: false,
            measured: false,
            from_flights: false,
        }
    }
}

impl StepClock {
    /// A message sent in `step` arrived at `at`. `counted` steps were counted from an earlier
    /// anchor (energy, an armed shot); others were labelled by this clock and start a new chain.
    /// Only a chain measures the period: clock labels would just repeat the assumed one.
    pub fn anchor(&mut self, at: Instant, step: i64, counted: bool) {
        if !counted {
            self.chain += 1;
        }
        self.anchors.push_back((at, step, self.chain));
        while self.anchors.len() > 2 && at.duration_since(self.anchors[0].0) > ANCHOR_HISTORY {
            self.anchors.pop_front();
        }
        let chain = self.chain;
        let Some(&(first_at, first_step, _)) = self.anchors.iter().find(|anchor| anchor.2 == chain)
        else {
            return;
        };
        if step - first_step >= PERIOD_MIN_STEPS {
            self.measured = true;
            self.from_flights = false;
            let measured = signed_ms(at, first_at) / (step - first_step) as f64;
            self.pinned = (measured / PINNED_STEP_MS - 1.0).abs() < PINNED_TOLERANCE;
            self.period_ms = if self.pinned {
                PINNED_STEP_MS
            } else {
                measured
            };
        }
    }

    /// Follow the step rate measured from flights. Kills and deaths break the energy chains, so
    /// in a match a server that slows down is often seen by flights only.
    fn follow_flights(&mut self, steps_per_second: f64) {
        let period_ms = 1000.0 / steps_per_second;
        if self.from_flights || (period_ms / self.period_ms - 1.0).abs() > FLIGHT_RATE_TOLERANCE {
            self.from_flights = true;
            self.pinned = false;
            self.period_ms = period_ms;
        }
    }

    pub fn anchored(&self) -> bool {
        !self.anchors.is_empty()
    }

    pub fn pinned(&self) -> bool {
        self.pinned
    }

    pub fn period_ms(&self) -> f64 {
        self.period_ms
    }

    pub fn latest_anchor(&self) -> Option<Instant> {
        self.anchors.back().map(|&(at, _, _)| at)
    }

    /// The recent anchor that arrived earliest relative to its step: arrival delay is never
    /// negative, so it places the step boundaries best.
    fn reference(&self) -> Option<(Instant, i64)> {
        let &(last_at, last_step, _) = self.anchors.back()?;
        let window = if self.pinned {
            ANCHOR_HISTORY
        } else {
            UNPINNED_REFERENCE_WINDOW
        };
        let lateness = |&(at, step): &(Instant, i64)| {
            signed_ms(at, last_at) - (step - last_step) as f64 * self.period_ms
        };
        self.anchors
            .iter()
            .map(|&(at, step, _)| (at, step))
            .filter(|(at, _)| last_at.duration_since(*at) <= window)
            .min_by(|a, b| lateness(a).total_cmp(&lateness(b)))
    }

    /// Fractional step whose messages arrive at `at`.
    pub fn step_at(&self, at: Instant) -> Option<f64> {
        let (reference_at, reference_step) = self.reference()?;
        Some(reference_step as f64 + signed_ms(at, reference_at) / self.period_ms)
    }

    /// When the messages of `step` arrive.
    pub fn time_of(&self, step: i64) -> Option<Instant> {
        let (reference_at, reference_step) = self.reference()?;
        Some(shifted(
            reference_at,
            (step - reference_step) as f64 * self.period_ms,
        ))
    }

    /// The first step whose input the server has not read yet at `at`.
    pub fn next_step(&self, at: Instant) -> Option<i64> {
        Some(self.step_at(at)?.floor() as i64 + 1)
    }

    /// The step a message arriving at `at` was sent in. Arrival delay is not negative relative
    /// to the earliest anchor, so this rounds down (a quarter step of slack for the reference's
    /// own delay); rounding to nearest would count a reply delayed by half a step a step late.
    pub fn sent_step(&self, at: Instant) -> Option<i64> {
        Some((self.step_at(at)? + 0.25).floor() as i64)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Anchor {
    step: i64,
    energy: f64,
}

/// Own energy per server step, counted locally from an exact reply.
#[derive(Clone, Debug, Default)]
pub struct EnergyLedger {
    /// `rate / 60` once learned exactly.
    per_step: Option<f64>,
    /// Energy when the server reads the input of `step` (before that step's shot).
    anchor: Option<Anchor>,
    /// The anchor is a reply and every change since is known (no death estimate, no kill).
    exact: bool,
    /// Own shots fired since the anchor: step and velocity.
    shots: Vec<(i64, f64)>,
}

impl EnergyLedger {
    pub fn per_step(&self) -> Option<f64> {
        self.per_step
    }

    pub fn exact(&self) -> bool {
        self.exact
    }

    fn advance(&self, energy: &mut f64, step: i64, per_step: f64) {
        for &(at, velocity) in &self.shots {
            if at == step {
                *energy -= velocity;
            }
        }
        *energy += per_step;
        if *energy > ENERGY_LIMIT {
            *energy = ENERGY_LIMIT;
        }
    }

    /// Energy when the server reads the input of `step`. Without a learned rate this is the
    /// anchor minus the shots since (a lower bound).
    pub fn energy_at(&self, step: i64) -> Option<f64> {
        let anchor = self.anchor?;
        let mut energy = anchor.energy;
        let Some(per_step) = self.per_step else {
            return Some(energy - self.shots.iter().map(|shot| shot.1).sum::<f64>());
        };
        for n in anchor.step..step {
            self.advance(&mut energy, n, per_step);
        }
        Some(energy)
    }

    /// The first step from `from` on at which an armed shot of `velocity` fires; `None` when
    /// not known (no anchor, or no rate and not affordable yet).
    pub fn first_affordable(&self, velocity: f64, from: i64) -> Option<i64> {
        let anchor = self.anchor?;
        let start = from.max(anchor.step);
        let Some(per_step) = self.per_step else {
            return (self.energy_at(start)? >= velocity).then_some(start);
        };
        let mut energy = anchor.energy;
        let mut step = anchor.step;
        loop {
            if step >= start && energy >= velocity {
                return Some(step);
            }
            if step - start > MAX_LOOKAHEAD_STEPS {
                return None;
            }
            self.advance(&mut energy, step, per_step);
            step += 1;
        }
    }

    /// A reply read in `step`. Returns the energy the ledger predicted there, when exact.
    fn reply(&mut self, step: i64, energy: f64) -> Option<f64> {
        let predicted = self
            .exact
            .then(|| self.energy_at(step))
            .flatten()
            .filter(|_| self.per_step.is_some());
        self.anchor = Some(Anchor { step, energy });
        self.shots.retain(|&(at, _)| at >= step);
        self.exact = true;
        predicted
    }

    fn shot(&mut self, step: i64, velocity: f64) {
        // A shot reported after a reply cannot have fired before that reply's step.
        let step = self.anchor.map_or(step, |anchor| step.max(anchor.step));
        self.shots.push((step, velocity));
    }

    /// Spawn energy from `step` on (death, new map): exact only once a reply confirms it.
    fn reset(&mut self, step: i64) {
        self.anchor = Some(Anchor {
            step,
            energy: SPAWN_ENERGY,
        });
        self.shots.clear();
        self.exact = false;
    }
}

/// Candidate rates (`rate`, steps) that turn `from` into `to` in steps consistent with
/// `elapsed_ms`, repeating the server's per-step addition. Rates are multiples of 0.1 (server
/// configuration values); integer rates first, then by distance from the nominal step count.
fn rate_candidates(
    from: f64,
    to: f64,
    spent: f64,
    elapsed_ms: f64,
    step_ms: f64,
) -> Vec<(f64, i64)> {
    let gained = to - from + spent;
    let nominal = elapsed_ms / step_ms;
    if gained <= 0.0 || nominal < 3.0 {
        return Vec::new();
    }
    let mut candidates = Vec::new();
    let lowest = ((0.4 * nominal).floor() as i64).max(1);
    let highest = (1.15 * nominal).ceil() as i64 + 1;
    for steps in lowest..=highest {
        let rate = 60.0 * gained / steps as f64;
        let snapped = (rate * 10.0).round() / 10.0;
        if snapped <= 0.0 || (rate - snapped).abs() > 1e-6 * snapped.max(1.0) {
            continue;
        }
        let per_step = snapped / 60.0;
        let mut energy = from - spent;
        for _ in 0..steps {
            energy += per_step;
        }
        if (energy - to).abs() < 1e-7 {
            candidates.push((snapped, steps));
        }
    }
    candidates.sort_by(|a, b| {
        (a.0.fract() != 0.0).cmp(&(b.0.fract() != 0.0)).then(
            (a.1 as f64 - nominal)
                .abs()
                .total_cmp(&(b.1 as f64 - nominal).abs()),
        )
    });
    candidates
}

/// The previous reply, for learning the rate from consecutive replies.
#[derive(Clone, Copy, Debug)]
struct LastReply {
    at: Instant,
    step: i64,
    energy: f64,
    /// Own shot velocities since (their steps are not needed to learn the rate).
    spent: f64,
    /// A death, new map or kill since: the pair says nothing about the rate.
    disturbed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    Start,
    OwnShot,
    Placed,
    MapReset,
    Roster,
    OwnProjectile,
    Energy,
    Timeout,
    Refresh,
    Reaim,
    Retry,
}

#[derive(Clone, Copy, Debug)]
struct Rescore {
    since: Instant,
    trigger: Trigger,
}

/// A search the controller wants now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SearchRequest {
    /// When the search became wanted (its trigger, or the first anchor).
    pub requested_at: Instant,
    /// Search velocities up to this energy (the ledger `HORIZON_TICKS` ahead).
    pub energy: f64,
    /// Energy now and its growth per step, for the wait term of the ranking.
    pub outlook: Option<EnergyOutlook>,
    pub trigger: Trigger,
}

/// How a held shot will be sent: the step it fires on and the step it is sent in.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct FirePlan {
    pub velocity: f64,
    /// First step with enough energy, from the ledger.
    pub affordable_step: i64,
    /// The latest step whose messages had arrived when the shot was planned (sent, for the plan
    /// the session sends with).
    pub send_step: i64,
    pub lead_ticks: i64,
    /// The shot waits on the server for energy (sent before it was affordable).
    pub energy_limited: bool,
    pub ledger_exact: bool,
    pub per_step: Option<f64>,
    pub clock_pinned: bool,
    pub period_ms: f64,
    /// Before the step period is measured the clock may run at the wrong speed: the shot is
    /// sent only once a reply shows it affordable (polled for from the predicted send time).
    pub awaits_reply: bool,
}

/// One own shot fired, for the `shot_fired` diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct ShotRecord {
    pub velocity: f64,
    /// Fire step estimated from the `ShotBegin` arrival on the clock before it re-anchors.
    pub fire_step: i64,
    /// The plan the shot was sent with; `None` when the controller did not send it.
    pub plan: Option<FirePlan>,
    /// Fire step minus planned first affordable step.
    pub lateness_ticks: Option<i64>,
    pub sent_to_fire_ms: Option<f64>,
    /// From the search request for this control to the matching ShotBegin receipt.
    pub aim_request_to_fire_ms: Option<f64>,
    /// From the most recent energy reply at send time to the matching ShotBegin receipt.
    pub energy_reply_to_fire_ms: Option<f64>,
    /// The armed shot went stale before it fired (and was not replaced).
    pub stale: bool,
}

/// One energy reply checked against the ledger, for the `energy_reply` diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct ReplyRecord {
    pub energy: f64,
    pub step: i64,
    /// The step came from the energy (exact ledger), not from the clock.
    pub step_from_energy: bool,
    pub predicted: Option<f64>,
    pub residual: Option<f64>,
    pub rate: Option<f64>,
    pub clock_pinned: bool,
    pub period_ms: f64,
}

pub struct Held<T> {
    pub payload: T,
    velocity: f64,
    /// When the search result arrived.
    pub received: Instant,
    max_age: Duration,
    refreshing: bool,
}

#[derive(Clone, Copy, Debug)]
struct Armed {
    plan: FirePlan,
    angle_degrees: f64,
    sent_at: Instant,
    aim_requested_at: Instant,
    energy_received_at: Option<Instant>,
    stale: bool,
}

impl Armed {
    /// The `ShotBegin` of this shot (the server echoes the sent controls).
    fn launched(&self, velocity: f64, angle_degrees: f64) -> bool {
        self.plan.velocity == velocity && (self.angle_degrees - angle_degrees).abs() < 1e-6
    }
}

enum Phase<T> {
    Idle,
    Held(Held<T>),
    Armed(Armed),
}

/// What a finished search found.
pub enum SearchOutcome<T> {
    Shot {
        payload: T,
        velocity: f64,
        angle_degrees: f64,
        /// The shot must be sent within this age of its search, or it is searched again first.
        max_age: Duration,
    },
    /// No shot (a wait reason).
    Wait,
    /// The session rejected the result; search again.
    Discarded,
}

/// What to do with a search result.
pub enum SearchAction<T> {
    None,
    /// Replace the stale armed shot now with this one (it fires on its first affordable step).
    Replace(T, FirePlan),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PollPolicy {
    /// The firing controller's sparse schedule.
    Ledger,
    /// Every second (every three while the byte budget is tight): passive and dummy sessions.
    Fixed,
}

#[derive(Clone, Copy, Debug, Default)]
struct Polls {
    last_sent: Option<Instant>,
    outstanding: Option<Instant>,
    asap: bool,
}

pub struct FiringController<T> {
    clock: StepClock,
    ledger: EnergyLedger,
    rate_learning: Option<f64>,
    rate_mismatches: u32,
    last_reply: Option<LastReply>,
    first_anchor: Option<Instant>,
    placed: bool,
    phase: Phase<T>,
    rescore: Option<Rescore>,
    /// The last search found no shot: when, and at which search energy.
    waited: Option<(Instant, f64)>,
    searching: bool,
    polls: Polls,
    policy: PollPolicy,
    tight: bool,
    lead_ticks: i64,
    /// Server steps per second measured from shot lengths, when known (`BotState::step_rate`).
    step_rate_hint: Option<f64>,
    /// Steps per second implied by the reply pair that confirmed the learned rate.
    learned_step_rate: Option<f64>,
    /// An armed shot that went stale while its re-aim replacement is held.
    stale_armed: Option<Armed>,
}

impl<T> FiringController<T> {
    pub fn new(now: Instant, policy: PollPolicy, lead_ticks: i64) -> Self {
        Self {
            clock: StepClock::default(),
            ledger: EnergyLedger::default(),
            rate_learning: None,
            rate_mismatches: 0,
            last_reply: None,
            first_anchor: None,
            placed: true,
            phase: Phase::Idle,
            rescore: Some(Rescore {
                since: now,
                trigger: Trigger::Start,
            }),
            waited: None,
            searching: false,
            polls: Polls::default(),
            policy,
            tight: false,
            lead_ticks: lead_ticks.clamp(0, MAX_ARM_LEAD_TICKS),
            step_rate_hint: None,
            learned_step_rate: None,
            stale_armed: None,
        }
    }

    pub fn clock(&self) -> &StepClock {
        &self.clock
    }

    pub fn ledger(&self) -> &EnergyLedger {
        &self.ledger
    }

    pub fn holding(&self) -> bool {
        matches!(self.phase, Phase::Held(_))
    }

    pub(crate) fn armed(&self) -> bool {
        matches!(self.phase, Phase::Armed(_))
    }

    /// Ask for a search; the latest trigger labels it.
    fn request(&mut self, now: Instant, trigger: Trigger) {
        self.waited = None;
        self.rescore = Some(Rescore {
            since: self.rescore.map_or(now, |pending| pending.since.min(now)),
            trigger,
        });
    }

    /// When to send a shot of `velocity` so it arrives `lead_ticks` before its first affordable
    /// step (a message sent while the server waits for step `n`'s input is read in step `n`), and
    /// at once when that time has passed.
    fn plan(&self, velocity: f64, now: Instant) -> Option<(Instant, FirePlan)> {
        let next = self.clock.next_step(now)?;
        let affordable = self.ledger.first_affordable(velocity, next)?;
        let send_at = self.clock.time_of(affordable - self.lead_ticks)?;
        // The last reply's energy (minus shots since) is a lower bound whatever the clock says.
        let confirmed = self.clock.measured
            || self.ledger.anchor.is_some_and(|anchor| {
                anchor.energy - self.ledger.shots.iter().map(|shot| shot.1).sum::<f64>() >= velocity
            });
        let plan = FirePlan {
            velocity,
            affordable_step: affordable,
            send_step: (self.clock.step_at(now)? + 1e-6).floor() as i64,
            lead_ticks: self.lead_ticks,
            energy_limited: affordable > next,
            ledger_exact: self.ledger.exact,
            per_step: self.ledger.per_step,
            clock_pinned: self.clock.pinned,
            period_ms: self.clock.period_ms,
            awaits_reply: !confirmed,
        };
        Some((send_at, plan))
    }

    fn held_send_at(&self, now: Instant) -> Option<Instant> {
        match &self.phase {
            Phase::Held(held) => self.plan(held.velocity, now).map(|(at, _)| at),
            _ => None,
        }
    }

    fn outlook(&self, next: i64) -> Option<EnergyOutlook> {
        Some(EnergyOutlook {
            energy: self.ledger.energy_at(next)?,
            per_step: self.ledger.per_step?,
        })
    }

    fn search_energy(&self, now: Instant) -> Option<f64> {
        let next = self.clock.next_step(now)?;
        let horizon = if self.ledger.per_step.is_some() {
            next + HORIZON_TICKS
        } else {
            next
        };
        self.ledger.energy_at(horizon)
    }

    /// When the last search without a shot is repeated: the horizon energy rose by
    /// `ENERGY_STEP`, or `RESCORE_TIMEOUT` passed.
    fn waited_due(&self, now: Instant) -> Option<(Instant, Trigger)> {
        let (at, energy) = self.waited?;
        let timeout = at + RESCORE_TIMEOUT;
        let energy_due = self
            .clock
            .next_step(now)
            .and_then(|next| self.ledger.first_affordable(energy + ENERGY_STEP, next))
            .and_then(|step| self.clock.time_of(step - HORIZON_TICKS));
        match energy_due {
            Some(due) if due < timeout => Some((due.max(at), Trigger::Energy)),
            _ => Some((timeout, Trigger::Timeout)),
        }
    }

    fn refresh_due(&self, now: Instant) -> Option<Instant> {
        let Phase::Held(held) = &self.phase else {
            return None;
        };
        let send_at = self.held_send_at(now)?;
        (!held.refreshing
            && send_at.max(now).saturating_duration_since(held.received) > held.max_age)
            .then(|| send_at.checked_sub(SEARCH_LEAD).unwrap_or(send_at))
    }

    /// The search wanted now, if any. The session starts it
    /// only when the targeting worker is idle.
    pub fn search_request(&self, now: Instant) -> Option<SearchRequest> {
        if self.searching || !self.placed || !self.clock.anchored() {
            return None;
        }
        let (since, trigger) = match &self.phase {
            Phase::Armed(armed) if armed.stale => {
                let rescore = self.rescore?;
                (rescore.since, Trigger::Reaim)
            }
            Phase::Armed(_) => return None,
            Phase::Held(_) => {
                let due = self.refresh_due(now)?;
                if now < due {
                    return None;
                }
                (due, Trigger::Refresh)
            }
            Phase::Idle => match self.rescore {
                Some(rescore) => (rescore.since, rescore.trigger),
                None => {
                    let (due, trigger) = self.waited_due(now)?;
                    if now < due {
                        return None;
                    }
                    (due, trigger)
                }
            },
        };
        let next = self.clock.next_step(now)?;
        Some(SearchRequest {
            requested_at: self.first_anchor.map_or(since, |first| since.max(first)),
            energy: self.search_energy(now)?,
            outlook: self.outlook(next),
            trigger,
        })
    }

    pub fn search_started(&mut self) {
        self.searching = true;
        self.rescore = None;
        if let Phase::Held(held) = &mut self.phase {
            held.refreshing = true;
        }
    }

    pub fn search_finished(&mut self, now: Instant, outcome: SearchOutcome<T>) -> SearchAction<T> {
        self.searching = false;
        match outcome {
            SearchOutcome::Shot {
                payload,
                velocity,
                angle_degrees,
                max_age,
            } => {
                if let Phase::Armed(armed) = &mut self.phase {
                    if armed.launched(velocity, angle_degrees) {
                        // The re-aim confirms the pending shot: a replacement with the same
                        // controls could fire as a second shot after the original.
                        armed.stale = false;
                        return SearchAction::None;
                    }
                    if !armed.stale {
                        return SearchAction::None;
                    }
                }
                if let Phase::Armed(armed) = self.phase {
                    if let Some((send_at, plan)) = self.plan(velocity, now)
                        && send_at <= now
                        && !plan.awaits_reply
                    {
                        // Its own ShotBegin may still arrive before the replacement is read.
                        self.stale_armed = Some(armed);
                        return SearchAction::Replace(payload, plan);
                    }
                    // Hold the replacement: sent on its own schedule (never early), it replaces
                    // the stale pending shot unless that fires first.
                    self.stale_armed = Some(armed);
                }
                self.waited = None;
                self.phase = Phase::Held(Held {
                    payload,
                    velocity,
                    received: now,
                    max_age,
                    refreshing: false,
                });
            }
            SearchOutcome::Wait => {
                if !matches!(self.phase, Phase::Armed(_)) {
                    self.phase = Phase::Idle;
                    self.waited = self.search_energy(now).map(|energy| (now, energy));
                }
            }
            SearchOutcome::Discarded => match &mut self.phase {
                Phase::Armed(armed) if !armed.stale => {}
                Phase::Held(held) => held.refreshing = false,
                _ => self.request(now, Trigger::Retry),
            },
        }
        SearchAction::None
    }

    /// The held shot, once it is due to be sent, with its plan. The session runs the fire-time
    /// check and reports `sent`, `rejected` or `deferred`.
    pub fn take_due(&mut self, now: Instant) -> Option<(Held<T>, FirePlan)> {
        let Phase::Held(held) = &self.phase else {
            return None;
        };
        let (send_at, plan) = self.plan(held.velocity, now)?;
        if now < send_at
            || plan.awaits_reply
            || now.saturating_duration_since(held.received) > held.max_age
        {
            return None;
        }
        let Phase::Held(held) = std::mem::replace(&mut self.phase, Phase::Idle) else {
            unreachable!()
        };
        Some((held, plan))
    }

    pub fn sent(
        &mut self,
        now: Instant,
        plan: FirePlan,
        angle_degrees: f64,
        aim_requested_at: Instant,
    ) {
        self.phase = Phase::Armed(Armed {
            plan,
            angle_degrees,
            sent_at: now,
            aim_requested_at,
            energy_received_at: self.last_reply.map(|reply| reply.at),
            stale: false,
        });
        self.rescore = None;
    }

    /// The fire-time check rejected the held shot (or a result): search again.
    pub fn rejected(&mut self, now: Instant) {
        if !matches!(self.phase, Phase::Armed(_)) {
            self.phase = Phase::Idle;
        }
        self.request(now, Trigger::Retry);
    }

    /// The byte budget deferred the shot: search again after the usual wait.
    pub fn deferred(&mut self, now: Instant) {
        self.phase = Phase::Idle;
        self.waited = self.search_energy(now).map(|energy| (now, energy));
    }

    pub fn energy_reply(&mut self, now: Instant, energy: f64) -> ReplyRecord {
        self.polls.outstanding = None;
        self.polls.asap = false;
        let clock_step = self.clock.sent_step(now);
        let from_energy = self
            .ledger
            .anchor
            .filter(|_| self.ledger.exact)
            .and_then(|anchor| {
                let per_step = self.ledger.per_step?;
                if energy >= ENERGY_LIMIT - per_step {
                    return None;
                }
                // Regeneration clipped at the cap breaks counting steps back from energy.
                // An unmeasured clock may count up to half the elapsed steps short (the
                // plausibility tolerance below), so allow for twice its count.
                let scale = if self.clock.measured { 1 } else { 2 };
                let elapsed = clock_step.map_or(i64::MAX / 4, |clock| {
                    scale * (clock - anchor.step).max(0) + 5
                });
                if anchor.energy + elapsed as f64 * per_step >= ENERGY_LIMIT {
                    return None;
                }
                let spent: f64 = self.ledger.shots.iter().map(|shot| shot.1).sum();
                let step =
                    anchor.step + ((energy - anchor.energy + spent) / per_step).round() as i64;
                // Before the period is measured the clock may run up to a third off.
                let divisor = if self.clock.measured { 20 } else { 3 };
                let plausible = clock_step.is_none_or(|clock| {
                    (step - clock).abs() <= 3.max((step - anchor.step).abs() / divisor)
                });
                (step >= anchor.step && plausible).then_some(step)
            });
        let had_rate = self.ledger.per_step.is_some();
        let learned_step = self.learn_rate(now, energy);
        let step = from_energy.or(learned_step).or(clock_step).unwrap_or(0);
        // The reply that teaches the rate is no prediction of it.
        let predicted = self.ledger.reply(step, energy).filter(|_| had_rate);
        let residual = predicted.map(|predicted| energy - predicted);
        if let (Some(residual), Some(per_step)) = (residual, self.ledger.per_step) {
            if residual.abs() > per_step / 2.0 {
                self.rate_mismatches += 1;
                if self.rate_mismatches >= 2 {
                    // Two unexplained misses in a row: learn the rate again.
                    self.ledger.per_step = None;
                    self.rate_learning = None;
                    self.rate_mismatches = 0;
                }
            } else {
                self.rate_mismatches = 0;
            }
        }
        self.clock
            .anchor(now, step, from_energy.or(learned_step).is_some());
        self.first_anchor.get_or_insert(now);
        self.last_reply = Some(LastReply {
            at: now,
            step,
            energy,
            spent: 0.0,
            disturbed: false,
        });
        ReplyRecord {
            energy,
            step,
            step_from_energy: from_energy.is_some(),
            predicted,
            residual,
            rate: self.ledger.per_step.map(|per_step| per_step * 60.0),
            clock_pinned: self.clock.pinned,
            period_ms: self.clock.period_ms,
        }
    }

    /// Learn `rate / 60` from consecutive undisturbed replies: a candidate after two, confirmed
    /// by a third. Returns the reply's step from the candidate's step count. Energy alone cannot
    /// tell rate 4 at 60 steps per second from rate 8 at 30; the step rate measured from shot
    /// lengths (`set_step_rate_hint`) or else 60 per second picks among them.
    fn learn_rate(&mut self, now: Instant, energy: f64) -> Option<i64> {
        if self.ledger.per_step.is_some() {
            return None;
        }
        let Some(last) = self.last_reply.filter(|last| {
            !last.disturbed
                && last.energy < ENERGY_LIMIT - 1.0
                && energy < ENERGY_LIMIT - 1.0
                && now.duration_since(last.at) >= Duration::from_millis(150)
        }) else {
            return None;
        };
        let elapsed = signed_ms(now, last.at);
        let step_ms = self
            .step_rate_hint
            .filter(|rate| rate.is_finite() && *rate > 1.0)
            .map_or(PINNED_STEP_MS, |rate| 1000.0 / rate);
        let candidates = rate_candidates(last.energy, energy, last.spent, elapsed, step_ms);
        let chosen = match self.rate_learning {
            Some(rate) => candidates.iter().find(|&&(candidate, _)| candidate == rate),
            None => None,
        };
        if let Some(&(rate, steps)) = chosen {
            self.ledger.per_step = Some(rate / 60.0);
            self.rate_learning = None;
            self.learned_step_rate = Some(steps as f64 * 1000.0 / elapsed);
            return Some(last.step + steps);
        }
        self.rate_learning = candidates.first().map(|&(rate, _)| rate);
        None
    }

    /// Server steps per second measured from shot lengths.
    /// A learned rate whose implied step rate disagrees with it by more than 15% is learned
    /// again (energy alone also fits the rate scaled with the step count).
    pub fn set_step_rate_hint(&mut self, steps_per_second: Option<f64>) {
        self.step_rate_hint = steps_per_second;
        if let Some(rate) = steps_per_second.filter(|rate| rate.is_finite() && *rate > 1.0) {
            self.clock.follow_flights(rate);
        }
        if let (Some(hint), Some(learned)) = (steps_per_second, self.learned_step_rate)
            && (learned / hint - 1.0).abs() > 0.15
        {
            self.ledger.per_step = None;
            self.rate_learning = None;
            self.learned_step_rate = None;
        }
    }

    fn disturb(&mut self) {
        if let Some(last) = &mut self.last_reply {
            last.disturbed = true;
        }
    }

    /// Our own non-debris `ShotBegin` arrived.
    pub fn own_shot_begin(
        &mut self,
        now: Instant,
        velocity: f64,
        angle_degrees: f64,
    ) -> ShotRecord {
        let observed = self.clock.sent_step(now).unwrap_or(0);
        let stale_original = self
            .stale_armed
            .filter(|armed| armed.launched(velocity, angle_degrees));
        let armed = match std::mem::replace(&mut self.phase, Phase::Idle) {
            Phase::Armed(armed) if armed.launched(velocity, angle_degrees) => Some(armed),
            // The stale original fired before its replacement was read: the replacement stays
            // pending on the server and fires once affordable again.
            Phase::Armed(replacement) if stale_original.is_some() => {
                self.phase = Phase::Armed(replacement);
                stale_original
            }
            _ => stale_original,
        };
        self.stale_armed = None;
        let lateness = armed.map(|armed| observed - armed.plan.affordable_step);
        let fire_step = match (armed, lateness) {
            // The shot waited for energy, so it fired exactly on its first affordable step: a
            // free anchor (E2: arrival jitter is about a step at p90).
            (Some(armed), Some(late))
                if armed.plan.energy_limited && armed.plan.ledger_exact && late.abs() <= 1 =>
            {
                self.clock.anchor(now, armed.plan.affordable_step, true);
                armed.plan.affordable_step
            }
            (Some(armed), Some(_)) if armed.plan.energy_limited => {
                // The ledger or the clock was off: ask the server.
                self.polls.asap = true;
                observed
            }
            _ => observed,
        };
        self.ledger.shot(fire_step, velocity);
        if let Some(last) = &mut self.last_reply {
            last.spent += velocity;
        }
        if let Phase::Armed(replacement) = self.phase {
            if let Some((_, plan)) = self.plan(replacement.plan.velocity, now) {
                self.phase = Phase::Armed(Armed {
                    plan,
                    ..replacement
                });
            }
        } else {
            self.request(now, Trigger::OwnShot);
        }
        ShotRecord {
            velocity,
            fire_step: observed,
            plan: armed.map(|armed| armed.plan),
            lateness_ticks: lateness,
            sent_to_fire_ms: armed.map(|armed| signed_ms(now, armed.sent_at)),
            aim_request_to_fire_ms: armed.map(|armed| signed_ms(now, armed.aim_requested_at)),
            energy_reply_to_fire_ms: armed
                .and_then(|armed| armed.energy_received_at)
                .map(|at| signed_ms(now, at)),
            stale: armed.is_some_and(|armed| armed.stale),
        }
    }

    fn respawned(&mut self, now: Instant) {
        self.stale_armed = None;
        let step = self.clock.next_step(now).unwrap_or(0);
        self.ledger.reset(step);
        self.disturb();
        self.phase = Phase::Idle;
        self.polls.asap = true;
    }

    /// Our debris launched: we died and respawn; a pending shot was dropped at no cost.
    pub fn own_death(&mut self, now: Instant) {
        self.respawned(now);
        self.placed = false;
        self.request(now, Trigger::Placed);
    }

    /// A new map: every player respawns with spawn energy.
    pub fn map_reset(&mut self, now: Instant) {
        self.respawned(now);
        self.request(now, Trigger::MapReset);
    }

    /// The server placed our player (join, respawn, new map).
    pub fn own_placed(&mut self, now: Instant) {
        let was_placed = self.placed;
        self.placed = true;
        self.polls.asap |= !self.ledger.exact;
        if !was_placed {
            self.request(now, Trigger::Placed);
        }
    }

    /// Our shot killed someone: we gained half their energy, which the ledger cannot know.
    pub fn own_kill(&mut self) {
        self.ledger.exact = false;
        self.disturb();
        self.polls.asap = true;
    }

    /// Another player moved, joined or left: new options to weigh, and a held or armed shot was
    /// checked against the old roster.
    pub fn roster_changed(&mut self, now: Instant) {
        match &mut self.phase {
            Phase::Held(_) => {
                self.phase = Phase::Idle;
                self.request(now, Trigger::Reaim);
            }
            Phase::Armed(armed) => {
                armed.stale = true;
                self.request(now, Trigger::Reaim);
            }
            Phase::Idle => self.request(now, Trigger::Roster),
        }
    }

    /// One of our projectiles finished: a target it covered may be free again.
    pub fn own_projectile_finished(&mut self, now: Instant) {
        if matches!(self.phase, Phase::Held(_)) {
            // The held shot was searched with that projectile's race: search again.
            self.phase = Phase::Idle;
            self.request(now, Trigger::OwnProjectile);
        } else if self.waited.is_some() {
            self.request(now, Trigger::OwnProjectile);
        }
    }

    /// Handle timeouts: an overdue armed shot asks for a poll, and is given up when very late.
    pub fn tick(&mut self, now: Instant) {
        let Phase::Armed(armed) = &self.phase else {
            return;
        };
        let Some(step) = self.clock.step_at(now) else {
            return;
        };
        let overdue = step - armed.plan.affordable_step as f64;
        if overdue > (2 * ARMED_OVERDUE_TICKS) as f64 {
            self.phase = Phase::Idle;
            self.request(now, Trigger::Timeout);
        } else if overdue > ARMED_OVERDUE_TICKS as f64 && self.polls.outstanding.is_none() {
            self.polls.asap = true;
        }
    }

    pub fn set_budget_tight(&mut self, tight: bool) {
        self.tight = tight;
    }

    fn next_poll(&self, now: Instant) -> Instant {
        let Some(last) = self.polls.last_sent else {
            return now;
        };
        let periodic = match (self.policy, self.tight) {
            (PollPolicy::Fixed, false) => return last + FIXED_POLL,
            (PollPolicy::Fixed, true) => return last + TIGHT_FIXED_POLL,
            (PollPolicy::Ledger, false) => PERIODIC_POLL,
            (PollPolicy::Ledger, true) => TIGHT_PERIODIC_POLL,
        };
        if let Some(outstanding) = self.polls.outstanding {
            return (outstanding + POLL_REPLY_TIMEOUT).max(last + MIN_POLL_SPACING);
        }
        let mut due = last + periodic;
        if self.polls.asap {
            due = due.min(last + MIN_POLL_SPACING);
        }
        if self.ledger.per_step.is_none() {
            due = due.min(last + FAST_POLL);
        }
        if let Phase::Held(held) = &self.phase
            && let Some((send_at, plan)) = self.plan(held.velocity, now)
            && plan.awaits_reply
        {
            // An unmeasured clock: replies confirm the shot affordable, from the predicted time.
            due = due.min(send_at.max(last + FAST_POLL));
        }
        if !self.clock.pinned
            && let Some(send_at) = self.held_send_at(now)
            && let Some(anchor) = self.clock.latest_anchor()
            && send_at.saturating_duration_since(anchor) > PRESEND_ANCHOR_AGE
        {
            due = due.min(send_at.checked_sub(PRESEND_POLL).unwrap_or(send_at));
        }
        due.max(last + MIN_POLL_SPACING)
    }

    pub fn poll_due(&self, now: Instant) -> bool {
        self.next_poll(now) <= now
    }

    pub fn poll_sent(&mut self, now: Instant) {
        self.polls.last_sent = Some(now);
        self.polls.outstanding = Some(now);
    }

    /// The byte budget refused a due poll: try again a little later.
    pub fn poll_refused(&mut self, now: Instant) {
        self.polls.last_sent = Some(now);
    }

    /// When the session must wake next for firing control (it also wakes on input).
    pub fn next_wake(&self, now: Instant) -> Instant {
        let mut wake = self.next_poll(now);
        let mut consider = |at: Option<Instant>| {
            if let Some(at) = at {
                wake = wake.min(at);
            }
        };
        consider(self.held_send_at(now));
        if !self.searching {
            consider(self.refresh_due(now));
            if matches!(self.phase, Phase::Idle) && self.rescore.is_none() {
                consider(self.waited_due(now).map(|(at, _)| at));
            }
        }
        if let Phase::Armed(armed) = &self.phase {
            consider(
                self.clock
                    .time_of(armed.plan.affordable_step + ARMED_OVERDUE_TICKS + 1),
            );
        }
        wake
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: Duration = Duration::from_nanos(16_666_667);

    fn at(start: Instant, step: i64) -> Instant {
        shifted(start, step as f64 * PINNED_STEP_MS)
    }

    /// The server's energy after `steps` steps from `energy` (no shots).
    fn server_energy(mut energy: f64, per_step: f64, steps: i64) -> f64 {
        for _ in 0..steps {
            energy += per_step;
            if energy > ENERGY_LIMIT {
                energy = ENERGY_LIMIT;
            }
        }
        energy
    }

    /// A controller that learned rate 4 from three replies at steps 0, 30, 60 starting at 20.
    fn learned(start: Instant) -> FiringController<u32> {
        let mut firing = FiringController::new(start, PollPolicy::Ledger, 2);
        let per_step = 4.0 / 60.0;
        for step in [0, 30, 60] {
            firing.poll_sent(at(start, step));
            firing.energy_reply(at(start, step), server_energy(20.0, per_step, step));
        }
        assert_eq!(firing.ledger.per_step, Some(per_step));
        // As if a 300-step chain had measured the (unpinned) period already.
        firing.clock.measured = true;
        firing
    }

    #[test]
    fn exact_threshold_fires_one_step_after_the_increment_reaches_it() {
        let mut ledger = EnergyLedger {
            per_step: Some(4.0 / 60.0),
            ..Default::default()
        };
        ledger.reply(10, 24.0);
        // 24 + 15 * (4/60) in the server's arithmetic is not exactly 25.
        let at_15 = server_energy(24.0, 4.0 / 60.0, 15);
        assert_ne!(at_15, 25.0);
        assert_eq!(ledger.energy_at(25), Some(at_15));
        let first = ledger.first_affordable(25.0, 10).unwrap();
        assert!(ledger.energy_at(first).unwrap() >= 25.0);
        assert!(ledger.energy_at(first - 1).unwrap() < 25.0);
        // Affordable at the read of `first`: the increment of step `first - 1` reached it.
        assert_eq!(first, if at_15 >= 25.0 { 25 } else { 26 });
        // Already affordable: fires on the next read.
        assert_eq!(ledger.first_affordable(20.0, 12), Some(12));
    }

    #[test]
    fn ledger_deducts_a_shot_before_that_steps_increment() {
        let per_step = 4.0 / 60.0;
        let mut ledger = EnergyLedger {
            per_step: Some(per_step),
            ..Default::default()
        };
        ledger.reply(0, 20.0);
        ledger.shot(5, 10.0);
        let mut expected = server_energy(20.0, per_step, 5);
        expected -= 10.0;
        expected = server_energy(expected, per_step, 5);
        assert_eq!(ledger.energy_at(10), Some(expected));
    }

    #[test]
    fn learns_the_rate_from_three_replies_and_pins_steps_by_energy() {
        let start = Instant::now();
        let mut firing = learned(start);
        // A reply 2.3 steps late still lands on its exact step: the energy pins it.
        let per_step = 4.0 / 60.0;
        let record = firing.energy_reply(
            at(start, 90) + Duration::from_millis(38),
            server_energy(20.0, per_step, 90),
        );
        assert!(record.step_from_energy);
        assert_eq!(record.step, 90);
        assert_eq!(record.residual, Some(0.0));
        // Remote-style rate 2 learned at a slow server (48 steps per second of nominal time).
        let mut slow = FiringController::<()>::new(start, PollPolicy::Ledger, 2);
        let per_step = 2.0 / 60.0;
        for (index, step) in [0i64, 24, 48].into_iter().enumerate() {
            slow.energy_reply(
                start + Duration::from_millis(500 * index as u64),
                server_energy(20.0, per_step, step),
            );
        }
        assert_eq!(slow.ledger.per_step, Some(per_step));
    }

    #[test]
    fn a_slow_server_gets_its_measured_period_and_never_an_early_send() {
        // 48 steps per second, rate 2, replies every 250 ms then every 5 s.
        let start = Instant::now();
        let step_ms = 1000.0 / 48.0;
        let per_step = 2.0 / 60.0;
        let arrival = |step: i64| shifted(start, step as f64 * step_ms);
        let mut firing = FiringController::<u32>::new(start, PollPolicy::Ledger, 2);
        let mut step = 0;
        for _ in 0..4 {
            firing.poll_sent(arrival(step));
            firing.energy_reply(arrival(step), server_energy(20.0, per_step, step));
            step += 12;
        }
        assert_eq!(firing.ledger.per_step, Some(per_step));
        for _ in 0..3 {
            step += 240;
            let record = firing.energy_reply(arrival(step), server_energy(20.0, per_step, step));
            assert!(record.step_from_energy);
            assert_eq!(record.residual, Some(0.0));
        }
        assert!(!firing.clock.pinned());
        assert!((firing.clock.period_ms() - step_ms).abs() < 0.01);
        let now = arrival(step) + Duration::from_millis(2);
        firing.search_started();
        firing.search_finished(
            now,
            SearchOutcome::Shot {
                payload: 1,
                velocity: 50.0,
                angle_degrees: 0.0,
                max_age: Duration::from_secs(60),
            },
        );
        // Step labels may be offset from the server's by a constant (the first replies are
        // labelled by the clock); compare with the server's own first affordable step.
        let (send_at, _) = firing.plan(50.0, now).unwrap();
        let affordable = (0..)
            .find(|&n| server_energy(20.0, per_step, n) >= 50.0)
            .unwrap();
        assert!(send_at + Duration::from_micros(10) >= arrival(affordable - 2));
        assert!(send_at <= arrival(affordable - 1));
    }

    #[test]
    fn before_the_period_is_measured_a_slow_server_gets_no_early_shot() {
        // 48 steps per second, rate 2: the rate is learned after four replies 12 steps apart,
        // long before a 300-step chain measures the period.
        let start = Instant::now();
        let step_ms = 1000.0 / 48.0;
        let per_step = 2.0 / 60.0;
        let arrival = |step: i64| shifted(start, step as f64 * step_ms);
        let mut firing = FiringController::<u32>::new(start, PollPolicy::Ledger, 2);
        for step in [0, 12, 24, 36] {
            firing.poll_sent(arrival(step));
            firing.energy_reply(arrival(step), server_energy(20.0, per_step, step));
        }
        assert_eq!(firing.ledger.per_step, Some(per_step));
        assert!(!firing.clock.measured);
        let velocity = 23.0;
        let affordable = (0..)
            .find(|&n| server_energy(20.0, per_step, n) >= velocity)
            .unwrap();
        let now = arrival(37);
        firing.search_started();
        firing.search_finished(
            now,
            SearchOutcome::Shot {
                payload: 1,
                velocity,
                angle_degrees: 0.0,
                max_age: Duration::from_secs(60),
            },
        );
        // Drive the controller against the simulated server: a poll is answered at the next
        // server step, a send is read in the step after it.
        let mut t = now;
        let mut confirmed = false;
        let input_step = loop {
            assert!(t < arrival(affordable + 60), "never sent");
            if firing.poll_due(t) {
                firing.poll_sent(t);
                let step = (signed_ms(t, start) / step_ms).floor() as i64 + 1;
                let energy = server_energy(20.0, per_step, step);
                firing.energy_reply(arrival(step), energy);
                confirmed |= energy >= velocity;
                t = t.max(arrival(step));
            }
            if firing.take_due(t).is_some() {
                break (signed_ms(t, start) / step_ms).floor() as i64 + 1;
            }
            t += Duration::from_millis(5);
        };
        // Sent only after a reply showed the shot affordable, so read after that step.
        assert!(confirmed, "sent before a reply confirmed it");
        assert!(
            input_step > affordable,
            "read in {input_step}, affordable {affordable}"
        );
    }

    #[test]
    fn a_capped_reply_followed_by_a_shot_is_charged_once() {
        let start = Instant::now();
        let mut firing = learned(start);
        let per_step = 4.0 / 60.0;
        firing.energy_reply(at(start, 70), ENERGY_LIMIT);
        firing.own_shot_begin(at(start, 72), 10.0, 0.0);
        // Server: 200 (capped) through step 72's read, the shot, then one increment.
        let after = ENERGY_LIMIT - 10.0 + per_step;
        let record = firing.energy_reply(at(start, 73), after);
        assert_eq!(record.step, 73);
        assert_eq!(
            firing.ledger.energy_at(80),
            Some(server_energy(after, per_step, 7))
        );
    }

    #[test]
    fn a_pinned_clock_follows_flights_when_the_server_slows_down() {
        // Kills and deaths break the energy chains, so only flights show the new step rate.
        let start = Instant::now();
        let mut firing = FiringController::<()>::new(start, PollPolicy::Ledger, 2);
        firing.clock.anchor(at(start, 0), 0, true);
        firing.clock.anchor(at(start, 300), 300, true);
        assert!(firing.clock.pinned());
        // Arrival jitter of a few flights does not unpin an exact clock.
        firing.set_step_rate_hint(Some(58.5));
        assert!(firing.clock.pinned());
        firing.set_step_rate_hint(Some(50.0));
        assert!(!firing.clock.pinned());
        assert_eq!(firing.clock.period_ms(), 20.0);
        // From then on every change counts, until an energy chain measures the period again.
        firing.set_step_rate_hint(Some(51.0));
        assert_eq!(firing.clock.period_ms(), 1000.0 / 51.0);
        let slow = |step: i64| shifted(at(start, 300), step as f64 * 19.0);
        firing.clock.anchor(slow(0), 1000, false);
        firing.clock.anchor(slow(300), 1300, true);
        assert!((firing.clock.period_ms() - 19.0).abs() < 1e-6);
        firing.set_step_rate_hint(Some(51.0));
        assert!((firing.clock.period_ms() - 19.0).abs() < 1e-6);
    }

    #[test]
    fn a_rate_that_fits_the_wrong_step_rate_is_learned_again_from_shot_lengths() {
        // 40 steps per second, rate 3: 0.5 energy per 250 ms also fits rate 2 at 60 per second.
        let start = Instant::now();
        let per_step = 3.0 / 60.0;
        let mut firing = FiringController::<()>::new(start, PollPolicy::Ledger, 2);
        let reply = |firing: &mut FiringController<()>, index: u64| {
            let at = start + Duration::from_millis(250 * index);
            firing.energy_reply(at, server_energy(20.0, per_step, 10 * index as i64));
        };
        for index in 0..3 {
            reply(&mut firing, index);
        }
        assert_eq!(firing.ledger.per_step, Some(2.0 / 60.0));
        firing.set_step_rate_hint(Some(40.0));
        assert_eq!(firing.ledger.per_step, None);
        for index in 3..6 {
            reply(&mut firing, index);
        }
        assert_eq!(firing.ledger.per_step, Some(per_step));
    }

    #[test]
    fn an_expired_held_shot_is_never_sent_without_its_refresh() {
        let start = Instant::now();
        let mut firing = learned(start);
        let now = at(start, 61);
        firing.search_started();
        firing.search_finished(
            now,
            SearchOutcome::Shot {
                payload: 1,
                velocity: 40.0,
                angle_degrees: 0.0,
                max_age: Duration::from_millis(150),
            },
        );
        // The loop resumes after both the refresh time and the send time.
        let late = firing.held_send_at(now).unwrap() + Duration::from_millis(1);
        assert!(firing.take_due(late).is_none());
        assert_eq!(
            firing.search_request(late).unwrap().trigger,
            Trigger::Refresh
        );
        // A discarded refresh does not release it either.
        firing.search_started();
        firing.search_finished(late, SearchOutcome::Discarded);
        assert!(firing.take_due(late).is_none());
    }

    #[test]
    fn the_stale_original_firing_keeps_its_pending_replacement_tracked() {
        let start = Instant::now();
        let mut firing = learned(start);
        let now = at(start, 61);
        firing.search_started();
        firing.search_finished(
            now,
            SearchOutcome::Shot {
                payload: 1,
                velocity: 30.0,
                angle_degrees: 0.0,
                max_age: Duration::from_secs(10),
            },
        );
        let sent_at = firing.held_send_at(now).unwrap();
        let (_, plan) = firing.take_due(sent_at).unwrap();
        firing.sent(sent_at, plan, 10.0, now);
        firing.roster_changed(sent_at);
        firing.search_started();
        let SearchAction::Replace(_, replacement) = firing.search_finished(
            sent_at,
            SearchOutcome::Shot {
                payload: 2,
                velocity: 30.0,
                angle_degrees: 0.0,
                max_age: Duration::from_secs(10),
            },
        ) else {
            panic!("an affordable re-aim replaces the stale shot");
        };
        firing.sent(sent_at, replacement, 20.0, sent_at);
        // The original fired before the replacement was read.
        let original = firing.own_shot_begin(at(start, plan.affordable_step), 30.0, 10.0);
        assert!(original.stale);
        assert_eq!(
            original.aim_request_to_fire_ms,
            Some(signed_ms(at(start, plan.affordable_step), now))
        );
        assert_eq!(
            original.energy_reply_to_fire_ms,
            Some(signed_ms(at(start, plan.affordable_step), at(start, 60)))
        );
        assert!(firing.armed());
        firing.energy_reply(at(start, plan.affordable_step + 1), 2.0);
        let later = firing.own_shot_begin(at(start, plan.affordable_step + 460), 30.0, 20.0);
        assert!(!later.stale);
        assert_eq!(
            later.aim_request_to_fire_ms,
            Some(signed_ms(at(start, plan.affordable_step + 460), sent_at))
        );
        assert_eq!(
            later.energy_reply_to_fire_ms,
            Some(signed_ms(
                at(start, plan.affordable_step + 460),
                at(start, 60)
            ))
        );
        assert!(!firing.armed());
    }

    #[test]
    fn an_own_projectile_finishing_drops_a_held_shot_for_a_new_search() {
        let start = Instant::now();
        let mut firing = learned(start);
        let now = at(start, 61);
        firing.search_started();
        firing.search_finished(
            now,
            SearchOutcome::Shot {
                payload: 1,
                velocity: 30.0,
                angle_degrees: 0.0,
                max_age: Duration::from_secs(10),
            },
        );
        firing.own_projectile_finished(now);
        assert!(!firing.holding());
        let request = firing.search_request(now).unwrap();
        assert_eq!(request.trigger, Trigger::OwnProjectile);
    }

    #[test]
    fn passive_sessions_keep_the_fixed_cadence_without_replies() {
        let start = Instant::now();
        let mut fixed = FiringController::<()>::new(start, PollPolicy::Fixed, 2);
        fixed.set_budget_tight(true);
        fixed.poll_sent(start);
        assert!(!fixed.poll_due(start + Duration::from_millis(1500)));
        assert!(fixed.poll_due(start + TIGHT_FIXED_POLL));
    }

    #[test]
    fn a_reaim_with_the_armed_controls_sends_no_replacement() {
        let start = Instant::now();
        let mut firing = learned(start);
        let now = at(start, 61);
        firing.search_started();
        firing.search_finished(
            now,
            SearchOutcome::Shot {
                payload: 1,
                velocity: 30.0,
                angle_degrees: 10.0,
                max_age: Duration::from_secs(10),
            },
        );
        let sent_at = firing.held_send_at(now).unwrap();
        let (_, plan) = firing.take_due(sent_at).unwrap();
        firing.sent(sent_at, plan, 10.0, sent_at);
        firing.roster_changed(sent_at);
        firing.search_started();
        let action = firing.search_finished(
            sent_at,
            SearchOutcome::Shot {
                payload: 2,
                velocity: 30.0,
                angle_degrees: 10.0,
                max_age: Duration::from_secs(10),
            },
        );
        assert!(matches!(action, SearchAction::None));
        assert!(firing.armed() && !firing.holding());
        let record = firing.own_shot_begin(at(start, plan.affordable_step), 30.0, 10.0);
        assert!(!record.stale);
        assert!(!firing.armed());
    }

    #[test]
    fn near_the_cap_an_unmeasured_clock_does_not_count_steps_from_energy() {
        // 48 steps per second: the 60 Hz clock counts 24 steps where 35 passed, and the
        // energy clipped at 200 on the way.
        let start = Instant::now();
        let per_step = 4.0 / 60.0;
        let mut firing = FiringController::<u32>::new(start, PollPolicy::Ledger, 2);
        firing.ledger.per_step = Some(per_step);
        firing.energy_reply(start, 198.01);
        assert!(!firing.clock.measured);
        firing.own_shot_begin(at(start, 23), 10.0, 0.0);
        let mut energy = server_energy(198.01, per_step, 32);
        energy -= 10.0;
        energy = server_energy(energy, per_step, 3);
        let record = firing.energy_reply(at(start, 24), energy);
        assert!(!record.step_from_energy);
    }

    #[test]
    fn a_shot_reported_after_a_reply_is_charged_from_that_reply_on() {
        let per_step = 4.0 / 60.0;
        let mut ledger = EnergyLedger {
            per_step: Some(per_step),
            ..Default::default()
        };
        ledger.reply(10, 30.0);
        ledger.shot(9, 10.0);
        assert_eq!(
            ledger.energy_at(12),
            Some(server_energy(30.0 - 10.0, per_step, 2))
        );
    }

    #[test]
    fn a_pinned_clock_uses_exact_sixtieths_and_the_earliest_anchor() {
        let start = Instant::now();
        let mut clock = StepClock::default();
        clock.anchor(start + Duration::from_millis(3), 0, true);
        clock.anchor(at(start, 60) + Duration::from_millis(1), 60, true);
        clock.anchor(at(start, 350), 350, true);
        assert!(clock.pinned());
        assert_eq!(clock.period_ms(), PINNED_STEP_MS);
        // The on-time anchor at step 350 places the boundaries.
        let time = clock.time_of(600).unwrap();
        assert!(signed_ms(time, at(start, 600)).abs() < 0.01);
        assert_eq!(clock.next_step(at(start, 600) + STEP / 2), Some(601));
        // An irregular server: its measured period is used and re-anchoring follows it.
        let mut slow = StepClock::default();
        slow.anchor(start, 0, true);
        slow.anchor(start + Duration::from_millis(6_250), 300, true);
        assert!(!slow.pinned());
        assert!((slow.period_ms() - 6_250.0 / 300.0).abs() < 1e-9);
    }

    #[test]
    fn a_shot_is_sent_two_ticks_before_its_first_affordable_step() {
        let start = Instant::now();
        let mut firing = learned(start);
        let now = at(start, 60) + Duration::from_millis(2);
        // Energy 24 at step 60; 30 is affordable at step 150 (90 steps of 4/60).
        let request = firing.search_request(now).unwrap();
        assert_eq!(request.trigger, Trigger::Start);
        let energy_61 = server_energy(20.0, 4.0 / 60.0, 61);
        assert_eq!(request.outlook.unwrap().energy, energy_61);
        assert_eq!(
            request.energy,
            server_energy(20.0, 4.0 / 60.0, 61 + HORIZON_TICKS)
        );
        firing.search_started();
        let action = firing.search_finished(
            now,
            SearchOutcome::Shot {
                payload: 7,
                velocity: 30.0,
                angle_degrees: 0.0,
                max_age: Duration::from_secs(10),
            },
        );
        assert!(matches!(action, SearchAction::None));
        let affordable = firing.ledger.first_affordable(30.0, 61).unwrap();
        let send_at = firing.held_send_at(now).unwrap();
        assert_eq!(firing.next_wake(now), send_at);
        assert!(signed_ms(send_at, at(start, affordable - 2)).abs() < 0.01);
        assert!(
            firing
                .take_due(send_at - Duration::from_millis(1))
                .is_none()
        );
        let (held, plan) = firing.take_due(send_at).unwrap();
        assert_eq!(held.payload, 7);
        assert_eq!(plan.affordable_step, affordable);
        assert_eq!(plan.send_step, affordable - 2);
        assert!(plan.energy_limited);
        firing.sent(send_at, plan, 0.0, send_at);
        // The shot begins on the planned step: lateness 0, and the clock re-anchors there.
        let record =
            firing.own_shot_begin(at(start, affordable) + Duration::from_millis(3), 30.0, 0.0);
        assert_eq!(record.lateness_ticks, Some(0));
        assert_eq!(record.plan.unwrap().affordable_step, affordable);
        assert!(!firing.armed());
        // The next decision starts right away.
        let next = firing.search_request(at(start, affordable + 1)).unwrap();
        assert_eq!(next.trigger, Trigger::OwnShot);
        // Lead 1 sends one tick later.
        let mut late = learned(start);
        late.lead_ticks = 1;
        let (send_at, _) = late.plan(30.0, now).unwrap();
        assert!(signed_ms(send_at, at(start, affordable - 1)).abs() < 0.01);
    }

    #[test]
    fn an_affordable_shot_is_due_at_once_and_a_late_shot_is_reported() {
        let start = Instant::now();
        let mut firing = learned(start);
        let now = at(start, 60) + Duration::from_millis(2);
        firing.search_started();
        firing.search_finished(
            now,
            SearchOutcome::Shot {
                payload: 1,
                velocity: 10.0,
                angle_degrees: 0.0,
                max_age: Duration::from_secs(1),
            },
        );
        let (_, plan) = firing.take_due(now).unwrap();
        assert!(!plan.energy_limited);
        assert_eq!(plan.affordable_step, 61);
        firing.sent(now, plan, 0.0, now);
        let record = firing.own_shot_begin(at(start, 64), 10.0, 0.0);
        assert_eq!(record.lateness_ticks, Some(3));
    }

    #[test]
    fn deaths_and_new_maps_reset_to_spawn_energy_and_drop_the_pending_shot() {
        let start = Instant::now();
        let mut firing = learned(start);
        let now = at(start, 61);
        firing.search_started();
        firing.search_finished(
            now,
            SearchOutcome::Shot {
                payload: 1,
                velocity: 40.0,
                angle_degrees: 0.0,
                max_age: Duration::from_secs(10),
            },
        );
        let (_, plan) = firing.take_due(firing.held_send_at(now).unwrap()).unwrap();
        firing.sent(now, plan, 0.0, now);
        firing.own_death(at(start, 100));
        assert!(!firing.armed());
        assert!(!firing.ledger.exact());
        assert_eq!(firing.ledger.energy_at(101), Some(SPAWN_ENERGY));
        // No search until the server places us again, then a poll right away.
        assert!(firing.search_request(at(start, 101)).is_none());
        firing.poll_sent(at(start, 100));
        firing.energy_reply(at(start, 101), 20.0);
        firing.own_placed(at(start, 102));
        assert_eq!(
            firing.search_request(at(start, 102)).unwrap().trigger,
            Trigger::Placed
        );
        // A new map keeps us placed and resets energy the same way.
        firing.map_reset(at(start, 200));
        assert_eq!(firing.ledger.energy_at(201), Some(SPAWN_ENERGY));
        assert!(firing.poll_due(at(start, 207)));
        assert_eq!(
            firing.search_request(at(start, 201)).unwrap().trigger,
            Trigger::MapReset
        );
    }

    #[test]
    fn an_own_kill_makes_the_ledger_a_lower_bound_and_polls_at_once() {
        let start = Instant::now();
        let mut firing = learned(start);
        firing.poll_sent(at(start, 60));
        firing.energy_reply(at(start, 61), server_energy(20.0, 4.0 / 60.0, 61));
        assert!(!firing.poll_due(at(start, 90)));
        firing.own_kill();
        assert!(!firing.ledger.exact());
        assert!(firing.poll_due(at(start, 90)));
        // The reply with the kill bonus re-anchors exactly, from the clock's step.
        let record = firing.energy_reply(at(start, 92), 40.0);
        assert!(!record.step_from_energy);
        assert_eq!(record.step, 92);
        assert_eq!(record.predicted, None);
        assert!(firing.ledger.exact());
        assert_eq!(firing.ledger.energy_at(92), Some(40.0));
    }

    #[test]
    fn polls_are_fast_until_the_rate_is_learned_then_sparse_and_sparser_when_tight() {
        let start = Instant::now();
        let mut firing = FiringController::<()>::new(start, PollPolicy::Ledger, 2);
        assert!(firing.poll_due(start));
        firing.poll_sent(start);
        assert!(!firing.poll_due(start + Duration::from_millis(500)));
        firing.energy_reply(start + Duration::from_millis(5), 20.0);
        assert!(!firing.poll_due(start + Duration::from_millis(200)));
        assert!(firing.poll_due(start + FAST_POLL));
        let mut firing = learned(start);
        let last = at(start, 60);
        firing.poll_sent(last);
        firing.energy_reply(last, server_energy(20.0, 4.0 / 60.0, 60));
        assert!(!firing.poll_due(last + Duration::from_secs(4)));
        assert!(firing.poll_due(last + PERIODIC_POLL));
        firing.set_budget_tight(true);
        assert!(!firing.poll_due(last + PERIODIC_POLL));
        assert!(firing.poll_due(last + TIGHT_PERIODIC_POLL));
        // A refused poll is retried after the minimum spacing, not in a busy loop.
        let due = last + TIGHT_PERIODIC_POLL;
        firing.poll_refused(due);
        assert!(!firing.poll_due(due + Duration::from_millis(50)));
        // Passive sessions keep the one-second schedule.
        let mut fixed = FiringController::<()>::new(start, PollPolicy::Fixed, 2);
        fixed.poll_sent(start);
        fixed.energy_reply(start, 20.0);
        assert!(!fixed.poll_due(start + Duration::from_millis(999)));
        assert!(fixed.poll_due(start + FIXED_POLL));
    }

    #[test]
    fn an_unpinned_clock_polls_before_a_send_with_an_old_anchor() {
        let start = Instant::now();
        let mut firing = learned(start);
        assert!(!firing.clock.pinned());
        let now = at(start, 61);
        firing.poll_sent(at(start, 60));
        firing.energy_reply(at(start, 60), server_energy(20.0, 4.0 / 60.0, 60));
        firing.search_started();
        firing.search_finished(
            now,
            SearchOutcome::Shot {
                payload: 1,
                velocity: 36.0,
                angle_degrees: 0.0,
                max_age: Duration::from_secs(10),
            },
        );
        // 36 energy is 180 steps (3 s) away: poll 400 ms before the send.
        let send_at = firing.held_send_at(now).unwrap();
        let poll_at = send_at - PRESEND_POLL;
        assert!(!firing.poll_due(poll_at - Duration::from_millis(1)));
        assert!(firing.poll_due(poll_at));
    }

    #[test]
    fn a_roster_change_drops_a_held_shot_and_marks_an_armed_one_stale_for_reaim() {
        let start = Instant::now();
        let mut firing = learned(start);
        let now = at(start, 61);
        let finish = |firing: &mut FiringController<u32>, payload, velocity| {
            firing.search_started();
            firing.search_finished(
                now,
                SearchOutcome::Shot {
                    payload,
                    velocity,
                    angle_degrees: 0.0,
                    max_age: Duration::from_secs(10),
                },
            )
        };
        finish(&mut firing, 1, 30.0);
        assert!(firing.holding());
        firing.roster_changed(now);
        assert!(!firing.holding());
        let request = firing.search_request(now).unwrap();
        assert_eq!(request.trigger, Trigger::Reaim);
        // Armed and stale: an affordable replacement is sent at once; one that is not is
        // skipped (never armed early), and the stale shot fires.
        finish(&mut firing, 2, 30.0);
        let sent_at = firing.held_send_at(now).unwrap();
        let (_, plan) = firing.take_due(sent_at).unwrap();
        firing.sent(sent_at, plan, 0.0, sent_at);
        firing.roster_changed(sent_at);
        let request = firing.search_request(sent_at).unwrap();
        assert_eq!(request.trigger, Trigger::Reaim);
        assert!(matches!(
            finish(&mut firing, 3, 20.0),
            SearchAction::Replace(3, _)
        ));
        assert!(matches!(finish(&mut firing, 4, 45.0), SearchAction::None));
        let record = firing.own_shot_begin(at(start, plan.affordable_step), 30.0, 0.0);
        assert!(record.stale);
    }

    #[test]
    fn the_cheap_shot_now_and_the_better_shot_later_rank_by_wait_plus_flight() {
        // The outlook gives the wait term the ranking adds to flight ticks.
        let outlook = EnergyOutlook {
            energy: 10.0,
            per_step: 4.0 / 60.0,
        };
        assert_eq!(outlook.wait_ticks(10), 0);
        assert_eq!(outlook.wait_ticks(11), 15);
        assert_eq!(outlook.wait_ticks(12), 30);
        // A search without a shot repeats when the horizon energy rises by ENERGY_STEP.
        let start = Instant::now();
        let mut firing = learned(start);
        let now = at(start, 61) + Duration::from_millis(2);
        firing.search_started();
        firing.search_finished(now, SearchOutcome::Wait);
        assert!(firing.search_request(now).is_none());
        let due = firing.next_wake(now);
        let step = firing.clock.step_at(due).unwrap().round() as i64;
        // Energy for step 62 + 60 was searched; 1 more is 15 steps later.
        assert!((77..=78).contains(&step), "{step}");
        assert_eq!(firing.search_request(due).unwrap().trigger, Trigger::Energy);
    }

    #[test]
    fn a_held_shot_older_than_its_age_limit_is_searched_again_before_sending() {
        let start = Instant::now();
        let mut firing = learned(start);
        let now = at(start, 61);
        firing.search_started();
        firing.search_finished(
            now,
            SearchOutcome::Shot {
                payload: 1,
                velocity: 40.0,
                angle_degrees: 0.0,
                max_age: Duration::from_millis(150),
            },
        );
        let send_at = firing.held_send_at(now).unwrap();
        let refresh = send_at - SEARCH_LEAD;
        assert!(firing.next_wake(now) <= refresh);
        assert!(
            firing
                .search_request(refresh - Duration::from_millis(1))
                .is_none()
        );
        let request = firing.search_request(refresh).unwrap();
        assert_eq!(request.trigger, Trigger::Refresh);
        firing.search_started();
        assert!(firing.search_request(refresh).is_none());
        firing.search_finished(
            refresh,
            SearchOutcome::Shot {
                payload: 2,
                velocity: 40.0,
                angle_degrees: 0.0,
                max_age: Duration::from_millis(150),
            },
        );
        assert!(firing.search_request(refresh).is_none());
        let (held, _) = firing.take_due(send_at).unwrap();
        assert_eq!(held.payload, 2);
    }

    #[test]
    fn an_own_projectile_finishing_rescores_a_waiting_controller() {
        let start = Instant::now();
        let mut firing = learned(start);
        let now = at(start, 61);
        firing.search_started();
        firing.search_finished(now, SearchOutcome::Wait);
        firing.own_projectile_finished(now);
        assert_eq!(
            firing.search_request(now).unwrap().trigger,
            Trigger::OwnProjectile
        );
    }
}
