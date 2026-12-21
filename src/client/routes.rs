use crate::in_flight::FlightPaths;
use crate::strategy::{BotState, PreparedRoute, TargetingPolicy, TargetingSettings};
use crate::wave::WaveKey;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const REFRESH_INTERVAL: Duration = Duration::from_millis(300);

type Prepare = dyn FnMut(
        WaveKey,
        TargetingSettings,
        &BotState,
        &mut dyn FnMut(Vec<PreparedRoute>, usize) -> bool,
    ) -> (Vec<PreparedRoute>, Option<usize>, bool)
    + Send;

pub struct RoutePreparation {
    prepare: Box<Prepare>,
}

impl RoutePreparation {
    pub fn new(
        prepare: impl FnMut(
            WaveKey,
            TargetingSettings,
            &BotState,
            &mut dyn FnMut(Vec<PreparedRoute>, usize) -> bool,
        ) -> (Vec<PreparedRoute>, Option<usize>, bool)
        + Send
        + 'static,
    ) -> Self {
        Self {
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
    life_generation: u64,
    belief_version: Option<u64>,
    state: BotState,
    settings: TargetingSettings,
    reply: mpsc::Sender<RouteBatch>,
}

/// One route worker. Legacy prepared selection also uses a lower-duty projectile worker.
/// Each worker admits one job at a time.
pub(super) struct RoutePool {
    pub wave: bool,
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
        let wave = prepare.is_some();
        let (tasks, jobs) = mpsc::sync_channel::<Work>(1);
        let idle = Arc::new(AtomicBool::new(true));
        let slot = Arc::clone(&idle);
        let flights: Arc<Mutex<Option<FlightBatch>>> = Arc::default();
        let published = Arc::clone(&flights);
        let (flight_tasks, requests) = mpsc::sync_channel::<FlightWork>(1);
        let flight_idle = Arc::new(AtomicBool::new(true));
        let flight_slot = Arc::clone(&flight_idle);
        let flight_worker = (!wave)
            .then(|| {
                thread::Builder::new()
                    .name("flight-paths".into())
                    .spawn(move || {
                        while let Ok(work) = requests.recv() {
                            let started = Instant::now();
                            let mut paths =
                                cached_flights(&published, work.epoch, Some(work.version))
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
                    })
            })
            .transpose()?;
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
                    let (routes, rows, reused_wave) = if let Some(prepare) = &mut prepare {
                        (prepare.prepare)(
                            WaveKey {
                                epoch: work.epoch,
                                life_generation: work.life_generation,
                                belief_version: work.belief_version,
                            },
                            work.settings,
                            &work.state,
                            &mut |routes, rows| publish(routes, Some(rows), false),
                        )
                    } else {
                        (
                            TargetingPolicy::new(work.settings).prepare_routes(&work.state),
                            None,
                            false,
                        )
                    };
                    publish(routes, rows, true);
                    let search_time = started.elapsed();
                    if !reused_wave {
                        // Maintain route generation's existing duty budget for full rebuilds.
                        thread::park_timeout(search_time * 9);
                    }
                    slot.store(true, Ordering::Release);
                }
            })?;
        Ok(Self {
            wave,
            tasks: Some(tasks),
            idle,
            flights,
            flight_tasks: (!wave).then_some(flight_tasks),
            flight_idle,
            flight_worker,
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
    roster_dirty: bool,
    life_generation: u64,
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
            roster_dirty: false,
            life_generation: 0,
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
        let prepare_routes = self.roster_dirty
            || self
                .last_submitted
                .is_none_or(|at| at.elapsed() >= REFRESH_INTERVAL);
        if self.pending || !prepare_routes {
            return;
        }
        let life_generation = self.life_generation;
        if self.pool.try_submit(|| {
            let (epoch, belief_version, state) = snapshot()?;
            Some(Work {
                epoch,
                life_generation,
                belief_version,
                state,
                settings,
                reply: self.reply.clone(),
            })
        }) {
            self.last_submitted = Some(Instant::now());
            self.pending = true;
            self.roster_dirty = false;
        }
    }

    /// An opponent moved, spawned, or left while our placement stayed the same.
    /// Wake the wave worker out of its ray-tracing cooldown so a cached `Wave` can
    /// immediately shortlist and confirm routes for the new roster.
    pub fn roster_changed(&mut self) {
        if self.pool.wave {
            self.roster_dirty = true;
            if let Some(worker) = &self.pool.worker {
                worker.thread().unpark();
            }
        }
    }

    pub fn start_flights(
        &mut self,
        settings: TargetingSettings,
        snapshot: impl FnOnce() -> Option<(u64, Option<u64>, BotState)>,
    ) {
        let Some(tasks) = &self.pool.flight_tasks else {
            return;
        };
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
                tasks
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
        if self.pool.wave
            && let Some(worker) = &self.pool.worker
        {
            // Let a new placement bypass the previous job's refresh cooldown.
            worker.thread().unpark();
        }
        (self.reply, self.replies) = mpsc::channel();
        self.batch = None;
        self.pending = false;
        self.last_submitted = None;
        self.roster_dirty = false;
        self.life_generation = self.life_generation.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Point, ServerEvent};

    #[test]
    fn wave_can_start_a_new_life_during_the_refresh_cooldown() {
        let pool = RoutePool::spawn_with(Some(RoutePreparation::new(|_, settings, state, _| {
            thread::sleep(Duration::from_millis(150));
            (
                TargetingPolicy::new(settings).prepare_routes(state),
                Some(4),
                false,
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
            move |_, settings, state, publish| {
                let routes = TargetingPolicy::new(settings).prepare_routes(state);
                assert!(publish(routes.clone(), 4));
                let _ = allow_finish.recv_timeout(Duration::from_secs(2));
                (routes, Some(17), false)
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

    #[test]
    fn opponent_respawn_reuses_cached_wave_and_bypasses_cooldown() {
        use std::sync::atomic::AtomicUsize;

        let full_builds = Arc::new(AtomicUsize::new(0));
        let builds_counter = Arc::clone(&full_builds);
        let mut wave_cache = crate::wave::WaveCache::default();
        let pool = RoutePool::spawn_with(Some(RoutePreparation::new(
            move |key, settings, state, publish| {
                let (routes, rows, reused) = wave_cache.prepare_with_samples(
                    key,
                    settings,
                    state,
                    crate::wave::LIVE_SAMPLES,
                    publish,
                );
                if !reused {
                    builds_counter.fetch_add(1, Ordering::Relaxed);
                    // Simulate a slow full ray-tracing build whose 9x cooldown would exceed 1s.
                    thread::sleep(Duration::from_millis(120));
                }
                (routes, rows, reused)
            },
        )))
        .unwrap();
        let mut search = RouteSearch::new(&pool);
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 200.0, y: 200.0 });
        state.set_player_position(2, Point { x: 600.0, y: 200.0 });

        search.start(TargetingSettings::default(), || {
            Some((1, Some(1), state.clone()))
        });
        let wait_complete = |search: &mut RouteSearch<'_>| {
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline {
                search.accept_results();
                if !search.pending() && search.usable(1).is_some() {
                    return;
                }
                thread::sleep(Duration::from_millis(1));
            }
            panic!("route batch did not complete");
        };
        wait_complete(&mut search);
        assert_eq!(full_builds.load(Ordering::Relaxed), 1);

        // Worker is now parked in its ~1.1s 9x cooldown. Opponent 2 respawns elsewhere.
        state.set_player_position(2, Point { x: 750.0, y: 450.0 });
        let respawn_started = Instant::now();
        search.roster_changed();
        let deadline = Instant::now() + Duration::from_millis(400);
        while !search.pending() {
            search.start(TargetingSettings::default(), || {
                Some((1, Some(1), state.clone()))
            });
            assert!(
                Instant::now() < deadline,
                "opponent respawn waited for the 9x ray-tracing cooldown"
            );
            thread::sleep(Duration::from_millis(1));
        }
        wait_complete(&mut search);
        assert!(
            respawn_started.elapsed() < Duration::from_millis(400),
            "cached respawn refresh should finish well before the 9x cooldown"
        );
        assert_eq!(
            full_builds.load(Ordering::Relaxed),
            1,
            "opponent respawn must reuse the cached Wave with zero ray retracing"
        );
        let batch = search.usable(1).unwrap();
        let policy = TargetingPolicy::new(TargetingSettings::default())
            .with_prepared_route_samples(crate::wave::LIVE_SAMPLES);
        let (verified, _) = policy.verify_routes(&state, 50.0, &batch.routes, true, None);
        let hit = verified
            .expect("cached refresh verifies against respawned opponent")
            .choose(&state, 50.0, 0)
            .choice
            .expect("choice hits respawned opponent");
        assert_eq!(hit.predicted_victim, Some(2));
    }

    #[test]
    fn own_placement_or_belief_change_invalidates_cached_wave_in_pool() {
        use std::sync::atomic::AtomicUsize;

        let full_builds = Arc::new(AtomicUsize::new(0));
        let builds_counter = Arc::clone(&full_builds);
        let mut wave_cache = crate::wave::WaveCache::default();
        let pool = RoutePool::spawn_with(Some(RoutePreparation::new(
            move |key, settings, state, publish| {
                let (routes, rows, reused) = wave_cache.prepare_with_samples(
                    key,
                    settings,
                    state,
                    crate::wave::LIVE_SAMPLES,
                    publish,
                );
                if !reused {
                    builds_counter.fetch_add(1, Ordering::Relaxed);
                }
                (routes, rows, reused)
            },
        )))
        .unwrap();
        let mut search = RouteSearch::new(&pool);
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 200.0, y: 200.0 });
        state.set_player_position(2, Point { x: 600.0, y: 200.0 });

        let run_job = |search: &mut RouteSearch<'_>, version: Option<u64>, state: &BotState| {
            let deadline = Instant::now() + Duration::from_secs(2);
            while !search.pending() {
                search.start(TargetingSettings::default(), || {
                    Some((1, version, state.clone()))
                });
                assert!(Instant::now() < deadline, "job did not submit");
                thread::sleep(Duration::from_millis(1));
            }
            while search.pending() {
                search.accept_results();
                assert!(Instant::now() < deadline, "job did not complete");
                thread::sleep(Duration::from_millis(1));
            }
        };

        run_job(&mut search, Some(1), &state);
        assert_eq!(full_builds.load(Ordering::Relaxed), 1);

        // Own respawn: reset + new origin triggers a rebuild.
        search.reset();
        state.set_player_position(1, Point { x: 260.0, y: 240.0 });
        run_job(&mut search, Some(1), &state);
        assert_eq!(full_builds.load(Ordering::Relaxed), 2);

        // Belief update (new belief_version) triggers a rebuild.
        search.roster_changed();
        run_job(&mut search, Some(2), &state);
        assert_eq!(full_builds.load(Ordering::Relaxed), 3);
    }
}
