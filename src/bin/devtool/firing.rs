//! Replay of the firing controller's step clock and energy ledger on recorded captures (P6).
//! Each bot's energy replies, own shots, deaths, kills and map boundaries drive a
//! `FiringController`; every reply is first checked against the controller's prediction (the
//! step the energy pins, the energy the ledger counted there, and when the clock expected that
//! step's messages), and only every `--anchor-every`-th reply anchors it, as a sparse poll would.
//! A shot sent `lead` ticks before its first affordable step is late when the step's messages
//! arrive more than `lead` ticks earlier than predicted, or when the ledger counted less energy
//! than there was (a missed tick per `rate / 60`). One JSON line per capture and bot.
use crate::world::{self, Ev};
use einsteinbot::firing::{FiringController, PollPolicy};
use einsteinbot::map_change::MapChangeDetector;
use einsteinbot::protocol::{Point, ServerEvent};
use serde_json::json;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const USAGE: &str = "Usage: devtool firing-replay [--db PATH] [--anchor-every N] CAPTURE_ID...
  JSON lines on stdout: one per capture and bot.";

pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let mut db = "einsteinbot.sqlite3".to_owned();
    let mut anchor_every = 5usize;
    let mut captures = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--db" => db = args.next().ok_or(USAGE)?,
            "--anchor-every" => {
                anchor_every = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|&n| n > 0)
                    .ok_or(USAGE)?
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            _ => captures.push(arg.parse::<i64>().map_err(|_| USAGE.to_owned())?),
        }
    }
    if captures.is_empty() {
        return Err(USAGE.into());
    }
    let connection = world::open(&db)?;
    for capture in captures {
        let events = world::capture_events(&connection, capture)?;
        let bots: Vec<String> = events
            .iter()
            .filter_map(|ev| ev.bot.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        for bot in bots {
            println!("{}", replay(capture, &bot, &events, anchor_every));
        }
    }
    Ok(())
}

fn quantile(values: &mut [f64], q: f64) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    (!values.is_empty()).then(|| values[((values.len() - 1) as f64 * q).round() as usize])
}

fn replay(capture: i64, bot: &str, events: &[Ev], anchor_every: usize) -> serde_json::Value {
    let base = Instant::now();
    let first_ts = events.first().map_or(0, |ev| ev.ts);
    let instant = |ts: i64| base + Duration::from_millis((ts - first_ts).max(0) as u64);
    let mut firing = FiringController::<()>::new(base, PollPolicy::Ledger, 2);
    let mut boundaries = MapChangeDetector::default();
    let mut own = None;
    let mut positions: BTreeMap<u32, Point> = BTreeMap::new();
    let mut last_end: Option<(u32, Point)> = None;
    let mut replies = 0usize;
    let mut rate_learned_at = None;
    let mut residuals = Vec::new();
    let mut clock_errors = Vec::new();
    let mut late = [0usize; 3];
    let mut checks = 0usize;
    let mut pinned = 0usize;
    for ev in events {
        if ev.bot.as_ref().is_some_and(|name| name != bot) {
            continue;
        }
        let now = instant(ev.ts);
        if boundaries.observe(&ev.event).is_some() {
            firing.map_reset(now);
        }
        match &ev.event {
            ServerEvent::OwnId { player_id } => own = Some(*player_id),
            ServerEvent::PlayerPosition { player_id, x, y } => {
                let new = Point { x: *x, y: *y };
                let old = positions.insert(*player_id, new.clone());
                if old.as_ref() != Some(&new) {
                    let end = last_end.take();
                    if Some(*player_id) == own {
                        firing.own_placed(now);
                    } else if old.zip(end).is_some_and(|(old, (shooter, end))| {
                        Some(shooter) == own && (end.x - old.x).hypot(end.y - old.y) <= 12.0
                    }) {
                        firing.own_kill();
                    }
                }
            }
            ServerEvent::ShotFin {
                player_id, points, ..
            } => last_end = points.last().map(|end| (*player_id, end.clone())),
            ServerEvent::ShotBegin {
                player_id,
                angle,
                velocity,
            } if Some(*player_id) == own => {
                if *velocity == 3.0 && angle.fract() != 0.0 {
                    firing.own_death(now);
                } else {
                    firing.own_shot_begin(now, *velocity, *angle);
                }
            }
            ServerEvent::OwnEnergy { energy, .. } => {
                let energy = *energy;
                let ledger = firing.ledger();
                if let (Some(per_step), true, Some(clock_step)) = (
                    ledger.per_step(),
                    ledger.exact(),
                    firing.clock().step_at(now),
                ) && energy < 199.0
                {
                    // The step whose ledger energy matches the reply, near the clock's estimate.
                    let near = clock_step.round() as i64;
                    let step = (near - 30..=near + 30).find(|&step| {
                        ledger
                            .energy_at(step)
                            .is_some_and(|counted| (counted - energy).abs() < per_step / 2.0)
                    });
                    let predicted = ledger.energy_at(near).unwrap();
                    let (step, residual) = match step {
                        Some(step) => (step, energy - ledger.energy_at(step).unwrap()),
                        None => (near, energy - predicted),
                    };
                    let error_ms = {
                        let expected = firing.clock().time_of(step).unwrap();
                        if now >= expected {
                            (now - expected).as_secs_f64() * 1000.0
                        } else {
                            -(expected - now).as_secs_f64() * 1000.0
                        }
                    };
                    let period = firing.clock().period_ms();
                    checks += 1;
                    pinned += usize::from(firing.clock().pinned());
                    residuals.push(residual);
                    clock_errors.push(error_ms);
                    // Ledger: counted less than there was, so the send comes this much late.
                    let ledger_late = (residual / per_step).floor().max(0.0);
                    for lead in 0..3 {
                        let clock_late = ((-error_ms - lead as f64 * period) / period)
                            .ceil()
                            .max(0.0);
                        late[lead] += usize::from(ledger_late.max(clock_late) >= 1.0);
                    }
                }
                if replies % anchor_every == 0 || !firing.ledger().exact() {
                    firing.energy_reply(now, energy);
                }
                replies += 1;
                if rate_learned_at.is_none() && firing.ledger().per_step().is_some() {
                    rate_learned_at = Some(replies);
                }
            }
            _ => {}
        }
    }
    let rate = firing.ledger().per_step().map(|p| p * 60.0);
    let per_step = firing.ledger().per_step().unwrap_or(f64::NAN);
    let residual_misses = residuals
        .iter()
        .filter(|r| r.abs() > per_step / 2.0)
        .count();
    let mut abs_residuals: Vec<f64> = residuals.iter().map(|r| r.abs()).collect();
    let share = |n: usize| (checks > 0).then(|| n as f64 / checks as f64);
    json!({
        "capture": capture,
        "bot": bot,
        "replies": replies,
        "anchor_every": anchor_every,
        "rate": rate,
        "rate_learned_at_reply": rate_learned_at,
        "checks": checks,
        "pinned_share": share(pinned),
        "residual_abs_p50": quantile(&mut abs_residuals, 0.5),
        "residual_abs_p99": quantile(&mut abs_residuals, 0.99),
        "residual_misses": residual_misses,
        "clock_error_ms_p01": quantile(&mut clock_errors, 0.01),
        "clock_error_ms_p10": quantile(&mut clock_errors, 0.1),
        "clock_error_ms_p50": quantile(&mut clock_errors, 0.5),
        "clock_error_ms_p90": quantile(&mut clock_errors, 0.9),
        "late_share_lead0": share(late[0]),
        "late_share_lead1": share(late[1]),
        "late_share_lead2": share(late[2]),
    })
}
