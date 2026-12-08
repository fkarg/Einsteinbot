use crate::protocol::{Point, ServerEvent};
use crate::tui;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const STARTUP_POLL: Duration = Duration::from_millis(100);

pub(super) struct Admission {
    pub(super) peer: SocketAddr,
    pub(super) at: Instant,
}

#[derive(Default)]
pub(super) struct SessionStartup {
    pub(super) remote_round: Option<Arc<Mutex<RemoteRound>>>,
    pub(super) ready: Option<mpsc::SyncSender<Admission>>,
    pub(super) admitted: bool,
}

#[derive(Default)]
pub(super) struct RemoteRound {
    epoch: u64,
    positions: BTreeMap<u32, Point>,
    roster_confirmed: bool,
}

impl RemoteRound {
    pub(super) fn observe(&mut self, event: &ServerEvent, boundary: Option<&[(u32, f32, f32)]>) {
        if let Some(positions) = boundary {
            self.epoch += 1;
            self.positions = positions
                .iter()
                .map(|&(id, x, y)| (id, Point { x, y }))
                .collect();
            self.roster_confirmed = false;
        }
        match event {
            ServerEvent::PlayerPosition { player_id, x, y } => {
                self.positions.insert(*player_id, Point { x: *x, y: *y });
                self.roster_confirmed = false;
            }
            ServerEvent::PlayerLeave { player_id } => {
                self.positions.remove(player_id);
            }
            // The server sends a reset's positions together before handling the energy request.
            ServerEvent::OwnEnergy { .. } => self.roster_confirmed = true,
            _ => {}
        }
    }

    pub(super) fn confirm_join(
        &self,
        id: u32,
        position: &Point,
        estimated_epoch: Option<u64>,
    ) -> Option<u64> {
        (self.roster_confirmed
            && self.positions.get(&id) == Some(position)
            && estimated_epoch.is_none_or(|epoch| epoch == self.epoch))
        .then_some(self.epoch)
    }
}

pub(super) fn wait_for_remote_client(
    previous: &mpsc::Receiver<Admission>,
    running: &AtomicBool,
    spacing: Duration,
    name: &str,
) -> Option<SocketAddr> {
    let admission = loop {
        if !running.load(Ordering::SeqCst) {
            return None;
        }
        match previous.recv_timeout(STARTUP_POLL) {
            Ok(admission) => break admission,
            Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
        }
    };
    tui::note(format!(
        "Waiting {} s before connecting {name}",
        spacing.as_secs()
    ));
    while running.load(Ordering::SeqCst) {
        let remaining = spacing.saturating_sub(admission.at.elapsed());
        if remaining.is_zero() {
            return Some(admission.peer);
        }
        std::thread::sleep(remaining.min(STARTUP_POLL));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_join_waits_for_matching_round_and_position() {
        let mut round = RemoteRound::default();
        let old = Point { x: 100.0, y: 200.0 };
        let new = Point { x: 300.0, y: 400.0 };
        let position = |point: &Point| ServerEvent::PlayerPosition {
            player_id: 2,
            x: point.x,
            y: point.y,
        };
        round.observe(&position(&old), None);
        assert_eq!(round.confirm_join(2, &new, Some(0)), None);
        // The extra's slot can move before the canonical stream has seen the full reset.
        round.observe(&position(&new), None);
        assert_eq!(round.confirm_join(2, &new, Some(0)), None);

        round.observe(&position(&new), Some(&[(2, 300.0, 400.0)]));
        assert_eq!(round.confirm_join(2, &old, Some(1)), None);
        assert_eq!(round.confirm_join(2, &new, Some(0)), None);
        assert_eq!(round.confirm_join(2, &new, Some(1)), None);
        round.observe(
            &ServerEvent::OwnEnergy {
                player_id: 1,
                energy: 20.0,
            },
            None,
        );
        assert_eq!(round.confirm_join(2, &new, Some(1)), Some(1));
        assert_eq!(round.confirm_join(2, &new, None), Some(1));
    }
}
