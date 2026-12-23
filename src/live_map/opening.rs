//! Sparse estimation beside the ordinary one. A worker consumes the newest pending prefix.
//! Ordinary estimation continues independently and is always the fallback.
use crate::{
    estimator::{ResidualGate, sparse},
    map::PlanetMap,
    protocol::ServerEvent,
    simulation::ShotObservation,
    strategy::{MapBelief, SparsePolicy},
};
use std::{sync::mpsc, time::Instant};

struct Request {
    epoch: usize,
    paths: Vec<ShotObservation>,
    received: Instant,
}

struct ResultMap {
    epoch: usize,
    n: usize,
    map: PlanetMap,
}

pub(super) struct Opening {
    epoch: usize,
    seen: Vec<ShotObservation>,
    requests: mpsc::Sender<Request>,
    results: mpsc::Receiver<ResultMap>,
    current: Option<MapBelief>,
    policy: SparsePolicy,
    sent: usize,
    version: u64,
}

pub(crate) fn live_policy(workers: usize) -> SparsePolicy {
    if workers == 1 {
        SparsePolicy::Refined
    } else {
        SparsePolicy::Until(96)
    }
}

/// Earliest path count where a quiet ordinary map (`ResidualGate::ScaleBelowThreshold`)
/// can take over aiming and pause background sparse refits.
const QUIET_HANDOFF_PATHS: usize = 48;

fn checkpoint(n: usize) -> bool {
    matches!(n, 3 | 4 | 6 | 8 | 12 | 16 | 24 | 32 | 44 | 60 | 96)
        || (n >= 128 && n.is_multiple_of(64))
}

impl Opening {
    fn finished(&self) -> bool {
        matches!(self.policy, SparsePolicy::Until(end) if self.seen.len() >= end)
    }

    fn allows_quiet_handoff(&self) -> bool {
        matches!(self.policy, SparsePolicy::Refined | SparsePolicy::Until(_))
    }

    pub fn start(policy: SparsePolicy, timings: bool) -> Self {
        let (requests, rx) = mpsc::channel::<Request>();
        let (tx, results) = mpsc::channel();
        std::thread::spawn(move || {
            let mut paths = Vec::new();
            let mut prev = Vec::new();
            let mut epoch = 0;
            let mode = if matches!(policy, SparsePolicy::Until(_)) {
                sparse::Mode::Full
            } else {
                sparse::Mode::Refined
            };
            while let Ok(first) = rx.recv() {
                // Each batch contains only new paths. Coalesce fits, never evidence.
                let mut received = first.received;
                for batch in std::iter::once(first).chain(rx.try_iter()) {
                    if epoch != batch.epoch {
                        paths.clear();
                        prev.clear();
                        epoch = batch.epoch;
                    }
                    paths.extend(batch.paths);
                    received = batch.received;
                }
                let n = paths.len();
                let start = Instant::now();
                let planets = sparse::fit_with_prev(&paths, &prev, mode);
                if timings {
                    eprintln!(
                        "SPARSE {n} {} {}",
                        start.elapsed().as_micros(),
                        received.elapsed().as_micros()
                    );
                }
                if !planets.is_empty() {
                    prev = planets.clone();
                    if tx
                        .send(ResultMap {
                            epoch,
                            n,
                            map: PlanetMap { planets },
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }
        });
        Self {
            epoch: 0,
            seen: vec![],
            requests,
            results,
            current: None,
            policy,
            sent: 0,
            version: 0,
        }
    }

    pub fn reset(&mut self) {
        self.epoch += 1;
        self.seen.clear();
        self.sent = 0;
        self.current = None;
    }

    pub fn observe(&mut self, event: &ServerEvent, received: Instant, ordinary_quiet: bool) {
        if self.finished() {
            return;
        }
        if let Ok(shot) = ShotObservation::try_from(event)
            && !self.seen.contains(&shot)
        {
            self.seen.push(shot);
            let n = self.seen.len();
            let pause_while_quiet =
                self.allows_quiet_handoff() && n >= QUIET_HANDOFF_PATHS && ordinary_quiet;
            if !self.finished() && !pause_while_quiet && checkpoint(n) {
                let _ = self.requests.send(Request {
                    epoch: self.epoch,
                    paths: self.seen[self.sent..].to_vec(),
                    received,
                });
                self.sent = n;
            }
        }
    }

    /// Take finished fits. The version rises whenever the map to aim with changed, so each
    /// client can tell on its own whether it has seen the change.
    pub fn version(&mut self) -> u64 {
        self.version += u64::from(self.poll());
        self.version
    }

    fn poll(&mut self) -> bool {
        if self.finished() {
            return self.current.take().is_some();
        }
        let mut changed = false;
        loop {
            let answer = match self.results.try_recv() {
                Ok(answer) => answer,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    return self.current.take().is_some() || changed;
                }
            };
            if answer.epoch == self.epoch {
                let mut b = MapBelief::new(answer.map, None);
                b.paths_fitted = Some(answer.n);
                self.current = Some(b);
                changed = true;
            }
        }
        changed
    }

    pub fn select(
        &self,
        gate_from: Option<usize>,
        pending: usize,
        ordinary: Option<&MapBelief>,
    ) -> Option<&MapBelief> {
        // A low residual is evidence for this publication only. Reconsider
        // when new observations expose errors in the ordinary map.
        if self.allows_quiet_handoff()
            && self.seen.len() >= QUIET_HANDOFF_PATHS
            && ordinary.is_some_and(|b| {
                matches!(
                    b.residual_correction_unavailable_reason,
                    Some(ResidualGate::ScaleBelowThreshold)
                )
            })
        {
            return None;
        }
        if gate_from.is_some_and(|start| self.seen.len() >= start)
            && pending < 3
            && ordinary.is_some_and(|b| b.unmatched_contacts == 0)
        {
            return None;
        }
        self.belief()
    }

    fn belief(&self) -> Option<&MapBelief> {
        self.current.as_ref().filter(|_| !self.finished())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_estimation_keeps_refining_and_parallel_estimation_hands_off() {
        let parsed: crate::strategy::TargetingSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed.sparse_policy, None);
        for cores in [1, 2, 3, 4, 10] {
            let (_, workers) = crate::strategy::live_compute_workers(cores, 1, true);
            assert_eq!(
                live_policy(workers),
                if cores <= 3 {
                    SparsePolicy::Refined
                } else {
                    SparsePolicy::Until(96)
                }
            );
        }
    }

    #[test]
    fn late_fits_continue_at_regular_intervals() {
        let checkpoints: Vec<_> = (96..=321).filter(|&n| checkpoint(n)).collect();
        assert_eq!(checkpoints, [96, 128, 192, 256, 320]);
    }

    #[test]
    fn checkpoints_send_only_new_evidence_and_restart_on_reset() {
        let (requests, rx) = mpsc::channel();
        let mut worker = Opening {
            requests,
            ..Opening::start(SparsePolicy::Refined, false)
        };
        for epoch in 0..2 {
            for i in 0..8 {
                let event = ServerEvent::ShotFin {
                    player_id: 1,
                    angle: f64::from(i),
                    velocity: 4.,
                    points: vec![],
                };
                worker.observe(&event, Instant::now(), false);
                worker.observe(&event, Instant::now(), false);
            }
            let batches: Vec<_> = rx.try_iter().map(|r| (r.epoch, r.paths.len())).collect();
            assert_eq!(batches, [(epoch, 3), (epoch, 1), (epoch, 2), (epoch, 2)]);
            worker.reset();
        }
    }

    #[test]
    fn a_quiet_ordinary_map_is_preferred_only_while_the_evidence_supports_it() {
        let mut worker = Opening::start(SparsePolicy::Refined, false);
        let mut ordinary = MapBelief::new(PlanetMap { planets: vec![] }, None);
        worker.current = Some(ordinary.clone());
        ordinary.residual_correction_unavailable_reason = Some(ResidualGate::ScaleBelowThreshold);
        let shot = ShotObservation {
            player_id: 1,
            velocity: 5.,
            angle_degrees: 0.,
            points: vec![],
        };
        worker.seen = vec![shot.clone(); QUIET_HANDOFF_PATHS - 1];
        assert!(worker.select(None, 0, Some(&ordinary)).is_some());
        worker.seen.push(shot);
        assert!(worker.select(None, 0, Some(&ordinary)).is_none());
        assert!(worker.select(None, 0, None).is_some());
        ordinary.residual_correction_unavailable_reason =
            Some(ResidualGate::MagnitudeBelowThreshold);
        assert!(worker.select(None, 0, Some(&ordinary)).is_some());
    }

    #[test]
    fn quiet_ordinary_pauses_sparse_dispatch_and_resumes_with_all_evidence() {
        let (requests, rx) = mpsc::channel();
        let mut worker = Opening {
            requests,
            ..Opening::start(SparsePolicy::Refined, false)
        };
        let event = |id| ServerEvent::ShotFin {
            player_id: 1,
            angle: f64::from(id),
            velocity: 4.,
            points: vec![],
        };
        for i in 0..44 {
            worker.observe(&event(i), Instant::now(), false);
        }
        let _: Vec<_> = rx.try_iter().collect();
        // While ordinary is quiet from n >= 48, checkpoint 60 is skipped.
        for i in 44..60 {
            worker.observe(&event(i), Instant::now(), true);
        }
        assert_eq!(rx.try_iter().count(), 0);
        // Once ordinary is no longer quiet, checkpoint 96 sends all paths since 44.
        for i in 60..96 {
            worker.observe(&event(i), Instant::now(), false);
        }
        let batches: Vec<_> = rx.try_iter().map(|r| r.paths.len()).collect();
        assert_eq!(batches, [52]);
    }

    #[test]
    fn only_distinct_finishes_advance_the_cutoff() {
        let mut worker = Opening::start(SparsePolicy::Until(60), false);
        let event = |id| ServerEvent::ShotFin {
            player_id: 1,
            angle: f64::from(id),
            velocity: 4.,
            points: vec![],
        };
        for i in 0..59 {
            worker.observe(&event(i), Instant::now(), false);
        }
        worker.current = Some(MapBelief::new(PlanetMap { planets: vec![] }, None));
        worker.observe(&event(58), Instant::now(), false);
        assert!(worker.belief().is_some());
        worker.observe(&event(59), Instant::now(), false);
        assert!(worker.belief().is_none());
        assert!(worker.poll());
        assert!(!worker.poll());
    }

    #[test]
    fn overlap_uses_ordinary_when_it_has_caught_up_and_explains_contacts() {
        let mut worker = Opening::start(SparsePolicy::Until(192), false);
        let mut ordinary = MapBelief::new(PlanetMap { planets: vec![] }, None);
        worker.current = Some(ordinary.clone());
        let event = ServerEvent::ShotFin {
            player_id: 1,
            angle: 55.,
            velocity: 4.,
            points: vec![],
        };
        // Use the first arrival as the experimental gate boundary.
        assert!(worker.select(Some(1), 0, Some(&ordinary)).is_some());
        worker.observe(&event, Instant::now(), false);
        assert!(worker.select(Some(1), 2, Some(&ordinary)).is_none());
        assert!(worker.select(Some(1), 3, Some(&ordinary)).is_some());
        assert!(worker.select(Some(1), 0, None).is_some());
        assert!(worker.select(None, 0, Some(&ordinary)).is_some());
        ordinary.unmatched_contacts = 1;
        assert!(worker.select(Some(1), 0, Some(&ordinary)).is_some());
    }

    #[test]
    fn disconnect_releases_the_last_map() {
        let (tx, results) = mpsc::channel();
        let mut worker = Opening {
            results,
            ..Opening::start(SparsePolicy::Until(60), false)
        };
        tx.send(ResultMap {
            epoch: 0,
            n: 5,
            map: PlanetMap { planets: vec![] },
        })
        .unwrap();
        assert!(worker.poll());
        assert!(worker.belief().is_some());
        drop(tx);
        assert!(worker.poll());
        assert!(worker.belief().is_none());
    }

    #[test]
    fn every_reader_sees_a_new_map_once() {
        let (tx, results) = mpsc::channel();
        let mut worker = Opening {
            results,
            ..Opening::start(SparsePolicy::Until(60), false)
        };
        assert_eq!(worker.version(), 0);
        tx.send(ResultMap {
            epoch: 0,
            n: 5,
            map: PlanetMap { planets: vec![] },
        })
        .unwrap();
        // The first reader takes the fit, the second still learns of it.
        assert_eq!(worker.version(), 1);
        assert_eq!(worker.version(), 1);
    }

    #[test]
    fn a_late_result_cannot_replace_the_new_map() {
        let (tx, results) = mpsc::channel();
        let mut worker = Opening {
            results,
            ..Opening::start(SparsePolicy::Until(60), false)
        };
        worker.reset();
        tx.send(ResultMap {
            epoch: 0,
            n: 5,
            map: PlanetMap { planets: vec![] },
        })
        .unwrap();
        tx.send(ResultMap {
            epoch: 1,
            n: 8,
            map: PlanetMap { planets: vec![] },
        })
        .unwrap();
        assert!(worker.poll());
        assert_eq!(worker.current.as_ref().unwrap().paths_fitted, Some(8));
        tx.send(ResultMap {
            epoch: 0,
            n: 12,
            map: PlanetMap { planets: vec![] },
        })
        .unwrap();
        assert!(!worker.poll());
        assert_eq!(worker.current.unwrap().paths_fitted, Some(8));
    }
}
