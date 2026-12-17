//! Single-client devtool trial. A worker consumes the newest pending prefix.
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
    pub fn start(end: usize) -> Self {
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
                eprintln!(
                    "SPARSE {n} {} {}",
                    start.elapsed().as_micros(),
                    job.received.elapsed().as_micros()
                );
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
            if n < self.end && [5, 8, 12, 16, 24, 32, 44, 60].contains(&n) {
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

    pub fn belief(&self) -> Option<&MapBelief> {
        self.current.as_ref().filter(|_| self.seen.len() < self.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_distinct_finishes_advance_the_cutoff() {
        let mut worker = Opening::start(60);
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
    fn disconnect_releases_the_last_map() {
        let (tx, results) = mpsc::channel();
        let mut worker = Opening {
            results,
            ..Opening::start(60)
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
            ..Opening::start(60)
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
