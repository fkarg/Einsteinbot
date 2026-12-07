use crate::in_flight::FlightPaths;
use crate::strategy::{BotState, PreparedRoute, TargetingPolicy, TargetingSettings};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const REFRESH_INTERVAL: Duration = Duration::from_millis(300);

type Prepare = dyn FnMut(
        TargetingSettings,
        &BotState,
        &mut dyn FnMut(Vec<PreparedRoute>, usize) -> bool,
    ) -> (Vec<PreparedRoute>, Option<usize>)
    + Send;

pub struct RoutePreparation {
    samples: usize,
    prepare: Box<Prepare>,
}

impl RoutePreparation {
    pub fn new(
        samples: usize,
        prepare: impl FnMut(
            TargetingSettings,
            &BotState,
            &mut dyn FnMut(Vec<PreparedRoute>, usize) -> bool,
        ) -> (Vec<PreparedRoute>, Option<usize>)
        + Send
        + 'static,
    ) -> Self {
        Self {
            samples,
            prepare: Box::new(prepare),
        }
    }
}

pub(super) struct RouteBatch {
    epoch: u64,
    pub belief_version: Option<u64>,
    pub routes: Arc<[PreparedRoute]>,
    pub search_time: Duration,
    pub ready_at: Instant,
    pub wave_rows: Option<usize>,
    complete: bool,
}

struct FlightBatch {
    epoch: u64,
    version: u64,
    paths: Arc<FlightPaths>,
}

struct FlightWork {
    epoch: u64,
    version: u64,
    state: BotState,
    settings: TargetingSettings,
}

struct Work {
    epoch: u64,
    belief_version: Option<u64>,
    state: BotState,
    settings: TargetingSettings,
    reply: mpsc::Sender<RouteBatch>,
}

/// One worker for prepared routes and one lower-duty worker for projectile paths.
/// Each admits only one job at a time.
pub(super) struct RoutePool {
    pub experimental_samples: Option<usize>,
    tasks: Option<mpsc::SyncSender<Work>>,
    idle: Arc<AtomicBool>,
    flights: Arc<Mutex<Option<FlightBatch>>>,
    flight_tasks: Option<mpsc::SyncSender<FlightWork>>,
    flight_idle: Arc<AtomicBool>,
    flight_worker: Option<JoinHandle<()>>,
    worker: Option<JoinHandle<()>>,
}

impl RoutePool {
    #[cfg(test)]
    pub fn spawn() -> io::Result<Self> {
        Self::spawn_with(None)
    }

    pub fn spawn_with(mut prepare: Option<RoutePreparation>) -> io::Result<Self> {
        let experimental_samples = prepare.as_ref().map(|p| p.samples);
        let (tasks, jobs) = mpsc::sync_channel::<Work>(1);
        let idle = Arc::new(AtomicBool::new(true));
        let slot = Arc::clone(&idle);
        let flights: Arc<Mutex<Option<FlightBatch>>> = Arc::default();
        let published = Arc::clone(&flights);
        let (flight_tasks, requests) = mpsc::sync_channel::<FlightWork>(1);
        let flight_idle = Arc::new(AtomicBool::new(true));
        let flight_slot = Arc::clone(&flight_idle);
        let flight_worker =
            thread::Builder::new()
                .name("flight-paths".into())
                .spawn(move || {
                    while let Ok(work) = requests.recv() {
                        let started = Instant::now();
                        let mut paths = cached_flights(&published, work.epoch, Some(work.version))
                            .unwrap_or_default();
                        TargetingPolicy::new(work.settings)
                            .refresh_projectiles(&work.state, Arc::make_mut(&mut paths));
                        let old = published.lock().unwrap().replace(FlightBatch {
                            epoch: work.epoch,
                            version: work.version,
                            paths,
                        });
                        drop(old);
                        thread::park_timeout(started.elapsed() * 19);
                        flight_slot.store(true, Ordering::Release);
                    }
                })?;
        let worker = thread::Builder::new()
            .name("target-routes".into())
            .spawn(move || {
                while let Ok(work) = jobs.recv() {
                    let started = Instant::now();
                    let publish = |routes: Vec<PreparedRoute>, wave_rows, complete| {
                        work.reply
                            .send(RouteBatch {
                                epoch: work.epoch,
                                belief_version: work.belief_version,
                                routes: routes.into(),
                                search_time: started.elapsed(),
                                ready_at: Instant::now(),
                                wave_rows,
                                complete,
                            })
                            .is_ok()
                    };
                    let (routes, rows) = if let Some(prepare) = &mut prepare {
                        (prepare.prepare)(work.settings, &work.state, &mut |routes, rows| {
                            publish(routes, Some(rows), false)
                        })
                    } else {
                        (
                            TargetingPolicy::new(work.settings).prepare_routes(&work.state),
                            None,
                        )
                    };
                    publish(routes, rows, true);
                    let search_time = started.elapsed();
                    // Maintain route generation's existing duty budget.
                    thread::park_timeout(search_time * 9);
                    slot.store(true, Ordering::Release);
                }
            })?;
        Ok(Self {
            experimental_samples,
            tasks: Some(tasks),
            idle,
            flights,
            flight_tasks: Some(flight_tasks),
            flight_idle,
            flight_worker: Some(flight_worker),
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

fn cached_flights(
    published: &Mutex<Option<FlightBatch>>,
    epoch: u64,
    version: Option<u64>,
) -> Option<Arc<FlightPaths>> {
    let published = published.lock().unwrap();
    let batch = published.as_ref()?;
    (batch.epoch == epoch && version == Some(batch.version)).then(|| Arc::clone(&batch.paths))
}

impl Drop for RoutePool {
    fn drop(&mut self) {
        self.tasks.take();
        self.flight_tasks.take();
        if let Some(worker) = self.flight_worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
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
    new_projectile: bool,
    last_flight_submit: Option<Instant>,
    // Routes from the current own life on this map. Opponent moves keep the batch:
    // verification drops routes whose victim moved and checks all blockers.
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
            new_projectile: false,
            last_flight_submit: None,
            batch: None,
        }
    }

    pub fn accept_results(&mut self) {
        while let Ok(result) = self.replies.try_recv() {
            self.pending = !result.complete;
            if result.complete || !result.routes.is_empty() {
                self.batch = Some(result);
            }
        }
    }

    pub fn start(
        &mut self,
        settings: TargetingSettings,
        snapshot: impl FnOnce() -> Option<(u64, Option<u64>, BotState)>,
    ) {
        let prepare_routes = self
            .last_submitted
            .is_none_or(|at| at.elapsed() >= REFRESH_INTERVAL);
        if self.pending || !prepare_routes {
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

    pub fn start_flights(
        &mut self,
        settings: TargetingSettings,
        snapshot: impl FnOnce() -> Option<(u64, Option<u64>, BotState)>,
    ) {
        let periodic = self
            .last_flight_submit
            .is_none_or(|at| at.elapsed() >= REFRESH_INTERVAL);
        if !periodic && !self.new_projectile {
            return;
        }
        let idle = &self.pool.flight_idle;
        if idle
            .compare_exchange(true, false, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        let queued = snapshot().is_some_and(|(epoch, version, state)| {
            version.is_some_and(|version| {
                self.pool
                    .flight_tasks
                    .as_ref()
                    .unwrap()
                    .try_send(FlightWork {
                        epoch,
                        version,
                        state,
                        settings,
                    })
                    .is_ok()
            })
        });
        if queued {
            self.last_flight_submit = Some(Instant::now());
            self.new_projectile = false;
        } else {
            idle.store(true, Ordering::Release);
        }
    }

    pub fn projectile_started(&mut self) {
        self.new_projectile = true;
    }

    pub fn flight_paths(&self, epoch: u64, version: Option<u64>) -> Option<Arc<FlightPaths>> {
        cached_flights(&self.pool.flights, epoch, version)
    }

    pub fn pending(&self) -> bool {
        self.pending
    }

    pub fn usable(&self, epoch: u64) -> Option<&RouteBatch> {
        self.batch.as_ref().filter(|batch| epoch == batch.epoch)
    }

    /// Our life or the map ended: drop the batch and ignore replies to earlier submissions.
    /// Spawns are random, so routes from an old placement never apply again.
    pub fn reset(&mut self) {
        if self.pool.experimental_samples.is_some()
            && let Some(worker) = &self.pool.worker
        {
            // Let a new placement bypass the previous job's refresh cooldown.
            worker.thread().unpark();
        }
        (self.reply, self.replies) = mpsc::channel();
        self.batch = None;
        self.pending = false;
        self.last_submitted = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Point, ServerEvent};

    #[test]
    fn wave_can_start_a_new_life_during_the_refresh_cooldown() {
        let pool = RoutePool::spawn_with(Some(RoutePreparation::new(145, |settings, state, _| {
            thread::sleep(Duration::from_millis(150));
            (
                TargetingPolicy::new(settings).prepare_routes(state),
                Some(4),
            )
        })))
        .unwrap();
        let mut search = RouteSearch::new(&pool);
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        state.set_player_position(2, Point { x: 300.0, y: 100.0 });
        search.start(TargetingSettings::default(), || {
            Some((1, Some(1), state.clone()))
        });
        search.batch = Some(search.replies.recv_timeout(Duration::from_secs(2)).unwrap());
        assert!(search.usable(1).is_some());
        search.reset();
        assert!(search.usable(1).is_none());
        state.set_player_position(1, Point { x: 90.0, y: 100.0 });
        let deadline = Instant::now() + Duration::from_secs(1);
        while !search.pending() {
            search.start(TargetingSettings::default(), || {
                Some((1, Some(1), state.clone()))
            });
            assert!(
                Instant::now() < deadline,
                "new life waited for the old refresh cooldown"
            );
            thread::sleep(Duration::from_millis(1));
        }
        let fresh = search.replies.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(!fresh.routes.is_empty());
    }

    #[test]
    fn partial_routes_are_ready_while_the_producer_is_still_running() {
        let (finish, allow_finish) = mpsc::channel();
        let pool = RoutePool::spawn_with(Some(RoutePreparation::new(
            145,
            move |settings, state, publish| {
                let routes = TargetingPolicy::new(settings).prepare_routes(state);
                assert!(publish(routes.clone(), 4));
                let _ = allow_finish.recv_timeout(Duration::from_secs(2));
                (routes, Some(17))
            },
        )))
        .unwrap();
        let mut search = RouteSearch::new(&pool);
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        state.set_player_position(2, Point { x: 300.0, y: 100.0 });
        search.start(TargetingSettings::default(), || Some((1, Some(1), state)));
        let wait_for = |search: &mut RouteSearch<'_>, rows| {
            let deadline = Instant::now() + Duration::from_secs(1);
            while Instant::now() < deadline {
                search.accept_results();
                if search
                    .usable(1)
                    .is_some_and(|batch| batch.wave_rows == Some(rows))
                {
                    return;
                }
                std::thread::yield_now();
            }
            panic!("wave checkpoint {rows} did not arrive");
        };
        wait_for(&mut search, 4);
        assert!(search.pending());
        assert!(!search.usable(1).unwrap().routes.is_empty());
        finish.send(()).unwrap();
        wait_for(&mut search, 17);
        assert!(!search.pending());
        search.reset();
        assert!(search.usable(1).is_none());
    }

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
        search.projectile_started();
        search.start_flights(TargetingSettings::default(), || {
            Some((5, Some(7), state.clone()))
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while search.flight_paths(5, Some(7)).is_none() {
            assert!(Instant::now() < deadline, "flight worker did not publish");
            thread::sleep(Duration::from_millis(1));
        }
        assert!(search.flight_paths(5, Some(8)).is_none());
        assert!(search.flight_paths(6, Some(7)).is_none());
        assert!(search.flight_paths(5, None).is_none());
        search.batch = Some(prepared);
        assert!(search.usable(5).is_some());
        assert!(search.usable(6).is_none());
    }

    #[test]
    fn routes_from_a_previous_life_are_not_offered_after_respawn() {
        let pool = RoutePool::spawn().unwrap();
        let mut search = RouteSearch::new(&pool);
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        state.set_player_position(2, Point { x: 300.0, y: 100.0 });
        search.start(TargetingSettings::default(), || {
            Some((5, None, state.clone()))
        });
        assert!(search.pending());

        // Respawn while the old life's routes are still being prepared.
        search.reset();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !pool.idle.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline, "route worker did not finish");
            thread::sleep(Duration::from_millis(1));
        }
        search.accept_results();
        assert!(search.usable(5).is_none());

        // The new life submits at once and gets its own batch.
        state.set_player_position(1, Point { x: 100.0, y: 300.0 });
        search.start(TargetingSettings::default(), || {
            Some((5, None, state.clone()))
        });
        assert!(search.pending());
        let fresh = search.replies.recv_timeout(Duration::from_secs(2)).unwrap();
        search.batch = Some(fresh);
        assert!(search.usable(5).is_some());
        search.reset();
        assert!(search.usable(5).is_none());
    }
}
