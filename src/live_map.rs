//! Background map fitting; socket workers only enqueue observations and read beliefs.
pub(crate) mod opening;

use crate::estimator::{Estimator, Part, ResidualGate, SearchLimit, Settings, UpdateReport};
use crate::game_stats::{Lag, MapRecord, RECENT_MAPS, Settled};
use crate::protocol::{Planet, ServerEvent};
use crate::strategy::{MapBelief, SparsePolicy};
use opening::Opening;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub(crate) enum WorkItem {
    Event {
        epoch: u64,
        watermark: u64,
        event: ServerEvent,
        arrived: Instant,
    },
    /// Settle the current and the retired estimators for up to `per_map` each, send each result
    /// to `reply` as it is ready, then stop the worker.
    Settle {
        per_map: Duration,
        reply: mpsc::Sender<Settled>,
    },
}

/// Whether an event is an observed path (the unit of map lag the inspector reports).
fn is_path(event: &ServerEvent) -> bool {
    matches!(event, ServerEvent::ShotFin { .. })
}

#[derive(Default)]
struct Published {
    epoch: u64,
    slow_aim: Option<Instant>,
    submitted: u64,
    processed: u64,
    belief: Option<MapBelief>,
    belief_version: u64,
    boundary_anchor: Option<(u32, u32, u32)>,
    /// Work and timings of the estimator update that published `belief` (`None` when the fit
    /// function does not report, as in tests).
    report: Option<UpdateReport>,
    pending: usize,
    /// Queued or in-progress paths (`ShotFin`) that `belief` has not seen yet.
    pending_path_arrivals: VecDeque<Instant>,
    fit_cancel: Arc<AtomicBool>,
    /// The recent map epochs, the current one last (for the stop-time statistics).
    maps: VecDeque<MapRecord>,
}

impl Published {
    /// The record of the current epoch.
    fn current(&mut self) -> &mut MapRecord {
        if self.maps.back().is_none_or(|m| m.epoch != self.epoch) {
            self.maps.push_back(MapRecord {
                epoch: self.epoch,
                started: Some(Instant::now()),
                ..MapRecord::default()
            });
            if self.maps.len() > RECENT_MAPS {
                self.maps.pop_front();
            }
        }
        self.maps.back_mut().expect("just ensured")
    }

    /// Publish `belief` of the current epoch with its update report and estimator summary.
    fn publish(&mut self, belief: MapBelief, estimator: &Estimator) {
        let report = estimator.last_report().cloned();
        let record = self.current();
        record.belief = Some(belief.clone());
        record.report = report.clone();
        record.summary = Some(estimator.summary());
        self.belief = Some(belief);
        self.belief_version += 1;
        self.report = report;
    }
}

const BOOST_AFTER: Duration = Duration::from_secs(15);
const BOOST_MIN_FITTED_PATHS: usize = 48;
const BOOST_MAX_PENDING_PATHS: usize = 4;
const BOOST_MAX_PATH_AGE: Duration = Duration::from_millis(250);
const RECLAIM_PENDING_PATHS: usize = 8;
const RECLAIM_PATH_AGE: Duration = Duration::from_millis(500);
const AIM_QUEUE_PRESSURE: Duration = Duration::from_millis(10);
const SLOW_AIM_MS: u128 = 250;
const AIM_DEMAND_WINDOW: Duration = Duration::from_secs(3);

/// Only work already queued is batched. This caps the number of local refits between publications.
const MAX_LIVE_BATCH_EVENTS: usize = 8;

#[derive(Default)]
struct AimDemand {
    last_aim: Option<Instant>,
    reclaimed_at: Option<Instant>,
    /// Two slow starts in the demand window distinguish pressure from a single delayed aim.
    slow_starts: [Option<Instant>; 2],
}

/// A decision holds a read lease until its search finishes. Only the estimator changes
/// the split, between work calls, and it keeps working if a decision holds a lease.
pub(crate) struct TargetBoost {
    pub(crate) pool: Arc<rayon::ThreadPool>,
    mode: RwLock<bool>,
    draining: Mutex<bool>,
    ready: Condvar,
    demand: Mutex<AimDemand>,
}

impl TargetBoost {
    pub(crate) fn new(pool: Arc<rayon::ThreadPool>) -> Self {
        Self {
            pool,
            mode: RwLock::new(false),
            draining: Mutex::default(),
            ready: Condvar::new(),
            demand: Mutex::default(),
        }
    }

    pub(crate) fn lease(&self) -> std::sync::RwLockReadGuard<'_, bool> {
        let admission = self.draining.lock().unwrap();
        let _admission = self
            .ready
            .wait_while(admission, |draining| *draining)
            .unwrap();
        self.mode.read().unwrap()
    }

    fn draining(&self) -> bool {
        *self.draining.lock().unwrap()
    }

    /// Record the delay at the moment an aim enters its pool, before running its search.
    pub(crate) fn record_aim_queue_delay(&self, delay: Duration) {
        let mut demand = self.demand.lock().unwrap();
        let now = Instant::now();
        demand.last_aim = Some(now);
        if delay >= AIM_QUEUE_PRESSURE {
            demand.slow_starts = [demand.slow_starts[1], Some(now)];
        }
    }

    fn update(&self, active_epoch: &mut Option<u64>, state: &Published) -> bool {
        let now = Instant::now();
        let pending = state.pending_path_arrivals.len();
        let oldest_age = state
            .pending_path_arrivals
            .front()
            .map_or(Duration::ZERO, |arrived| {
                now.saturating_duration_since(*arrived)
            });
        let recent = |t| now.saturating_duration_since(t) < AIM_DEMAND_WINDOW;
        let (has_aims, queue_pressure) = {
            let demand = self.demand.lock().unwrap();
            (
                demand.last_aim.is_some_and(recent),
                demand.slow_starts[0].is_some_and(recent)
                    && demand.reclaimed_at.is_none_or(|t| !recent(t)),
            )
        };
        let ready = pending <= BOOST_MAX_PENDING_PATHS
            && oldest_age < BOOST_MAX_PATH_AGE
            && state
                .maps
                .back()
                .and_then(|map| map.started)
                .is_some_and(|start| start.elapsed() >= BOOST_AFTER)
            && state
                .belief
                .as_ref()
                .and_then(|belief| belief.paths_fitted)
                .is_some_and(|paths| paths >= BOOST_MIN_FITTED_PATHS);
        let hold = pending <= RECLAIM_PENDING_PATHS && oldest_age < RECLAIM_PATH_AGE && has_aims;
        let boosted = if *active_epoch == Some(state.epoch) {
            hold
        } else {
            ready && queue_pressure
        };
        let desired = boosted.then_some(state.epoch);
        let mut draining = self.draining.lock().unwrap();
        *draining = desired != *active_epoch;
        if *draining && let Ok(mut mode) = self.mode.try_write() {
            *mode = desired.is_some();
            if !*mode && *active_epoch == Some(state.epoch) {
                self.demand.lock().unwrap().reclaimed_at = Some(now);
            }
            *active_epoch = desired;
            *draining = false;
        }
        if !*draining {
            self.ready.notify_all();
        }
        active_epoch.is_some()
    }
}

#[derive(Clone)]
pub(crate) struct LiveMap {
    published: Arc<Mutex<Published>>,
    sender: mpsc::Sender<WorkItem>,
    pub(crate) target_boost: Option<Arc<TargetBoost>>,
    /// The sparse fits every client aims with early on. Never locked together with `published`.
    opening: Option<Arc<Mutex<Opening>>>,
    /// Set (under the `published` lock, after the send) when a path or a settle request is
    /// queued: the worker's search slice or polish stops early so the path is published sooner.
    preempt: Arc<AtomicBool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MapProgress {
    pub epoch: u64,
    pub aim_pressure: bool,
    pub submitted: u64,
    pub processed: u64,
    pub pending: usize,
    pub pending_paths: usize,
    pub belief_version: Option<u64>,
    pub(crate) boundary_anchor: Option<(u32, u32, u32)>,
}

impl MapProgress {
    /// The two TCP streams have observed compatible evidence of the same new round.
    pub(crate) fn matches_boundary(self, local: Option<&[(u32, f32, f32)]>) -> bool {
        match (self.epoch, self.boundary_anchor, local) {
            (0, None, None) => true,
            (_, Some(anchor), Some(positions)) => positions
                .iter()
                .any(|&(id, x, y)| (id, x.to_bits(), y.to_bits()) == anchor),
            _ => false,
        }
    }
}

#[cfg(test)]
#[test]
fn route_map_evidence_blocks_both_orders_of_rollover() {
    let local = [(1, 100.0, 200.0), (2, 400.0, 500.0)];
    let old = MapProgress::default();
    let canonical = MapProgress {
        epoch: 1,
        boundary_anchor: Some((1, 100.0f32.to_bits(), 200.0f32.to_bits())),
        ..old
    };
    assert!(old.matches_boundary(None));
    assert!(!old.matches_boundary(Some(&local)));
    assert!(!canonical.matches_boundary(None));
    assert!(!canonical.matches_boundary(Some(&[(1, 100.0, 201.0)])));
    assert!(canonical.matches_boundary(Some(&local)));
}

pub(crate) type MapSnapshot = (MapProgress, Option<MapBelief>, Option<UpdateReport>);

/// The current map epoch at a glance, with only fixed-size fields for the TUI.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MapStatus {
    pub epoch: u64,
    pub started: Option<Instant>,
    pub capture: Option<i64>,
    pub belief_version: u64,
    pub estimate: Option<EstimateStatus>,
    pub update: Option<UpdateStatus>,
    /// Disclosed planets (`sendplanets 1`), if any.
    pub disclosed: Option<usize>,
    /// Paths queued for the estimator and not yet published.
    pub pending_paths: usize,
    pub pending_events: usize,
    pub lag: Lag,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct EstimateStatus {
    pub paths: usize,
    pub searched: usize,
    pub planets: usize,
    pub expected_total: f64,
    pub unseen: f64,
    pub learned: Option<usize>,
    pub pending: bool,
    pub limit: Option<SearchLimit>,
    pub limited_count_cap: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct UpdateStatus {
    pub evaluations: u64,
    pub warm_refit_ms: Option<f64>,
    pub polish_ms: Option<f64>,
    pub ceilings_exceeded: usize,
}

/// Run `estimator`'s pending work (and any path ingested by a cancelled update) for up to
/// `per_map`, each slice cut at the time left.
fn settle(estimator: &mut Estimator, epoch: u64, per_map: Duration) -> Settled {
    let started = Instant::now();
    let deadline = started + per_map;
    let never = AtomicBool::new(false);
    let ceiling = estimator.settings.slice_ceiling;
    estimator.observe_batch(&[], &never);
    while estimator.search_pending() && Instant::now() < deadline {
        let left = deadline.saturating_duration_since(Instant::now());
        estimator.settings.slice_ceiling = Some(ceiling.map_or(left, |c| c.min(left)));
        estimator.step(&never);
    }
    estimator.settings.slice_ceiling = ceiling;
    Settled {
        epoch,
        belief: estimator.belief().cloned(),
        summary: estimator.summary(),
        observations: estimator.observations(),
        settle_ms: started.elapsed().as_secs_f64() * 1e3,
    }
}

impl LiveMap {
    pub(crate) fn spawn(
        enabled: bool,
        settings: Settings,
        target_boost: Option<Arc<TargetBoost>>,
    ) -> (Self, Option<JoinHandle<()>>) {
        if !enabled {
            let (sender, _) = mpsc::channel();
            return (
                Self {
                    published: Arc::new(Mutex::new(Published::default())),
                    sender,
                    preempt: Arc::default(),
                    target_boost: None,
                    opening: None,
                },
                None,
            );
        }
        let (feed, worker) = Self::spawn_with_boost(
            settings,
            target_boost,
            MAX_LIVE_BATCH_EVENTS,
            Estimator::observe_batch_with_paths,
        );
        (feed, Some(worker))
    }

    #[cfg(test)]
    pub(crate) fn spawn_with(
        settings: Settings,
        mut fit: impl FnMut(&mut Estimator, &ServerEvent, &AtomicBool) -> Option<MapBelief>
        + Send
        + 'static,
    ) -> (Self, JoinHandle<()>) {
        Self::spawn_with_boost(
            settings,
            None,
            1,
            move |estimator, events, cancelled, paths| {
                let event = &events[0];
                let belief = fit(estimator, event, cancelled);
                if belief.is_some() && is_path(event) {
                    paths.push(0);
                }
                belief
            },
        )
    }

    fn spawn_with_boost(
        settings: Settings,
        target_boost: Option<Arc<TargetBoost>>,
        batch_limit: usize,
        mut fit: impl FnMut(
            &mut Estimator,
            &[ServerEvent],
            &AtomicBool,
            &mut Vec<usize>,
        ) -> Option<MapBelief>
        + Send
        + 'static,
    ) -> (Self, JoinHandle<()>) {
        // Start the opening epoch independently of whether a view is sampling it.
        let mut initial = Published::default();
        initial.current();
        let published = Arc::new(Mutex::new(initial));
        let (sender, receiver) = mpsc::channel::<WorkItem>();
        let worker_state = Arc::clone(&published);
        let preempt = Arc::new(AtomicBool::new(false));
        let worker_preempt = Arc::clone(&preempt);
        let boost = target_boost.clone();
        let worker = thread::spawn(move || {
            // Without the background audit (`Settings::audit_enabled`, off since P13).
            let mut estimator = Estimator::new(settings.clone());
            let mut estimator_epoch = 0;
            let mut boosted_epoch = None;
            let mut update_threads = |estimator: &mut Estimator| {
                if let Some(boost) = &boost {
                    let was_boosted = boosted_epoch.is_some();
                    let boosted = boost.update(&mut boosted_epoch, &worker_state.lock().unwrap());
                    let threads = settings.threads - usize::from(boosted);
                    if was_boosted != boosted {
                        eprintln!(
                            "Live CPU allocation: estimator {threads}, targeting {}",
                            boost.pool.current_num_threads() - usize::from(!boosted)
                        );
                    }
                    estimator.settings.threads = threads;
                }
            };
            // Estimators of the previous epochs, newest last, kept for the stop-time settle.
            let mut retired: VecDeque<(u64, Estimator)> = VecDeque::new();
            let new_epoch = |estimator: &mut Estimator,
                             estimator_epoch: &mut u64,
                             retired: &mut VecDeque<(u64, Estimator)>,
                             epoch| {
                let old = std::mem::replace(estimator, Estimator::new(settings.clone()));
                estimator.carry_count(&old);
                retired.push_back((*estimator_epoch, old));
                if retired.len() >= RECENT_MAPS {
                    retired.pop_front();
                }
                *estimator_epoch = epoch;
            };
            // Retain a stop marker or new-epoch event encountered while draining a batch.
            let mut deferred = None;
            loop {
                // With search work left, events still go first; the work runs while none waits.
                let recovery = estimator.recovery_pending();
                let item = if let Some(item) = deferred.take() {
                    item
                } else if estimator.search_pending()
                    || (recovery && !worker_state.lock().unwrap().aim_pressure())
                {
                    // Clear the flag and look at the queue under the lock `observe` holds while it
                    // sends and sets the flag: a path sent after the look always pre-empts.
                    let (next, epoch, cancelled, pressure) = {
                        let state = worker_state.lock().unwrap();
                        worker_preempt.store(false, Ordering::SeqCst);
                        (
                            receiver.try_recv(),
                            state.epoch,
                            Arc::clone(&state.fit_cancel),
                            state.aim_pressure(),
                        )
                    };
                    match next {
                        Ok(item) => item,
                        Err(mpsc::TryRecvError::Empty) => {
                            if estimator_epoch != epoch {
                                new_epoch(
                                    &mut estimator,
                                    &mut estimator_epoch,
                                    &mut retired,
                                    epoch,
                                );
                                continue;
                            }
                            update_threads(&mut estimator);
                            let belief =
                                estimator.step_with_pressure(&cancelled, &worker_preempt, pressure);
                            let mut state = worker_state.lock().unwrap();
                            if let (true, Some(belief)) = (state.epoch == epoch, belief) {
                                state.publish(belief, &estimator);
                            }
                            continue;
                        }
                        Err(mpsc::TryRecvError::Disconnected) => break,
                    }
                } else if recovery || boost.as_ref().is_some_and(|boost| boost.draining()) {
                    // Aim pressure can expire or a worker handoff finish without a new event.
                    match receiver.recv_timeout(Duration::from_millis(20)) {
                        Ok(item) => item,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            update_threads(&mut estimator);
                            continue;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                } else if estimator.audit_running() {
                    // A finished audit is adopted even if no event comes.
                    match receiver.recv_timeout(Duration::from_millis(200)) {
                        Ok(item) => item,
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                } else if let Ok(item) = receiver.recv() {
                    item
                } else {
                    break;
                };
                let (epoch, mut watermark, event, arrived) = match item {
                    WorkItem::Event {
                        epoch,
                        watermark,
                        event,
                        arrived,
                    } => (epoch, watermark, event, arrived),
                    WorkItem::Settle { per_map, reply } => {
                        // Newest map first, maps without paths left out; a dropped receiver
                        // only ends the reporting.
                        let maps = std::iter::once((estimator_epoch, &mut estimator))
                            .chain(retired.iter_mut().rev().map(|(e, est)| (*e, est)))
                            .filter(|(_, estimator)| estimator.summary().paths > 0);
                        for (epoch, estimator) in maps {
                            if reply.send(settle(estimator, epoch, per_map)).is_err() {
                                break;
                            }
                        }
                        break;
                    }
                };
                let cancelled = {
                    let state = worker_state.lock().unwrap();
                    if state.epoch != epoch {
                        continue;
                    }
                    Arc::clone(&state.fit_cancel)
                };
                if estimator_epoch != epoch {
                    // The canonical connection sends a complete player snapshot
                    // after reset; old queued leave events may have been discarded.
                    new_epoch(&mut estimator, &mut estimator_epoch, &mut retired, epoch);
                }
                let first_is_boundary = matches!(event, ServerEvent::Planets { .. });
                let mut events = vec![event];
                let mut arrivals = vec![arrived];
                if !first_is_boundary {
                    while events.len() < batch_limit {
                        match receiver.try_recv() {
                            Ok(WorkItem::Event {
                                epoch: next_epoch,
                                watermark: next,
                                event,
                                arrived,
                            }) if next_epoch == epoch
                                && !matches!(event, ServerEvent::Planets { .. }) =>
                            {
                                watermark = next;
                                events.push(event);
                                arrivals.push(arrived);
                            }
                            Ok(next) => {
                                deferred = Some(next);
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                }
                update_threads(&mut estimator);
                let mut accepted_paths = Vec::new();
                let belief = fit(&mut estimator, &events, &cancelled, &mut accepted_paths);
                let mut state = worker_state.lock().unwrap();
                if state.epoch == epoch {
                    state.pending -= events.len();
                    let paths = events.iter().filter(|event| is_path(event)).count();
                    state.pending_path_arrivals.drain(..paths);
                    state.processed = watermark;
                    if let Some(belief) = belief {
                        state.publish(belief, &estimator);
                        let published_at = Instant::now();
                        let lag = &mut state.current().lag;
                        for index in accepted_paths {
                            lag.add(
                                published_at.duration_since(arrivals[index]).as_secs_f64() * 1e3,
                            );
                        }
                    }
                }
            }
        });
        (
            Self {
                published,
                sender,
                preempt,
                target_boost,
                opening: None,
            },
            worker,
        )
    }

    /// Run sparse fits beside the ordinary estimator, on the same finished shots.
    pub(crate) fn with_opening(mut self, policy: SparsePolicy, timings: bool) -> Self {
        self.opening = Some(Arc::new(Mutex::new(Opening::start(policy, timings))));
        self
    }

    /// Rises whenever the sparse map to aim with changed.
    pub(crate) fn sparse_version(&self) -> u64 {
        self.opening
            .as_ref()
            .map_or(0, |opening| opening.lock().unwrap().version())
    }

    /// The sparse map, if it should be aimed with instead of `ordinary`.
    pub(crate) fn sparse(
        &self,
        gate_from: Option<usize>,
        pending: usize,
        ordinary: Option<&MapBelief>,
    ) -> Option<MapBelief> {
        let opening = self.opening.as_ref()?.lock().unwrap();
        opening.select(gate_from, pending, ordinary).cloned()
    }

    /// A new map epoch.
    pub(crate) fn reset(&self, positions: &[(u32, f32, f32)]) {
        // First, so that no client sees the new epoch with the old map's sparse fit.
        if let Some(opening) = &self.opening {
            opening.lock().unwrap().reset();
        }
        let mut state = self.published.lock().unwrap();
        state.fit_cancel.store(true, Ordering::SeqCst);
        state.fit_cancel = Arc::new(AtomicBool::new(false));
        state.epoch += 1;
        state.slow_aim = None;
        state.boundary_anchor = positions
            .first()
            .map(|&(id, x, y)| (id, x.to_bits(), y.to_bits()));
        state.submitted = 0;
        state.processed = 0;
        state.belief = None;
        state.belief_version = 0;
        state.report = None;
        state.pending = 0;
        state.pending_path_arrivals.clear();
        state.current();
    }

    /// Use elapsed search time so CPU contention and throttling count on any host.
    pub(crate) fn record_aim(&self, epoch: u64, search_ms: u128) {
        if search_ms >= SLOW_AIM_MS {
            let mut state = self.published.lock().unwrap();
            if state.epoch == epoch {
                state.slow_aim = Some(Instant::now());
            }
        }
    }

    /// The disclosed planets of the current map epoch (statistics only, never estimator input).
    pub(crate) fn set_truth(&self, planets: Vec<Planet>) {
        self.published.lock().unwrap().current().truth = Some(planets);
    }

    /// The capture recording the current map epoch.
    pub(crate) fn set_capture(&self, capture: i64) {
        self.published.lock().unwrap().current().capture = Some(capture);
    }

    pub(crate) fn observe(&self, event: &ServerEvent) -> Result<u64, mpsc::SendError<WorkItem>> {
        if let (Some(opening), true) = (&self.opening, is_path(event)) {
            let quiet = self.residual_below_threshold();
            opening
                .lock()
                .unwrap()
                .observe(event, Instant::now(), quiet);
        }
        // Keep watermark assignment and channel order atomic. Otherwise concurrent
        // producers can enqueue watermark 2 before 1 and make `processed` regress.
        let mut state = self.published.lock().unwrap();
        state.pending += 1;
        state.submitted += 1;
        let (epoch, watermark) = (state.epoch, state.submitted);
        let arrived = Instant::now();
        match self.sender.send(WorkItem::Event {
            epoch,
            watermark,
            event: event.clone(),
            arrived,
        }) {
            Ok(()) => {
                if is_path(event) {
                    state.pending_path_arrivals.push_back(arrived);
                    self.preempt.store(true, Ordering::SeqCst);
                }
                Ok(watermark)
            }
            Err(error) => {
                state.pending = state.pending.saturating_sub(1);
                state.submitted = state.submitted.saturating_sub(1);
                Err(error)
            }
        }
    }

    /// The records of the recent map epochs as they are now, the current one with its queue.
    pub(crate) fn maps(&self) -> Vec<MapRecord> {
        let mut state = self.published.lock().unwrap();
        let pending_paths = state.pending_path_arrivals.len();
        state.current().pending_paths = pending_paths;
        state.maps.iter().cloned().collect()
    }

    /// Sample the current epoch if its publication lock is available. The TUI
    /// can keep its last sample when the gameplay threads are using it.
    pub(crate) fn try_status(&self) -> Option<MapStatus> {
        let state = self.published.try_lock().ok()?;
        let record = state
            .maps
            .back()
            .filter(|record| record.epoch == state.epoch);
        let estimate = record
            .and_then(|m| m.summary.as_ref())
            .map(|summary| EstimateStatus {
                paths: summary.paths,
                searched: summary.searched,
                planets: summary.planets,
                expected_total: summary.expected_total,
                unseen: summary.unseen,
                learned: summary.learned.as_ref().map(|count| count.planets),
                pending: summary.search_pending,
                limit: summary.search_limit,
                limited_count_cap: summary
                    .count_limit
                    .limited()
                    .then_some(summary.count_limit.cap),
            });
        let update = state.report.as_ref().map(|report| UpdateStatus {
            evaluations: report.evaluations,
            warm_refit_ms: report.part(Part::WarmRefit).map(|p| p.total_ms),
            polish_ms: report.part(Part::Polish).map(|p| p.total_ms),
            ceilings_exceeded: report.violations.len(),
        });
        Some(MapStatus {
            epoch: state.epoch,
            started: record.and_then(|m| m.started),
            capture: record.and_then(|m| m.capture),
            belief_version: state.belief_version,
            estimate,
            update,
            disclosed: record.and_then(|m| m.truth.as_ref().map(Vec::len)),
            pending_paths: state.pending_path_arrivals.len(),
            pending_events: state.pending,
            lag: record.map_or_else(Lag::default, |m| m.lag),
        })
    }

    /// Ask the worker to settle each recent map for up to `per_map` after the work queued now,
    /// then stop. The results arrive on the returned channel, newest map first; it closes when
    /// the worker is done (at once without a worker).
    pub(crate) fn settle(&self, per_map: Duration) -> mpsc::Receiver<Settled> {
        let (reply, results) = mpsc::channel();
        let _state = self.published.lock().unwrap();
        let _ = self.sender.send(WorkItem::Settle { per_map, reply });
        self.preempt.store(true, Ordering::SeqCst);
        results
    }

    /// Read readiness and its corresponding belief under one lock.
    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> (bool, Option<MapBelief>) {
        let state = self.published.lock().unwrap();
        (state.pending > 0, state.belief.clone())
    }

    /// Test dispatch readiness against the same publication that will be used for aiming.
    /// Clone the belief and report only if the caller will dispatch.
    pub(crate) fn snapshot_when<T>(
        &self,
        ready: impl FnOnce(MapProgress, Option<&MapBelief>) -> Option<T>,
    ) -> Option<(T, MapSnapshot)> {
        let state = self.published.lock().unwrap();
        let progress = state.progress();
        let dispatch = ready(progress, state.belief.as_ref())?;
        Some((
            dispatch,
            (progress, state.belief.clone(), state.report.clone()),
        ))
    }

    /// The latest publication with its progress and report.
    pub(crate) fn snapshot_with_progress(&self) -> MapSnapshot {
        self.snapshot_when(|_, _| Some(())).unwrap().1
    }

    pub(crate) fn progress(&self) -> MapProgress {
        self.published.lock().unwrap().progress()
    }

    fn residual_below_threshold(&self) -> bool {
        let state = self.published.lock().unwrap();
        matches!(
            state
                .belief
                .as_ref()
                .and_then(|b| b.residual_correction_unavailable_reason),
            Some(ResidualGate::ScaleBelowThreshold)
        )
    }
}

impl Published {
    fn aim_pressure(&self) -> bool {
        self.slow_aim
            .is_some_and(|t| t.elapsed() < AIM_DEMAND_WINDOW)
    }

    fn progress(&self) -> MapProgress {
        MapProgress {
            epoch: self.epoch,
            aim_pressure: self.aim_pressure(),
            submitted: self.submitted,
            processed: self.processed,
            pending: self.pending,
            pending_paths: self.pending_path_arrivals.len(),
            belief_version: self.belief.as_ref().map(|_| self.belief_version),
            boundary_anchor: self.boundary_anchor,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn live_status_has_a_map_clock_before_the_first_publication_and_skips_a_busy_lock() {
        let (feed, worker) = LiveMap::spawn_with(Settings::default(), |_, _, _| None);
        let opening = feed.try_status().unwrap();
        assert!(opening.started.is_some());
        assert!(opening.estimate.is_none());

        let held = feed.published.lock().unwrap();
        thread::scope(|scope| {
            let (done, completion) = mpsc::channel();
            let feed = &feed;
            scope.spawn(move || done.send(feed.try_status().is_none()).unwrap());
            let unloaded = completion.recv_timeout(Duration::from_secs(2));
            drop(held);
            assert!(unloaded.expect("the sampler must not wait on the publication lock"));
        });
        drop(feed);
        worker.join().unwrap();
    }

    #[test]
    fn targeting_boost_waits_for_readiness_and_never_changes_during_a_search() {
        use crate::map::PlanetMap;

        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(2)
            .build()
            .unwrap();
        let boost = TargetBoost::new(Arc::new(pool));
        let mut state = Published::default();
        state.current().started = Some(Instant::now() - BOOST_AFTER);
        let mut epoch = None;
        assert!(!boost.update(&mut epoch, &state));

        let mut belief = MapBelief::new(PlanetMap { planets: vec![] }, None);
        belief.paths_fitted = Some(BOOST_MIN_FITTED_PATHS);
        state.belief = Some(belief);
        state.pending_path_arrivals =
            VecDeque::from(vec![Instant::now(); BOOST_MAX_PENDING_PATHS + 1]);
        assert!(!boost.update(&mut epoch, &state));
        assert!(state.pending_path_arrivals.pop_back().is_some());
        assert!(
            !boost.update(&mut epoch, &state),
            "a ready map is insufficient without aim demand"
        );
        boost.record_aim_queue_delay(AIM_QUEUE_PRESSURE);
        assert!(
            !boost.update(&mut epoch, &state),
            "one delayed aim is insufficient"
        );
        boost.record_aim_queue_delay(AIM_QUEUE_PRESSURE);
        let opening = boost.lease();
        assert!(!boost.update(&mut epoch, &state));
        assert!(!*opening);
        drop(opening);
        assert!(boost.update(&mut epoch, &state));

        state.pending_path_arrivals.push_back(Instant::now());
        assert!(
            boost.update(&mut epoch, &state),
            "small queues hold the split"
        );
        *state.pending_path_arrivals.front_mut().unwrap() = Instant::now() - RECLAIM_PATH_AGE;
        let searching = boost.lease();
        assert!(boost.update(&mut epoch, &state));
        assert!(*searching);
        thread::scope(|scope| {
            let (admitted, admission) = mpsc::channel();
            let boost = &boost;
            scope.spawn(move || admitted.send(*boost.lease()).unwrap());
            assert_eq!(
                admission.recv_timeout(Duration::from_millis(20)),
                Err(mpsc::RecvTimeoutError::Timeout)
            );
            drop(searching);
            assert!(
                !boost.update(&mut epoch, &state),
                "a path waiting too long returns the worker"
            );
            assert!(!admission.recv_timeout(Duration::from_secs(1)).unwrap());
        });
        state.pending_path_arrivals.clear();
        assert!(
            !boost.update(&mut epoch, &state),
            "do not borrow again as soon as the queue drains"
        );
        boost.demand.lock().unwrap().reclaimed_at = Some(Instant::now() - AIM_DEMAND_WINDOW);
        boost.record_aim_queue_delay(AIM_QUEUE_PRESSURE);
        boost.record_aim_queue_delay(AIM_QUEUE_PRESSURE);
        assert!(boost.update(&mut epoch, &state));
        state.pending_path_arrivals =
            VecDeque::from(vec![Instant::now(); RECLAIM_PENDING_PATHS + 1]);
        assert!(
            !boost.update(&mut epoch, &state),
            "a growing backlog returns the worker"
        );
        state.pending_path_arrivals.clear();
        assert!(
            !boost.update(&mut epoch, &state),
            "do not borrow again as soon as the queue drains"
        );
        boost.demand.lock().unwrap().reclaimed_at = Some(Instant::now() - AIM_DEMAND_WINDOW);
        boost.record_aim_queue_delay(AIM_QUEUE_PRESSURE);
        boost.record_aim_queue_delay(AIM_QUEUE_PRESSURE);
        assert!(boost.update(&mut epoch, &state));
        let late = boost.lease();
        state.epoch += 1;
        state.belief = None;
        state.current();
        assert!(boost.update(&mut epoch, &state));
        assert!(*late);
        drop(late);
        assert!(!boost.update(&mut epoch, &state));
        assert!(!*boost.lease());
    }

    use super::*;
    use crate::map::PlanetMap;
    use std::time::Duration;

    #[test]
    fn queued_observations_are_fitted_in_bounded_ordered_batches() {
        let (batches, fitted) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let mut first = true;
        let (feed, worker) = LiveMap::spawn_with_boost(
            Settings::default(),
            None,
            MAX_LIVE_BATCH_EVENTS,
            move |_, events, _, _| {
                let ids: Vec<_> = events
                    .iter()
                    .map(|event| match event {
                        ServerEvent::PlayerLeave { player_id } => *player_id,
                        other => panic!("unexpected event {other:?}"),
                    })
                    .collect();
                batches.send(ids).unwrap();
                if first {
                    first = false;
                    wait.recv().unwrap();
                }
                None
            },
        );
        feed.observe(&ServerEvent::PlayerLeave { player_id: 0 })
            .unwrap();
        assert_eq!(
            fitted.recv_timeout(Duration::from_secs(2)).unwrap(),
            vec![0]
        );
        let last = MAX_LIVE_BATCH_EVENTS as u32 + 2;
        for player_id in 1..=last {
            feed.observe(&ServerEvent::PlayerLeave { player_id })
                .unwrap();
        }
        release.send(()).unwrap();
        assert_eq!(
            fitted.recv_timeout(Duration::from_secs(2)).unwrap(),
            (1..=last - 2).collect::<Vec<_>>()
        );
        assert_eq!(
            fitted.recv_timeout(Duration::from_secs(2)).unwrap(),
            vec![last - 1, last]
        );
        let deadline = Instant::now() + Duration::from_secs(2);
        while feed.progress().pending > 0 {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        assert_eq!(feed.progress().processed, u64::from(last) + 1);
        drop(feed);
        worker.join().unwrap();
    }

    #[test]
    fn coalesced_shots_count_only_paths_the_belief_accepted() {
        let (started, wait_started) = mpsc::channel();
        let (release, wait_release) = mpsc::channel();
        let (feed, worker) = LiveMap::spawn_with_boost(
            Settings::default(),
            None,
            MAX_LIVE_BATCH_EVENTS,
            move |estimator, events, cancelled, accepted_paths| {
                if matches!(events[0], ServerEvent::PlayerLeave { player_id: 9 }) {
                    started.send(()).unwrap();
                    wait_release.recv().unwrap();
                }
                estimator.observe_batch_with_paths(events, cancelled, accepted_paths)
            },
        );
        feed.observe(&ServerEvent::PlayerLeave { player_id: 9 })
            .unwrap();
        wait_started.recv_timeout(Duration::from_secs(2)).unwrap();
        let shot = |y| ServerEvent::ShotFin {
            player_id: 1,
            angle: 0.0,
            velocity: 2.0,
            points: (95..=100)
                .map(|x| crate::protocol::Point { x: x as f32, y })
                .collect(),
        };
        for y in [100.0, 100.0, 200.0] {
            feed.observe(&shot(y)).unwrap();
        }
        assert_eq!(feed.progress().pending_paths, 3);
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while feed.progress().pending > 0 {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        let (progress, belief, _) = feed.snapshot_with_progress();
        assert_eq!((progress.processed, progress.pending_paths), (4, 0));
        assert_eq!(belief.unwrap().paths_fitted, Some(2));
        assert_eq!(feed.published.lock().unwrap().current().lag.paths, 2);
        drop(feed);
        worker.join().unwrap();
    }

    #[test]
    fn latest_belief_remains_available_while_next_fit_runs_and_reset_clears_it() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let mut fits = 0;
        let (feed, worker) = LiveMap::spawn_with(Settings::default(), move |_, _, _| {
            fits += 1;
            if fits == 2 {
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            }
            Some(MapBelief::new(PlanetMap { planets: vec![] }, None))
        });
        feed.observe(&ServerEvent::PlayerLeave { player_id: 1 })
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while feed.snapshot().1.is_none() {
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        }
        feed.observe(&ServerEvent::PlayerLeave { player_id: 2 })
            .unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let (updating, belief) = feed.snapshot();
        assert!(updating);
        assert!(belief.is_some());
        feed.reset(&[]);
        assert!(feed.snapshot().1.is_none());
        release_tx.send(()).unwrap();
        drop(feed);
        worker.join().unwrap();
    }

    #[test]
    fn observation_watermark_advances_only_after_ordered_processing_finishes() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let mut fits = 0;
        let (feed, worker) = LiveMap::spawn_with(Settings::default(), move |_, _, _| {
            fits += 1;
            if fits == 1 {
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            }
            Some(MapBelief::new(PlanetMap { planets: vec![] }, None))
        });
        let event = |player_id| ServerEvent::PlayerLeave { player_id };
        assert_eq!(feed.observe(&event(1)).unwrap(), 1);
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(feed.observe(&event(2)).unwrap(), 2);
        assert_eq!(
            feed.progress(),
            MapProgress {
                epoch: 0,
                aim_pressure: false,
                submitted: 2,
                processed: 0,
                pending: 2,
                pending_paths: 0,
                belief_version: None,
                boundary_anchor: None,
            }
        );
        release_tx.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while feed.progress().processed < 2 {
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        }
        assert_eq!(feed.progress().pending, 0);
        let (checked, (progress, belief, _)) = feed
            .snapshot_when(|progress, _| Some(progress.belief_version))
            .unwrap();
        assert!(belief.is_some());
        assert_eq!(checked, Some(2));
        assert_eq!(progress.belief_version, checked);
        feed.reset(&[]);
        assert_eq!(feed.progress().belief_version, None);
        drop(feed);
        worker.join().unwrap();
    }

    #[test]
    fn quiet_recovery_resumes_after_aim_pressure_without_another_event() {
        use crate::simulation::{ShotObservation, WorldParameters, simulate_shot};

        let truth = PlanetMap {
            planets: vec![Planet {
                x: 500.,
                y: 500.,
                radius: 30.,
                mass: 2700.,
            }],
        };
        let shot = ShotObservation {
            player_id: 1,
            angle_degrees: 0.,
            velocity: 4.,
            points: vec![crate::protocol::Point { x: 350., y: 500. }],
        };
        let path = simulate_shot(&truth, &shot, WorldParameters::default(), 600).unwrap();
        let settings = Settings {
            slices_per_path: 0,
            ..Settings::default()
        };
        let (feed, worker) = LiveMap::spawn(true, settings, None);
        feed.record_aim(0, 250);
        feed.observe(&ServerEvent::PlayerPosition {
            player_id: 9,
            x: 1800.,
            y: 1000.,
        })
        .unwrap();
        feed.observe(&ServerEvent::ShotFin {
            player_id: 1,
            angle: 0.,
            velocity: 4.,
            points: path.points,
        })
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while feed.progress().belief_version.unwrap_or(0) < 2 {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        assert_eq!(feed.snapshot().1.unwrap().unmatched_contacts, 1);
        feed.published.lock().unwrap().slow_aim = Some(Instant::now() - AIM_DEMAND_WINDOW);
        while feed.snapshot().1.unwrap().unmatched_contacts > 0 {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(feed.progress().processed, 2);
        drop(feed);
        worker.unwrap().join().unwrap();
    }

    #[test]
    fn slow_aim_pressure_expires_and_cannot_cross_map_boundaries() {
        let (feed, _) = LiveMap::spawn(false, Settings::default(), None);
        feed.record_aim(0, 249);
        assert!(!feed.progress().aim_pressure);
        feed.record_aim(0, 250);
        feed.record_aim(0, 5);
        assert!(feed.progress().aim_pressure);
        feed.published.lock().unwrap().slow_aim = Some(Instant::now() - AIM_DEMAND_WINDOW);
        assert!(!feed.progress().aim_pressure);

        feed.record_aim(0, 300);
        feed.reset(&[]);
        assert!(!feed.progress().aim_pressure);
        feed.record_aim(0, 300);
        assert!(!feed.progress().aim_pressure);
        feed.record_aim(1, 300);
        assert!(feed.progress().aim_pressure);
    }

    #[test]
    fn reset_cancels_active_fit_and_does_not_leave_pending_evidence() {
        let (started_tx, started_rx) = mpsc::channel();
        let (cancelled_tx, cancelled_rx) = mpsc::channel();
        let (feed, worker) = LiveMap::spawn_with(Settings::default(), move |_, _, cancelled| {
            started_tx.send(()).unwrap();
            while !cancelled.load(Ordering::SeqCst) {
                thread::yield_now();
            }
            cancelled_tx.send(()).unwrap();
            None
        });
        feed.observe(&ServerEvent::PlayerLeave { player_id: 1 })
            .unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(feed.snapshot().0);
        feed.reset(&[]);
        cancelled_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(!feed.snapshot().0);
        assert!(feed.snapshot().1.is_none());
        drop(feed);
        worker.join().unwrap();
    }

    #[test]
    fn reset_snapshot_drops_a_departed_player_even_when_leave_was_queued() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let (feed, worker) =
            LiveMap::spawn_with(Settings::default(), move |estimator, event, cancelled| {
                if matches!(event, ServerEvent::PlayerLeave { player_id: 99 }) {
                    started_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    return None;
                }
                let result = estimator.observe(event, cancelled);
                if matches!(event, ServerEvent::ShotFin { .. }) {
                    done_tx.send(()).unwrap();
                }
                result
            });
        feed.observe(&ServerEvent::PlayerPosition {
            player_id: 1,
            x: 10.0,
            y: 10.0,
        })
        .unwrap();
        feed.observe(&ServerEvent::PlayerPosition {
            player_id: 2,
            x: 100.0,
            y: 100.0,
        })
        .unwrap();
        feed.observe(&ServerEvent::PlayerLeave { player_id: 99 })
            .unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        feed.observe(&ServerEvent::PlayerLeave { player_id: 2 })
            .unwrap();
        feed.reset(&[]);
        feed.observe(&ServerEvent::PlayerPosition {
            player_id: 1,
            x: 10.0,
            y: 10.0,
        })
        .unwrap();
        feed.observe(&ServerEvent::ShotFin {
            player_id: 1,
            angle: 0.0,
            velocity: 2.0,
            points: (95..=100)
                .map(|x| crate::protocol::Point {
                    x: x as f32,
                    y: 100.0,
                })
                .collect(),
        })
        .unwrap();
        release_tx.send(()).unwrap();
        done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let published = Arc::clone(&feed.published);
        drop(feed);
        worker.join().unwrap();
        assert_eq!(
            published
                .lock()
                .unwrap()
                .belief
                .as_ref()
                .unwrap()
                .contact_points()
                .len(),
            1
        );
    }

    #[test]
    fn pending_paths_count_queued_shots_and_the_report_travels_with_its_belief() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (feed, worker) =
            LiveMap::spawn_with(Settings::default(), move |estimator, event, cancelled| {
                if matches!(event, ServerEvent::PlayerLeave { .. }) {
                    started_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                }
                estimator.observe(event, cancelled)
            });
        let shot = ServerEvent::ShotFin {
            player_id: 1,
            angle: 0.0,
            velocity: 2.0,
            points: (95..=100)
                .map(|x| crate::protocol::Point {
                    x: x as f32,
                    y: 100.0,
                })
                .collect(),
        };
        feed.observe(&ServerEvent::PlayerPosition {
            player_id: 1,
            x: 95.0,
            y: 100.0,
        })
        .unwrap();
        feed.observe(&ServerEvent::PlayerLeave { player_id: 9 })
            .unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        feed.observe(&shot).unwrap();
        feed.observe(&shot).unwrap();
        let progress = feed.progress();
        assert_eq!((progress.pending, progress.pending_paths), (3, 2));
        release_tx.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while feed.progress().pending > 0 {
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        }
        let (progress, belief, report) = feed.snapshot_with_progress();
        assert_eq!(progress.pending_paths, 0);
        assert!(belief.is_some());
        // The recorded shape of `map_update_report` (contract open request 7).
        let report =
            serde_json::to_value(report.expect("a fitted path reports its update")).unwrap();
        assert!(report["evaluations"].is_u64());
        assert!(report["violations"].as_array().unwrap().is_empty());
        let part = &report["parts"].as_array().unwrap()[0];
        assert!(part["part"].is_string());
        assert!(part["calls"].is_u64());
        assert!(part["total_ms"].is_f64());
        assert!(part["longest_ms"].is_f64());
        feed.reset(&[]);
        assert!(feed.snapshot_with_progress().2.is_none());
        drop(feed);
        worker.join().unwrap();
    }

    #[test]
    fn settle_reports_the_recent_maps_newest_first_and_stops_the_worker() {
        let (feed, worker) = LiveMap::spawn(true, Settings::default(), None);
        let worker = worker.unwrap();
        let shot = |y: f32| ServerEvent::ShotFin {
            player_id: 1,
            angle: 0.0,
            velocity: 2.0,
            points: (95..=100)
                .map(|x| crate::protocol::Point { x: x as f32, y })
                .collect(),
        };
        feed.observe(&shot(100.0)).unwrap();
        // A reset discards the old epoch's queue: let the first path be fitted.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while feed.progress().processed < 1 {
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        }
        let truth = vec![Planet {
            x: 500.0,
            y: 500.0,
            radius: 30.0,
            mass: 2700.0,
        }];
        feed.reset(&[]);
        feed.set_truth(truth.clone());
        feed.set_capture(7);
        feed.observe(&shot(200.0)).unwrap();
        feed.observe(&shot(300.0)).unwrap();
        let settled: Vec<Settled> = feed.settle(Duration::from_millis(200)).iter().collect();
        let epochs: Vec<(u64, usize)> =
            settled.iter().map(|s| (s.epoch, s.summary.paths)).collect();
        assert_eq!(epochs, vec![(1, 2), (0, 1)]);
        let maps = feed.maps();
        assert_eq!(maps.iter().map(|m| m.epoch).collect::<Vec<_>>(), vec![0, 1]);
        assert_eq!(maps[1].truth.as_ref(), Some(&truth));
        assert_eq!((maps[0].capture, maps[1].capture), (None, Some(7)));
        assert_eq!(maps[1].lag.paths, 2);
        assert!(maps[1].summary.is_some());
        worker.join().unwrap();
    }

    #[test]
    fn a_queued_path_preempts_the_search_and_other_events_do_not() {
        let (feed, worker) = LiveMap::spawn_with(Settings::default(), |_, _, _| None);
        feed.observe(&ServerEvent::PlayerLeave { player_id: 1 })
            .unwrap();
        assert!(!feed.preempt.load(Ordering::SeqCst));
        feed.observe(&ServerEvent::ShotFin {
            player_id: 1,
            angle: 0.0,
            velocity: 2.0,
            points: vec![],
        })
        .unwrap();
        assert!(feed.preempt.load(Ordering::SeqCst));
        drop(feed);
        worker.join().unwrap();
    }

    #[test]
    fn shutdown_discards_queued_fits_and_joins_active_fit() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let worker_calls = Arc::clone(&calls);
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (feed, worker) = LiveMap::spawn_with(Settings::default(), move |_, _, _| {
            worker_calls.fetch_add(1, Ordering::SeqCst);
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            Some(MapBelief::new(PlanetMap { planets: vec![] }, None))
        });
        let event = ServerEvent::ShotFin {
            player_id: 1,
            angle: 0.0,
            velocity: 2.0,
            points: vec![],
        };
        feed.observe(&event).unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        feed.observe(&event).unwrap();
        let published = Arc::clone(&feed.published);
        feed.reset(&[]);
        drop(feed);
        release_tx.send(()).unwrap();
        worker.join().unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(published.lock().unwrap().belief.is_none());
    }

    #[test]
    fn reset_and_ingestion_do_not_wait_for_fit_and_old_fit_cannot_publish() {
        // Hold a fit open across a reset: neither the reset nor the next enqueue may block,
        // and releasing the old fit must not restore its stale belief.
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (processed_tx, processed_rx) = mpsc::channel();
        let (feed, worker) = LiveMap::spawn_with(Settings::default(), move |_, _, _| {
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            Some(MapBelief::new(PlanetMap { planets: vec![] }, None))
        });
        let event = ServerEvent::ShotFin {
            player_id: 1,
            angle: 0.0,
            velocity: 2.0,
            points: vec![],
        };
        feed.observe(&event).unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        // A queued old-epoch path must be discarded without fitting after the active fit.
        feed.observe(&event).unwrap();
        let reset_feed = feed.clone();
        let resetter = thread::spawn(move || {
            reset_feed.reset(&[]);
            reset_feed.observe(&event).unwrap();
            processed_tx.send(()).unwrap();
        });
        processed_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        resetter.join().unwrap();
        release_tx.send(()).unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(feed.snapshot().1.is_none());
        release_tx.send(()).unwrap();
        let published = Arc::clone(&feed.published);
        drop(feed);
        worker.join().unwrap();
        assert!(published.lock().unwrap().belief.is_some());
    }
}
