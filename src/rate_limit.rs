//! Outbound byte budget and command planning for one TCP connection.
//!
//! The server's limiter (`network.c`, `update_limits` and the `recv` path): every remote
//! connection starts with 512 bytes and gains one byte every three loop steps, capped at 512.
//! Each `recv` subtracts the bytes read; when the allowance drops below zero the server
//! disconnects the client (no queueing, no partial drop) and the address cannot reconnect for
//! about 10 s. Loopback (`127.0.0.1`, `::1`) is exempt. The refill is per loop step, so its
//! wall-clock rate is the server's step rate divided by three: about 20 bytes per second at
//! 60 steps per second, about 10 at the 30.5 steps per second measured from local Mac servers.
//!
//! [`ByteBudget`] mirrors that allowance on the client side from the step rate measured on this
//! connection, with a safety margin and the client's own 16 bytes-per-second cap.
//! [`CommandPlanner`] spends it: velocity only when the server's value changes, a reserve kept
//! for predicted hits, energy polls stretched when the budget runs low, and nothing sent that
//! the budget does not cover (a command is deferred instead, never queued behind a wait).

use crate::in_flight::DEFAULT_STEP_RATE;
use crate::protocol::{ClientCommand, CommandError};
use std::time::{Duration, Instant};

/// The server's per-connection allowance and its starting value.
pub const CAPACITY: f64 = 512.0;
/// Client-side refill cap (bytes per second), below the server's nominal 20 at 60 steps/s.
pub const MAX_REFILL: f64 = 16.0;
/// Server loop steps per byte of refill (`update_limits`: `counter % 3`).
const STEPS_PER_BYTE: f64 = 3.0;
/// Fraction of the measured server refill the client assumes: step-rate measurement jitter
/// and short server stalls (the server refills nothing while its loop is stalled).
const REFILL_MARGIN: f64 = 0.9;
/// Bytes only predicted hits may spend: about ten shots with a velocity change.
pub const HIT_RESERVE: f64 = 96.0;
/// Below this level energy polls are spaced out.
const TIGHT_LEVEL: f64 = 256.0;
const ENERGY_POLL_INTERVAL: Duration = Duration::from_secs(1);
const TIGHT_ENERGY_POLL_INTERVAL: Duration = Duration::from_secs(3);

/// Client-side mirror of the server's allowance for this connection.
#[derive(Clone, Debug)]
pub struct ByteBudget {
    level: f64,
    refill: f64,
    last: Instant,
}

impl ByteBudget {
    pub fn new(now: Instant) -> Self {
        Self {
            level: CAPACITY,
            refill: refill_for_step_rate(DEFAULT_STEP_RATE),
            last: now,
        }
    }

    /// Follow the server's measured loop pace (steps per second).
    pub fn set_step_rate(&mut self, steps_per_second: f64, now: Instant) {
        self.advance(now);
        self.refill = refill_for_step_rate(steps_per_second);
    }

    /// Assumed refill in bytes per second.
    pub fn refill(&self) -> f64 {
        self.refill
    }

    /// Bytes the server is assumed to still accept now.
    pub fn level(&mut self, now: Instant) -> f64 {
        self.advance(now);
        self.level
    }

    /// Spend `bytes` if at least `floor` bytes remain afterwards.
    pub fn try_spend(&mut self, bytes: usize, floor: f64, now: Instant) -> bool {
        self.advance(now);
        if self.level - bytes as f64 >= floor {
            self.level -= bytes as f64;
            true
        } else {
            false
        }
    }

    fn advance(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.level = (self.level + elapsed * self.refill).min(CAPACITY);
        self.last = self.last.max(now);
    }
}

fn refill_for_step_rate(steps_per_second: f64) -> f64 {
    let steps = if steps_per_second.is_finite() && steps_per_second > 0.0 {
        steps_per_second
    } else {
        DEFAULT_STEP_RATE
    };
    (REFILL_MARGIN * steps / STEPS_PER_BYTE).min(MAX_REFILL)
}

/// Who may spend the reserve.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Priority {
    /// A predicted hit: may spend the budget down to zero.
    Hit,
    /// Everything else (energy polls, approach and probe shots, the dummy policy): keeps
    /// [`HIT_RESERVE`] untouched.
    Routine,
}

impl Priority {
    fn floor(self) -> f64 {
        match self {
            Self::Hit => 0.0,
            Self::Routine => HIT_RESERVE,
        }
    }
}

/// Turns decisions into the fewest outbound bytes the budget allows.
#[derive(Clone, Debug)]
pub struct CommandPlanner {
    budget: ByteBudget,
    /// The velocity the server holds for us, when known. `initPlayer` resets it to 10 on join
    /// and on a new map (never on a respawn); both move our player, so any own position
    /// update forgets it.
    server_velocity: Option<f64>,
    last_energy_poll: Option<Instant>,
}

impl CommandPlanner {
    pub fn new(now: Instant) -> Self {
        Self {
            budget: ByteBudget::new(now),
            server_velocity: None,
            last_energy_poll: None,
        }
    }

    pub fn budget(&mut self) -> &mut ByteBudget {
        &mut self.budget
    }

    /// Our player was placed (join, respawn or new map): the server velocity may be reset.
    pub fn own_player_placed(&mut self) {
        self.server_velocity = None;
    }

    /// Connection setup (name, protocol): always fits a fresh budget.
    pub fn setup(&mut self, command: ClientCommand, now: Instant) -> Result<ClientCommand, String> {
        let bytes = command
            .wire_line()
            .map_err(|error| error.to_string())?
            .len();
        if self.budget.try_spend(bytes, 0.0, now) {
            Ok(command)
        } else {
            Err(format!(
                "{bytes}-byte setup command exceeds the byte budget"
            ))
        }
    }

    /// The commands of one shot, or `None` when the budget cannot cover it at this priority
    /// (the shot is deferred to a later decision, never queued).
    pub fn shot(
        &mut self,
        velocity: f64,
        angle: f64,
        priority: Priority,
        now: Instant,
    ) -> Result<Option<Vec<ClientCommand>>, CommandError> {
        let mut commands = Vec::with_capacity(2);
        if self.server_velocity != Some(velocity) {
            commands.push(ClientCommand::SetVelocity { velocity });
        }
        commands.push(ClientCommand::SetAngle { angle });
        let mut bytes = 0;
        for command in &commands {
            bytes += command.wire_line()?.len();
        }
        if !self.budget.try_spend(bytes, priority.floor(), now) {
            return Ok(None);
        }
        self.server_velocity = Some(velocity);
        Ok(Some(commands))
    }

    /// An energy request when one is due and the budget allows it: every second, every three
    /// seconds below `TIGHT_LEVEL`, never into the hit reserve.
    pub fn energy_poll(&mut self, now: Instant) -> Option<ClientCommand> {
        let interval = if self.budget.level(now) < TIGHT_LEVEL {
            TIGHT_ENERGY_POLL_INTERVAL
        } else {
            ENERGY_POLL_INTERVAL
        };
        if self
            .last_energy_poll
            .is_some_and(|last| now.saturating_duration_since(last) < interval)
        {
            return None;
        }
        let command = ClientCommand::RequestEnergy;
        let bytes = command.wire_line().map(|line| line.len()).unwrap_or(2);
        if !self.budget.try_spend(bytes, Priority::Routine.floor(), now) {
            return None;
        }
        self.last_energy_poll = Some(now);
        Some(command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wire_bytes(commands: &[ClientCommand]) -> usize {
        commands
            .iter()
            .map(|command| command.wire_line().unwrap().len())
            .sum()
    }

    #[test]
    fn budget_mirrors_the_server_refill_with_margin_and_cap() {
        let start = Instant::now();
        let mut budget = ByteBudget::new(start);
        // Before any measurement: the local default of 30.5 steps/s, 0.9 * 30.5 / 3 bytes/s.
        assert!((budget.refill() - 9.15).abs() < 1e-9);
        budget.set_step_rate(60.0, start);
        assert_eq!(budget.refill(), MAX_REFILL);
        budget.set_step_rate(30.0, start);
        assert!((budget.refill() - 9.0).abs() < 1e-9);
        budget.set_step_rate(f64::NAN, start);
        assert!((budget.refill() - 9.15).abs() < 1e-9);

        budget.set_step_rate(30.0, start);
        assert!(budget.try_spend(512, 0.0, start));
        assert!(!budget.try_spend(1, 0.0, start));
        // One second at 9 bytes/s refills nine bytes, never above the 512-byte capacity.
        let later = start + Duration::from_secs(1);
        assert!((budget.level(later) - 9.0).abs() < 1e-9);
        assert!(!budget.try_spend(10, 0.0, later));
        assert!(budget.try_spend(9, 0.0, later));
        assert_eq!(budget.level(start + Duration::from_secs(3600)), CAPACITY);
    }

    #[test]
    fn spending_respects_the_floor_and_a_stale_clock() {
        let start = Instant::now();
        let mut budget = ByteBudget::new(start);
        assert!(budget.try_spend(400, HIT_RESERVE, start));
        assert!(!budget.try_spend(20, HIT_RESERVE, start));
        assert!(budget.try_spend(20, 0.0, start));
        // An instant before the last one refills nothing and does not rewind the clock.
        let earlier = start - Duration::from_millis(1);
        assert!((budget.level(earlier) - 92.0).abs() < 1e-9);
    }

    #[test]
    fn velocity_is_sent_only_when_the_server_value_may_differ() {
        let now = Instant::now();
        let mut planner = CommandPlanner::new(now);
        let first = planner
            .shot(5.0, -45.0, Priority::Routine, now)
            .unwrap()
            .unwrap();
        assert_eq!(
            first,
            [
                ClientCommand::SetVelocity { velocity: 5.0 },
                ClientCommand::SetAngle { angle: -45.0 }
            ]
        );
        assert_eq!(wire_bytes(&first), "v 5\n-45\n".len());
        let same = planner
            .shot(5.0, 30.0, Priority::Routine, now)
            .unwrap()
            .unwrap();
        assert_eq!(same, [ClientCommand::SetAngle { angle: 30.0 }]);
        let changed = planner
            .shot(7.0, 30.0, Priority::Routine, now)
            .unwrap()
            .unwrap();
        assert_eq!(changed.len(), 2);
        // A respawn or new map may have reset the server's velocity to 10.
        planner.own_player_placed();
        let placed = planner
            .shot(7.0, 30.0, Priority::Routine, now)
            .unwrap()
            .unwrap();
        assert_eq!(placed.len(), 2);
    }

    #[test]
    fn the_reserve_is_kept_for_hits_and_a_deferred_shot_changes_nothing() {
        let now = Instant::now();
        let mut planner = CommandPlanner::new(now);
        assert!(planner.budget().try_spend(512 - 100, 0.0, now));
        // 100 bytes left: a routine shot of 8 bytes would cut into the 96-byte reserve.
        assert_eq!(
            planner.shot(12.0, 45.0, Priority::Routine, now).unwrap(),
            None
        );
        assert_eq!(planner.budget().level(now), 100.0);
        // The deferred shot did not update the velocity the server holds.
        let hit = planner
            .shot(12.0, 45.0, Priority::Hit, now)
            .unwrap()
            .unwrap();
        assert_eq!(hit.len(), 2);
        assert!(planner.budget().try_spend(91, 0.0, now));
        // One byte left: even a hit is deferred rather than overrunning the server.
        assert_eq!(planner.shot(12.0, 45.0, Priority::Hit, now).unwrap(), None);
    }

    #[test]
    fn energy_polls_are_spaced_out_when_tight_and_never_enter_the_reserve() {
        let start = Instant::now();
        let mut planner = CommandPlanner::new(start);
        assert_eq!(
            planner.energy_poll(start),
            Some(ClientCommand::RequestEnergy)
        );
        assert_eq!(
            planner.energy_poll(start + Duration::from_millis(999)),
            None
        );
        let second = start + Duration::from_secs(1);
        assert_eq!(
            planner.energy_poll(second),
            Some(ClientCommand::RequestEnergy)
        );

        assert!(planner.budget().try_spend(300, 0.0, second));
        // About 208 bytes left (below 256): one second is no longer enough.
        assert_eq!(planner.energy_poll(second + Duration::from_secs(1)), None);
        let third = second + Duration::from_secs(3);
        assert_eq!(
            planner.energy_poll(third),
            Some(ClientCommand::RequestEnergy)
        );

        let fourth = third + Duration::from_secs(3);
        let level = planner.budget().level(fourth);
        assert!(
            planner
                .budget()
                .try_spend((level - HIT_RESERVE - 1.0) as usize, 0.0, fourth)
        );
        assert_eq!(planner.energy_poll(fourth), None);
    }
}
