//! Single-client opening. A worker consumes the newest pending prefix.
//! Ordinary estimation continues independently and is always the fallback.
use crate::{
    estimator::sparse, map::PlanetMap, protocol::ServerEvent, simulation::ShotObservation,
    strategy::MapBelief,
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
    end: usize,
}

impl Opening {
    pub fn start(end: usize, timings: bool) -> Self {
        let (requests, rx) = mpsc::channel::<Request>();
        let (tx, results) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(mut job) = rx.recv() {
                for newer in rx.try_iter() {
                    job = newer;
                }
                let n = job.paths.len();
                let start = Instant::now();
                let planets = sparse::fit(&job.paths, sparse::Mode::Full);
                if timings {
                    eprintln!(
                        "SPARSE {n} {} {}",
                        start.elapsed().as_micros(),
                        job.received.elapsed().as_micros()
                    );
                }
                if !planets.is_empty()
                    && tx
                        .send(ResultMap {
                            epoch: job.epoch,
                            n,
                            map: PlanetMap { planets },
                        })
                        .is_err()
                {
                    break;
                }
            }
        });
        Self {
            epoch: 0,
            seen: vec![],
            requests,
            results,
            current: None,
            end,
        }
    }

    pub fn reset(&mut self) {
        self.epoch += 1;
        self.seen.clear();
        self.current = None;
    }

    pub fn observe(&mut self, event: &ServerEvent, received: Instant) {
        if self.seen.len() >= self.end {
            return;
        }
        if let Ok(shot) = ShotObservation::try_from(event)
            && !self.seen.contains(&shot)
        {
            self.seen.push(shot);
            let n = self.seen.len();
            if n < self.end && [5, 8, 12, 16, 24, 32, 44, 60, 96, 128].contains(&n) {
                let _ = self.requests.send(Request {
                    epoch: self.epoch,
                    paths: self.seen.clone(),
                    received,
                });
            }
        }
    }

    pub fn poll(&mut self) -> bool {
        if self.seen.len() >= self.end {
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
        if gate_from.is_some_and(|start| self.seen.len() >= start)
            && pending < 3
            && ordinary.is_some_and(|b| b.unmatched_contacts == 0)
        {
            return None;
        }
        self.belief()
    }

    fn belief(&self) -> Option<&MapBelief> {
        self.current.as_ref().filter(|_| self.seen.len() < self.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_client_uses_sparse_until_96() {
        let settings = crate::strategy::TargetingSettings::default();
        assert_eq!(settings.sparse_until, Some(96));
        let parsed: crate::strategy::TargetingSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed.sparse_until, Some(96));
    }

    #[test]
    fn only_distinct_finishes_advance_the_cutoff() {
        let mut worker = Opening::start(60, false);
        let event = |id| ServerEvent::ShotFin {
            player_id: 1,
            angle: f64::from(id),
            velocity: 4.,
            points: vec![],
        };
        for i in 0..59 {
            worker.observe(&event(i), Instant::now());
        }
        worker.current = Some(MapBelief::new(PlanetMap { planets: vec![] }, None));
        worker.observe(&event(58), Instant::now());
        assert!(worker.belief().is_some());
        worker.observe(&event(59), Instant::now());
        assert!(worker.belief().is_none());
        assert!(worker.poll());
        assert!(!worker.poll());
    }

    #[test]
    fn overlap_uses_ordinary_when_it_has_caught_up_and_explains_contacts() {
        let mut worker = Opening::start(192, false);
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
        worker.observe(&event, Instant::now());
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
            ..Opening::start(60, false)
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
    fn a_late_result_cannot_replace_the_new_map() {
        let (tx, results) = mpsc::channel();
        let mut worker = Opening {
            results,
            ..Opening::start(60, false)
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
