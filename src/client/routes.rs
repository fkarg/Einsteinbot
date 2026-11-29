use crate::protocol::Point;
use crate::strategy::{BotState, PreparedRoute, TargetingPolicy, TargetingSettings};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const REFRESH_INTERVAL: Duration = Duration::from_millis(300);

pub(super) struct RouteBatch {
    epoch: u64,
    pub belief_version: Option<u64>,
    own: u32,
    origin: Point,
    pub routes: Arc<[PreparedRoute]>,
    pub search_time: Duration,
    pub ready_at: Instant,
}

struct Work {
    epoch: u64,
    belief_version: Option<u64>,
    state: BotState,
    settings: TargetingSettings,
    reply: mpsc::Sender<RouteBatch>,
}

/// A manager-wide, duty-limited Newton worker. Only the idle slot accepts work.
pub(super) struct RoutePool {
    tasks: Option<mpsc::SyncSender<Work>>,
    idle: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl RoutePool {
    pub fn spawn() -> io::Result<Self> {
        let (tasks, jobs) = mpsc::sync_channel::<Work>(1);
        let idle = Arc::new(AtomicBool::new(true));
        let slot = Arc::clone(&idle);
        let worker = thread::Builder::new()
            .name("target-routes".into())
            .spawn(move || {
                while let Ok(work) = jobs.recv() {
                    let now = Instant::now();
                    let own = work
                        .state
                        .own_id()
                        .expect("placement checked before submission");
                    let origin = work.state.player_positions()[&own].clone();
                    let routes = TargetingPolicy::new(work.settings).prepare_routes(&work.state);
                    let search_time = now.elapsed();
                    let _ = work.reply.send(RouteBatch {
                        epoch: work.epoch,
                        belief_version: work.belief_version,
                        own,
                        origin,
                        routes: routes.into(),
                        search_time,
                        ready_at: Instant::now(),
                    });
                    // Yield the shared CPU to estimation and full-search fallback.
                    thread::park_timeout(search_time * 9);
                    slot.store(true, Ordering::Release);
                }
            })?;
        Ok(Self {
            tasks: Some(tasks),
            idle,
            worker: Some(worker),
        })
    }

    fn try_submit(&self, request: impl FnOnce() -> Option<Work>) -> bool {
        if self
            .idle
            .compare_exchange(true, false, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            return false;
        }
        if request().is_some_and(|request| self.tasks.as_ref().unwrap().try_send(request).is_ok()) {
            true
        } else {
            self.idle.store(true, Ordering::Release);
            false
        }
    }
}

impl Drop for RoutePool {
    fn drop(&mut self) {
        self.tasks.take();
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

pub(super) struct RouteSearch<'a> {
    pool: &'a RoutePool,
    replies: mpsc::Receiver<RouteBatch>,
    reply: mpsc::Sender<RouteBatch>,
    last_submitted: Option<Instant>,
    pending: bool,
    // Old-roster routes can still propose an unchanged pair. Validation checks all blockers.
    batch: Option<RouteBatch>,
}

impl<'a> RouteSearch<'a> {
    pub fn new(pool: &'a RoutePool) -> Self {
        let (reply, replies) = mpsc::channel();
        Self {
            pool,
            replies,
            reply,
            last_submitted: None,
            pending: false,
            batch: None,
        }
    }

    pub fn accept_results(&mut self) {
        if let Ok(result) = self.replies.try_recv() {
            self.pending = false;
            self.batch = Some(result);
        }
    }

    pub fn start(
        &mut self,
        settings: TargetingSettings,
        snapshot: impl FnOnce() -> Option<(u64, Option<u64>, BotState)>,
    ) {
        if self.pending
            || self
                .last_submitted
                .is_some_and(|seen| seen.elapsed() < REFRESH_INTERVAL)
        {
            return;
        }
        if self.pool.try_submit(|| {
            let (epoch, belief_version, state) = snapshot()?;
            Some(Work {
                epoch,
                belief_version,
                state,
                settings,
                reply: self.reply.clone(),
            })
        }) {
            self.last_submitted = Some(Instant::now());
            self.pending = true;
        }
    }

    pub fn pending(&self) -> bool {
        self.pending
    }

    pub fn usable(&self, state: &BotState, epoch: u64) -> Option<&RouteBatch> {
        self.batch.as_ref().filter(|batch| {
            epoch == batch.epoch
                && state.own_id() == Some(batch.own)
                && state.player_positions().get(&batch.own) == Some(&batch.origin)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::ServerEvent;

    #[test]
    fn worker_publishes_routes_without_a_firing_request() {
        let pool = RoutePool::spawn().unwrap();
        let mut search = RouteSearch::new(&pool);
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        state.set_player_position(2, Point { x: 300.0, y: 100.0 });
        search.start(TargetingSettings::default(), || {
            Some((5, Some(7), state.clone()))
        });
        assert!(search.pending());
        let prepared = search.replies.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(prepared.belief_version, Some(7));
        assert!(!prepared.routes.is_empty());
        search.batch = Some(prepared);
        assert!(search.usable(&state, 5).is_some());
        assert!(search.usable(&state, 6).is_none());
        state.set_player_position(1, Point { x: 105.0, y: 100.0 });
        assert!(search.usable(&state, 5).is_none());
    }
}
