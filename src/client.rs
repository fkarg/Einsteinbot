mod connect;
mod opening;
mod recording;
mod routes;
mod startup;
mod wake;

use self::recording::{Console, Recording};
pub use self::routes::RoutePreparation;
use self::routes::{RoutePool, RouteSearch};
use self::startup::{Admission, RemoteRound, SessionStartup, wait_for_remote_client};
use self::wake::TargetWake;
use crate::config::AppConfig;
use crate::dummy::commands_for_energy;
use crate::estimator::{Settings, UpdateReport};
use crate::event_store::{CaptureMetadata, ClosedCapture, EventLog};
use crate::firing::{
    FirePlan, FiringController, MAX_ARM_LEAD_TICKS, PollPolicy, SearchAction, SearchOutcome,
    Trigger,
};
use crate::game_stats::{self, Activity, SessionTally};
use crate::in_flight::FlightPaths;
use crate::live_map::{LiveMap, MapProgress, TargetBoost};
use crate::map::PlanetMap;
use crate::map_change::{BoardChange, BoardModeDetector, BoundarySource, MapChangeDetector};
use crate::protocol::{ClientCommand, EventParser, Point, RecordedEvent, ServerEvent};
use crate::rate_limit::{CommandPlanner, HIT_RESERVE, Priority, TIGHT_LEVEL};
use crate::strategy::{
    BotState, CandidateSearchWork, Decision, EnergyOutlook, HistoryPrefix, MapBelief,
    PreparedRoute, ShotChoice, ShotReason, TargetingPolicy, TargetingSettings, VerificationTiming,
    VerifiedRoutes, WaitReason, live_compute_workers,
};
use crate::tui;
use std::collections::BTreeSet;
use std::error::Error;
use std::io::{self, IsTerminal, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const PROTOCOL_VERSION: u32 = 8;
const SOCKET_POLL_INTERVAL: Duration = Duration::from_millis(200);
const AIM_POLL_INTERVAL: Duration = Duration::from_millis(20);
/// Positions arriving this long after a detected boundary still belong to its burst (a `Planets`
/// boundary can precede the rest of the positions).
const BOUNDARY_POSITION_WINDOW: Duration = Duration::from_secs(5);
/// An ordinary search result is held at most this long before its shot is sent; older, the
/// firing controller searches again shortly before the send (the map may be delayed, D5).
const HELD_MAX_AGE: Duration = Duration::from_secs(1);
/// Prepared shots must fire within `ROUTE_VERIFICATION_AGE` of their verification.
const PREPARED_HELD_MAX_AGE: Duration = Duration::from_millis(150);

type ClientResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

/// How long each recent map's estimate may settle before the stop-time statistics.
const STOP_SETTLE: Duration = Duration::from_secs(1);
// NewtonWars uses 600 server steps. Allow for both 60 Hz and older servers near 30 Hz.
const REMOTE_CLIENT_SPACING: Duration = Duration::from_secs(22);
const STARTUP_TIMEOUT: Duration = Duration::from_secs(3);

pub fn run(config: &AppConfig) -> ClientResult<()> {
    let wave = config.targeting
        && !config.dummy
        && !config.oracle_map_for_policy
        && config.precompute_targets.is_none()
        && config.targeting_settings.residual_correction
        && !config.targeting_settings.flex.needs_full_search();
    run_with_route_preparation(
        config,
        wave.then(|| {
            let mut wave_cache = crate::wave::WaveCache::default();
            RoutePreparation::new(move |key, settings, state, publish| {
                wave_cache.prepare_with_samples(
                    key,
                    settings,
                    state,
                    crate::wave::LIVE_SAMPLES,
                    publish,
                )
            })
        }),
    )
}

/// Run a client with a supplied wave producer. Devtool also uses this for backend comparisons.
pub fn run_with_route_preparation(
    config: &AppConfig,
    prepare: Option<RoutePreparation>,
) -> ClientResult<()> {
    let remote_spacing = (config.clients + config.dummies > 1
        && !crate::config::is_loopback_host(&config.host))
    .then_some(REMOTE_CLIENT_SPACING);
    run_with_startup(config, prepare, remote_spacing)
}

fn run_with_startup(
    config: &AppConfig,
    prepare: Option<RoutePreparation>,
    remote_spacing: Option<Duration>,
) -> ClientResult<()> {
    let running = Arc::new(AtomicBool::new(true));
    let signal_running = Arc::clone(&running);
    if config.targeting && !config.dummy && !config.oracle_map_for_policy {
        eprintln!(
            "Targeting fits a live map from completed trajectories; early shots use a flat field until the first fit lands."
        );
    }
    let names = session_names(config);
    eprintln!(
        "Connecting {} client(s) to {}:{} as {}",
        names.len(),
        config.host,
        config.port,
        names.join(", ")
    );
    let capture = if config.record {
        Some(EventLog::create_session(
            &config.db_path,
            &CaptureMetadata {
                started_at_unix_ms: now_unix_ms()?,
                process_id: std::process::id(),
                host: config.host.clone(),
                port: config.port,
                client_name: names[..config.clients].join(","),
                protocol_version: PROTOCOL_VERSION,
            },
        )?)
    } else {
        None
    };
    let event_log = capture
        .map(Recording::spawn)
        .transpose()?
        .map(|log| Arc::new(Mutex::new(log)));
    let console = Console::spawn()?;
    let aiming = config.targeting && !config.dummy;
    let estimating = aiming && !config.oracle_map_for_policy;
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let (target_workers, estimator_workers) =
        live_compute_workers(cores, config.clients, estimating);
    let target_pool = if aiming {
        Some(Arc::new(
            rayon::ThreadPoolBuilder::new()
                .num_threads(target_workers)
                .thread_name(|index| format!("target-cpu-{index}"))
                .build()?,
        ))
    } else {
        None
    };
    let target_boost = if estimating && estimator_workers >= 3 && target_workers >= 2 {
        Some(Arc::new(TargetBoost::new(Arc::new(
            rayon::ThreadPoolBuilder::new()
                .num_threads(target_workers + 1)
                .thread_name(|index| format!("target-boost-cpu-{index}"))
                .build()?,
        ))))
    } else {
        None
    };
    let (map_feed, map_worker) = LiveMap::spawn(
        estimating,
        Settings {
            planets: config.planets,
            learn_planets: config.learn_planets,
            carry_planets: config.carry_planets,
            threads: estimator_workers,
            ..Settings::default()
        },
        target_boost,
    );
    let live_map = map_worker.is_some();
    if let Some(id) = lock_event_log(&event_log)?.map(|log| log.capture_id()) {
        map_feed.set_capture(id);
    }
    let tallies: Vec<Arc<Mutex<SessionTally>>> = names
        .iter()
        .map(|name| Arc::new(Mutex::new(SessionTally::new(name))))
        .collect();
    // What is in memory now (only the shot tallies without a live map); printed once. The lock
    // is held while printing, so a second Ctrl+C during the print exits after it.
    let printed = Arc::new(Mutex::new(false));
    let print_immediate = {
        let (map_feed, tallies, printed) =
            (map_feed.clone(), tallies.clone(), Arc::clone(&printed));
        move || {
            let mut printed = printed
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if std::mem::replace(&mut *printed, true) {
                return Vec::new();
            }
            let maps = if live_map {
                map_feed.maps()
            } else {
                Vec::new()
            };
            let tallies: Vec<SessionTally> =
                tallies.iter().map(|t| t.lock().unwrap().clone()).collect();
            eprint!("{}", game_stats::immediate_report(&maps, &tallies));
            maps
        }
    };
    // First Ctrl+C: stop the sessions (no new shots), print the statistics, settle each recent
    // map, print it, exit. A second one prints the in-memory statistics if they are not out yet
    // and exits at once.
    // Stop requests so far: Ctrl+C presses and a lost server connection, which counts as the
    // first press.
    let stops = Arc::new(AtomicUsize::new(0));
    let signal_stops = Arc::clone(&stops);
    let print_on_exit = print_immediate.clone();
    // The signal handler; the live view calls it for a Ctrl+C key (raw mode has no SIGINT).
    let interrupt: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        tui::restore();
        if signal_stops.fetch_add(1, Ordering::SeqCst) == 0 {
            signal_running.store(false, Ordering::SeqCst);
            eprintln!("Stopping: statistics follow (Ctrl+C again to exit now)");
        } else {
            print_on_exit();
            eprintln!("Exiting now");
            std::process::exit(130);
        }
    });
    let signal_interrupt = Arc::clone(&interrupt);
    ctrlc::set_handler(move || signal_interrupt())?;
    // The live terminal view, when stdout is a terminal; stdout and stderr go to the run log
    // meanwhile. Dropped (terminal restored) before the statistics.
    let run_log = config.db_path.with_extension("log");
    let view = if config.tui && io::stdout().is_terminal() {
        let sources = tui::Sources {
            tallies: tallies.clone(),
            map: live_map.then(|| map_feed.clone()),
            stops: Arc::clone(&stops),
            interrupt,
        };
        match tui::start(sources, &run_log) {
            Ok(view) => Some(view),
            Err(error) => {
                eprintln!("Live view unavailable ({error}); plain logging");
                None
            }
        }
    } else {
        None
    };
    let routes = ((config.precompute_targets == Some(true) || prepare.is_some())
        && estimating
        && !config.targeting_settings.flex.needs_full_search())
    .then(|| RoutePool::spawn_with(prepare))
    .transpose()?
    .map(Arc::new);
    let mut workers = Vec::new();
    let mut previous_admission = None;
    let remote_round = remote_spacing.map(|_| Arc::new(Mutex::new(RemoteRound::default())));
    for (index, name) in names.into_iter().enumerate() {
        let peer = if let Some((admission, spacing)) = previous_admission.take() {
            let Some(peer) = wait_for_remote_client(&admission, &running, spacing, &name) else {
                break;
            };
            Some(peer)
        } else {
            None
        };
        let ready = remote_spacing.map(|spacing| {
            let (ready, admission) = mpsc::sync_channel(1);
            previous_admission = Some((admission, spacing));
            ready
        });
        let mut config = config.clone();
        // Added dummies come after the clients, so the first client stays the one that records
        // world events and feeds the map. They are opponents to the capture: not recorded as ours.
        let added_dummy = index >= config.clients;
        config.dummy |= added_dummy;
        if config.supports_sparse_opening() {
            config
                .targeting_settings
                .sparse_policy
                .get_or_insert_with(|| opening::live_policy(estimator_workers));
        } else {
            config.targeting_settings.sparse_policy = None;
        }
        let target_pool = target_pool.clone().filter(|_| !config.dummy);
        let routes = routes.clone().filter(|_| !config.dummy);
        let running = Arc::clone(&running);
        let event_log = event_log.clone().filter(|_| !added_dummy);
        let map_feed = map_feed.clone();
        let tally = Arc::clone(&tallies[index]);
        let stops = Arc::clone(&stops);
        let console = console.sender();
        let remote_round = remote_round.clone();
        workers.push(std::thread::spawn(move || {
            let mut startup = SessionStartup {
                remote_round,
                ready,
                admitted: false,
            };
            let result = run_worker(
                &config,
                index,
                &name,
                &running,
                event_log,
                &map_feed,
                &tally,
                target_pool,
                routes.as_deref(),
                &console,
                peer,
                &mut startup,
            );
            tally.lock().unwrap().activity = Activity::Stopped;
            if peer.is_some() && !startup.admitted {
                if running.load(Ordering::SeqCst)
                    && let Err(error) = &result
                {
                    tui::note(format!(
                        "{name}: could not join ({error}); continuing with {index} client(s)"
                    ));
                }
                return Ok(());
            }
            // A game that goes away (the server closed or dropped the connection while the run
            // was going) ends the run like a first Ctrl+C: statistics, settle, exit.
            let lost = match &result {
                Ok(()) => running.load(Ordering::SeqCst),
                Err(error) => connection_lost(error.as_ref()),
            };
            if lost {
                tui::restore();
                if let Err(error) = &result {
                    eprintln!("{name}: server connection lost ({error})");
                }
                if stops.fetch_add(1, Ordering::SeqCst) == 0 {
                    eprintln!("Stopping: statistics follow (Ctrl+C to exit now)");
                }
            }
            if lost || result.is_err() {
                running.store(false, Ordering::SeqCst);
            }
            if lost { Ok(()) } else { result }
        }));
    }
    for tally in &tallies[workers.len()..] {
        tally.lock().unwrap().activity = Activity::Stopped;
    }
    let mut worker_error = None;
    for worker in workers {
        match worker.join() {
            Ok(Ok(())) => {}
            Ok(Err(error)) if worker_error.is_none() => worker_error = Some(error),
            Err(_) if worker_error.is_none() => {
                worker_error = Some("client worker panicked".into())
            }
            _ => {}
        }
    }
    if view.is_some() {
        drop(view);
        eprintln!("Run log: {}", run_log.display());
    }
    // Statistics: what is in memory now, then each recent map once it has settled.
    let maps = print_immediate();
    if let Some(map_worker) = map_worker {
        for settled in map_feed.settle(STOP_SETTLE) {
            let truth = maps
                .iter()
                .find(|m| m.epoch == settled.epoch)
                .and_then(|m| m.truth.as_deref());
            eprint!("{}", game_stats::settled_report(&settled, truth));
        }
        drop(map_feed);
        if map_worker.join().is_err() && worker_error.is_none() {
            worker_error = Some("map fitter worker panicked".into());
        }
    }
    let capture_result =
        lock_event_log(&event_log)?.map_or(Ok(()), |mut log| log.finish(now_unix_ms()?));
    console.finish();
    if let (Some(error), Err(capture_error)) = (&worker_error, &capture_result) {
        eprintln!("Client session ended with {error} while the capture writer was failing");
        return Err(capture_error.to_string().into());
    }
    capture_result?;
    if let Some(error) = worker_error {
        #[cfg(target_os = "macos")]
        if let Some(failure) = error.downcast_ref::<connect::Failure>() {
            failure.print_diagnostics();
        }
        return Err(error);
    }
    Ok(())
}

/// Whether a session error means the server went away (the game ended or crashed).
fn connection_lost(error: &(dyn Error + Send + Sync + 'static)) -> bool {
    error.downcast_ref::<io::Error>().is_some_and(|error| {
        matches!(
            error.kind(),
            io::ErrorKind::BrokenPipe
                | io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::NotConnected
                | io::ErrorKind::UnexpectedEof
        )
    })
}

/// The clients' names, then the added dummies'.
fn session_names(config: &AppConfig) -> Vec<String> {
    (0..config.clients)
        .map(|index| client_name(config, index))
        .chain((1..=config.dummies).map(|index| format!("Dummy{index}")))
        .collect()
}

fn client_name(config: &AppConfig, index: usize) -> String {
    if index == 0 {
        return config.name.clone();
    }
    let mut names = vec![config.name.clone()];
    for name in [
        "Einstein", "Curie", "Galilei", "Feynman", "Noether", "Faraday", "Maxwell", "Hawking",
        "Turing", "Herschel", "Hubble",
    ] {
        if !names.iter().any(|existing| existing == name) {
            names.push(name.to_owned());
        }
    }
    names
        .get(index)
        .cloned()
        .unwrap_or_else(|| format!("Scientist{index}"))
}

fn run_worker(
    config: &AppConfig,
    index: usize,
    name: &str,
    running: &AtomicBool,
    event_log: Option<Arc<Mutex<Recording>>>,
    map_feed: &LiveMap,
    tally: &Mutex<SessionTally>,
    target_pool: Option<Arc<rayon::ThreadPool>>,
    route_pool: Option<&RoutePool>,
    console: &mpsc::SyncSender<String>,
    peer: Option<SocketAddr>,
    startup: &mut SessionStartup,
) -> ClientResult<()> {
    if peer.is_some() && !running.load(Ordering::SeqCst) {
        return Ok(());
    }
    let mut stream = match peer {
        Some(peer) => TcpStream::connect_timeout(&peer, STARTUP_TIMEOUT)?,
        None => connect::open(&config.host, config.port)?,
    };
    run_session(
        &mut stream,
        name,
        index,
        config.dummy,
        config.targeting,
        config.oracle_map_for_policy,
        config.targeting_settings,
        running,
        event_log,
        map_feed,
        tally,
        target_pool,
        route_pool,
        Some(console),
        startup,
    )
}

fn run_session(
    stream: &mut TcpStream,
    name: &str,
    bot_index: usize,
    dummy: bool,
    targeting: bool,
    oracle_map_for_policy: bool,
    mut targeting_settings: TargetingSettings,
    running: &AtomicBool,
    event_log: Option<Arc<Mutex<Recording>>>,
    map_feed: &LiveMap,
    tally: &Mutex<SessionTally>,
    target_pool: Option<Arc<rayon::ThreadPool>>,
    route_pool: Option<&RoutePool>,
    console: Option<&mpsc::SyncSender<String>>,
    startup: &mut SessionStartup,
) -> ClientResult<()> {
    let mut planner = CommandPlanner::new(Instant::now());
    stream.set_write_timeout(Some(SOCKET_POLL_INTERVAL))?;
    stream.set_read_timeout(Some(STARTUP_TIMEOUT))?;
    let welcome = read_prompt(stream)?;
    print!("{}", String::from_utf8_lossy(&welcome));
    io::stdout().flush()?;
    if !running.load(Ordering::SeqCst) {
        return Ok(());
    }

    send_command(
        stream,
        &event_log,
        name,
        planner.setup(
            ClientCommand::SetName {
                name: name.to_owned(),
            },
            Instant::now(),
        )?,
    )?;

    // While still in text mode the server emits a fresh prompt after each command.
    // Consume the prompt following the name before switching to binary bot events.
    let _ = read_prompt(stream)?;
    if !running.load(Ordering::SeqCst) {
        return Ok(());
    }
    send_command(
        stream,
        &event_log,
        name,
        planner.setup(
            ClientCommand::NegotiateProtocol {
                version: PROTOCOL_VERSION,
            },
            Instant::now(),
        )?,
    )?;
    let admission_deadline = startup
        .ready
        .as_ref()
        .map(|_| Instant::now() + STARTUP_TIMEOUT);
    startup.admitted = admission_deadline.is_none();

    let aiming = targeting && !dummy;
    stream.set_read_timeout(Some(if aiming {
        AIM_POLL_INTERVAL
    } else {
        SOCKET_POLL_INTERVAL
    }))?;
    let mut parser = EventParser::new();
    let mut binary_started = false;
    let mut bot_state = BotState::default();
    let mut oracle_belief = None;
    let mut opening = targeting_settings
        .sparse_policy
        .filter(|policy| {
            aiming && !oracle_map_for_policy && *policy != crate::strategy::SparsePolicy::Ordinary
        })
        .map(|policy| opening::Opening::start(policy, targeting_settings.sparse_timings));
    targeting_settings.angle_step_degrees = [8, 10, 12][bot_index % 3];
    let mut target_wake = None;
    let mut aim = if aiming {
        let (wake, notify) = TargetWake::pair()?;
        target_wake = Some(wake);
        let mut policy = TargetingPolicy::new(targeting_settings);
        if let Some(pool) = target_pool {
            policy = policy.with_pool(pool);
        }
        Some(TargetWorker::spawn(
            policy,
            targeting_settings,
            map_feed.target_boost.clone(),
            notify,
        )?)
    } else {
        None
    };
    let mut firing: FiringController<TargetResult> = FiringController::new(
        Instant::now(),
        if aiming {
            PollPolicy::Ledger
        } else {
            PollPolicy::Fixed
        },
        MAX_ARM_LEAD_TICKS,
    );
    if running.load(Ordering::SeqCst) {
        poll_energy(&mut firing, &mut planner, stream, &event_log, name)?;
    }
    let mut buffer = [0u8; 4096];
    let mut full_search_next = false;
    // The latest finished shot (shooter, end): a reposition at its end was its kill.
    let mut last_shot_end: Option<(u32, Point)> = None;
    let mut awaiting_own_position = false;
    let mut map_change = MapChangeDetector::default();
    let mut board = BoardModeDetector::default();
    let mut routes = route_pool.map(RouteSearch::new);
    let mut local_boundary = None;
    let mut boundary_seen_at = None;
    let mut world_revision = 0u64;
    // The first session records shared world events and owns the map fit and capture rollover;
    // every session detects boundaries itself for its own targeting state and firing pause.
    let canonical = bot_index == 0;
    let feeds_map = targeting && !dummy && !oracle_map_for_policy && canonical;
    let mut waiting_for_round = !canonical && startup.remote_round.is_some();
    'session: loop {
        if !running.load(Ordering::SeqCst) {
            break;
        }
        if !startup.admitted && admission_deadline.is_some_and(|until| Instant::now() >= until) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "server did not acknowledge bot protocol",
            )
            .into());
        }
        let read = if let Some(wake) = &mut target_wake {
            // Wake for the firing controller's next deadline, at most every 20 ms (a fixed 20 ms
            // timer can miss a 16.7 ms server step).
            // A deadline already passed is one the loop could not act on yet (worker busy, board
            // mode, a running refresh): the 20 ms timer covers it, no busy loop.
            let now = Instant::now();
            let deadline = firing.next_wake(now);
            let timeout = if deadline > now {
                (deadline - now).min(AIM_POLL_INTERVAL)
            } else {
                AIM_POLL_INTERVAL
            };
            match wake.wait(stream, timeout) {
                Ok(true) => stream.read(&mut buffer),
                Ok(false) => Err(io::ErrorKind::WouldBlock.into()),
                Err(error) => Err(error),
            }
        } else {
            stream.read(&mut buffer)
        };
        let received_at = Instant::now();
        match read {
            Ok(0) if !startup.admitted => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "server closed before acknowledging bot protocol",
                )
                .into());
            }
            Ok(0) => {
                tui::note(format!("{name}: server closed the connection"));
                break;
            }
            Ok(length) => {
                let chunk = if binary_started {
                    &buffer[..length]
                } else {
                    let text = handshake_text_len(&buffer[..length]);
                    binary_started = text < length;
                    &buffer[text..length]
                };
                for event in parser.feed(chunk)? {
                    if !running.load(Ordering::SeqCst) {
                        break 'session;
                    }
                    if matches!(event, ServerEvent::OwnId { .. })
                        && let Some(ready) = startup.ready.take()
                    {
                        let _ = ready.send(Admission {
                            peer: stream.peer_addr()?,
                            at: Instant::now(),
                        });
                        startup.admitted = true;
                    }
                    let now_ms = now_unix_ms()?;
                    let boundary = map_change.observe(&event);
                    if canonical
                        && matches!(event, ServerEvent::ShotBegin { player_id, angle, velocity }
                            if Some(player_id) == bot_state.own_id()
                                && !crate::players::is_debris(angle, velocity))
                        && let Some(routes) = &mut routes
                    {
                        routes.projectile_started();
                    }
                    match event {
                        ServerEvent::GameMode { .. } | ServerEvent::OwnEnergy { .. } => {}
                        ServerEvent::OwnId { .. }
                        | ServerEvent::PlayerPosition { .. }
                        | ServerEvent::PlayerLeave { .. }
                        | ServerEvent::ShotBegin { .. }
                        | ServerEvent::ShotFin { .. }
                        | ServerEvent::ShotFinished { .. }
                        | ServerEvent::Planets { .. } => world_revision += 1,
                    }
                    if let Some(change) = board.observe(&event, now_ms) {
                        report_board_change(&event_log, name, now_ms, change, "shot_finished")?;
                    }
                    tally.lock().unwrap().observe(
                        &event,
                        bot_state.own_id(),
                        bot_state.player_positions(),
                    );
                    let own_id = bot_state.own_id();
                    let mut own_kill = false;
                    let roster_changed = match &event {
                        ServerEvent::PlayerPosition { player_id, x, y } => {
                            let old = bot_state.player_positions().get(player_id);
                            let moved = old != Some(&Point { x: *x, y: *y });
                            if moved {
                                // As `players`: a shot that just ended at the old position killed.
                                let end = last_shot_end.take();
                                own_kill = Some(*player_id) != own_id
                                    && old.zip(end).is_some_and(|(old, (shooter, end))| {
                                        Some(shooter) == own_id
                                            && (end.x - old.x).hypot(end.y - old.y)
                                                <= crate::players::KILL_RADIUS
                                    });
                            }
                            moved && Some(*player_id) != own_id
                        }
                        ServerEvent::PlayerLeave { player_id } => Some(*player_id) != own_id,
                        _ => false,
                    };
                    let own_projectile_finished = match &event {
                        ServerEvent::ShotFin {
                            player_id,
                            angle,
                            velocity,
                            points,
                        } => {
                            last_shot_end = points.last().map(|end| (*player_id, end.clone()));
                            let killed_enemy = points.last().is_some_and(|end| {
                                bot_state.player_positions().iter().any(|(&pid, pos)| {
                                    Some(pid) != own_id
                                        && (end.x - pos.x).hypot(end.y - pos.y) <= 4.5
                                })
                            });
                            Some(*player_id) == own_id
                                && !crate::players::is_debris(*angle, *velocity)
                                && !killed_enemy
                        }
                        ServerEvent::ShotFinished { player_id, .. } => Some(*player_id) == own_id,
                        _ => false,
                    };
                    bot_state.observe_at(&event, now_ms);
                    let mut own_placement_changed = false;
                    match event {
                        ServerEvent::PlayerPosition { player_id, .. }
                        | ServerEvent::PlayerLeave { player_id } => {
                            if let Some(aim) = &mut aim {
                                aim.player_changed(player_id);
                                // An invalidated prepared result can trigger the ordinary
                                // fallback. Let that path finish and apply its usual checks.
                                if roster_changed && route_pool.is_none_or(|pool| pool.wave) {
                                    aim.cancel();
                                }
                            }
                            own_placement_changed = Some(player_id) == bot_state.own_id();
                            if own_placement_changed
                                && matches!(event, ServerEvent::PlayerPosition { .. })
                            {
                                awaiting_own_position = false;
                                planner.own_player_placed();
                                firing.own_placed(received_at);
                            }
                        }
                        ServerEvent::OwnId { .. } => awaiting_own_position = false,
                        _ => {}
                    }
                    let (own_launch, own_death) = if let ServerEvent::ShotBegin {
                        player_id,
                        angle,
                        velocity,
                    } = &event
                        && Some(*player_id) == bot_state.own_id()
                    {
                        // The server respawned us before sending the debris. Our new placement
                        // follows the burst and may be in the next socket read.
                        let debris = crate::players::is_debris(*angle, *velocity);
                        awaiting_own_position |= debris;
                        (true, debris)
                    } else {
                        (false, false)
                    };
                    let own_life_ended = boundary.is_some()
                        || own_placement_changed
                        || matches!(event, ServerEvent::OwnId { .. })
                        || own_death;
                    if own_life_ended && let Some(routes) = &mut routes {
                        routes.reset();
                    } else if roster_changed && let Some(routes) = &mut routes {
                        routes.roster_changed();
                    }
                    if own_life_ended || own_launch {
                        // Own launches and a new life change our energy and races: a search in
                        // progress is discarded and the firing controller decides again.
                        if let Some(aim) = &aim {
                            aim.cancel();
                        }
                    }
                    if aiming {
                        if let ServerEvent::ShotBegin {
                            velocity, angle, ..
                        } = &event
                            && own_launch
                            && !own_death
                        {
                            let record = firing.own_shot_begin(received_at, *velocity, *angle);
                            if let Some(log) = lock_event_log(&event_log)? {
                                log.diagnostic(
                                    now_ms,
                                    name,
                                    "shot_fired",
                                    serde_json::json!({
                                        "angle_degrees": angle,
                                        "record": record,
                                    }),
                                )?;
                            }
                        }
                        if own_death {
                            firing.own_death(received_at);
                        }
                        if own_kill {
                            firing.own_kill();
                        }
                        if boundary.is_some() {
                            firing.map_reset(received_at);
                        } else if roster_changed {
                            firing.roster_changed(received_at);
                        }
                        if own_projectile_finished {
                            firing.own_projectile_finished(received_at);
                        }
                    }
                    if let Some(source) = boundary {
                        if aiming {
                            local_boundary = Some(map_change.boundary_positions().to_vec());
                            boundary_seen_at = Some(received_at);
                        }
                        // Shots, coverage and the belief of the old map no longer apply.
                        bot_state.start_new_map();
                        if targeting_settings.experiment_best {
                            bot_state.forecast_best();
                        }
                        tally.lock().unwrap().new_map();
                        oracle_belief = None;
                        if let Some(o) = &mut opening {
                            o.reset();
                        }
                        if let Some(change) = board.new_map() {
                            report_board_change(&event_log, name, now_ms, change, "new_map")?;
                        }
                        tui::note(format!(
                            "{name}: map boundary ({}): new map",
                            source.as_str()
                        ));
                        if canonical {
                            start_next_map(
                                feeds_map,
                                map_feed,
                                &bot_state,
                                &event_log,
                                now_ms,
                                source,
                                map_change.boundary_positions(),
                            )?;
                        }
                    } else if targeting_settings.experiment_best
                        && matches!(event, ServerEvent::Planets { .. })
                    {
                        // A second boundary notification still resets BotState's player ledger.
                        bot_state.forecast_best();
                    } else if let ServerEvent::PlayerPosition { player_id, x, y } = &event
                        && boundary_seen_at.is_some_and(|start| {
                            received_at.duration_since(start) < BOUNDARY_POSITION_WINDOW
                        })
                        && let Some(positions) = &mut local_boundary
                        && !positions.iter().any(|(id, _, _)| id == player_id)
                    {
                        // A Planets boundary can arrive before the rest of the position burst.
                        positions.push((*player_id, *x, *y));
                    }
                    if canonical
                        && let Some(round) = &startup.remote_round
                        && (boundary.is_some()
                            || matches!(
                                event,
                                ServerEvent::PlayerPosition { .. }
                                    | ServerEvent::PlayerLeave { .. }
                                    | ServerEvent::OwnEnergy { .. }
                            ))
                    {
                        round
                            .lock()
                            .unwrap()
                            .observe(&event, boundary.map(|_| map_change.boundary_positions()));
                    }
                    if oracle_map_for_policy {
                        if let ServerEvent::Planets { planets } = &event {
                            let mut belief = MapBelief::new(
                                PlanetMap {
                                    planets: planets.clone(),
                                },
                                None,
                            );
                            belief.disclosed_for_aiming = true;
                            oracle_belief = Some(belief);
                            bot_state.set_map_belief(oracle_belief.clone());
                        }
                    }
                    if feeds_map {
                        if let ServerEvent::Planets { planets } = &event {
                            // The disclosed planets of the current map (after a boundary that
                            // this event completed): statistics only.
                            map_feed.set_truth(planets.clone());
                        }
                    }
                    // Every client sees every finished shot, so each can keep its own opening.
                    if let (Some(o), ServerEvent::ShotFin { .. }) = (&mut opening, &event) {
                        o.observe(&event, received_at, map_feed.residual_below_threshold());
                    }
                    if feeds_map
                        && matches!(
                            event,
                            ServerEvent::ShotFin { .. }
                                | ServerEvent::PlayerPosition { .. }
                                | ServerEvent::PlayerLeave { .. }
                        )
                    {
                        map_feed.observe(&event)?;
                    }
                    let own_energy = match &event {
                        ServerEvent::OwnEnergy { energy, .. } => Some(*energy),
                        _ => None,
                    };
                    recording::print(console, || event_summary(&event));
                    if should_record_event(bot_index, &event)
                        && let Some(log) = lock_event_log(&event_log)?
                    {
                        let bot = is_bot_specific(&event).then_some(name);
                        log.event(now_unix_ms()?, bot, RecordedEvent::Inbound(event))?;
                    }
                    if let Some(energy) = own_energy {
                        tally.lock().unwrap().energy = Some(energy);
                        // Replies arrive in order after our debris, so even one received while
                        // awaiting our new position already reports the respawn energy.
                        let reply = firing.energy_reply(received_at, energy);
                        if aiming && let Some(log) = lock_event_log(&event_log)? {
                            log.diagnostic(now_ms, name, "energy_reply", serde_json::json!(reply))?;
                        }
                        if awaiting_own_position {
                            continue;
                        }
                        // On the end card the server simulates nothing: send no commands.
                        let shot = if board.active() || waiting_for_round {
                            None
                        } else if dummy {
                            commands_for_energy(energy, &mut rand::rng()).map(|commands| {
                                let [
                                    ClientCommand::SetVelocity { velocity },
                                    ClientCommand::SetAngle { angle },
                                ] = commands
                                else {
                                    unreachable!("the dummy policy sends velocity, then angle")
                                };
                                (velocity, angle, Priority::Routine)
                            })
                        } else {
                            None
                        };
                        if !running.load(Ordering::SeqCst) {
                            break 'session;
                        }
                        if let Some((velocity, angle, priority)) = shot {
                            send_shot(
                                stream,
                                lock_event_log(&event_log)?.as_deref_mut(),
                                name,
                                &mut planner,
                                velocity,
                                angle,
                                priority,
                            )?;
                        }
                    }
                }
            }
            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock
                    || error.kind() == io::ErrorKind::TimedOut => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        }

        let now_ms = now_unix_ms()?;
        if let Some(change) = board.poll(now_ms) {
            report_board_change(&event_log, name, now_ms, change, "no_shot_finished")?;
            if let Some(aim) = &aim {
                aim.cancel();
            }
        }

        if waiting_for_round
            && let Some(round) = &startup.remote_round
            && let Some(id) = bot_state.own_id()
            && let Some(position) = bot_state.player_positions().get(&id)
        {
            let round = round.lock().unwrap();
            let progress = map_feed.progress();
            // Confirm the join with a position both streams received. A reset between the
            // TCP connect and its initial roster can make a pre-connect map snapshot stale.
            let estimated_epoch = (aiming && !oracle_map_for_policy).then_some(progress.epoch);
            if let Some(epoch) = round.confirm_join(id, position, estimated_epoch) {
                tally.lock().unwrap().start_at_epoch(epoch);
                local_boundary = progress
                    .boundary_anchor
                    .map(|(id, x, y)| vec![(id, f32::from_bits(x), f32::from_bits(y))]);
                waiting_for_round = false;
            }
        }

        if let Some(routes) = &mut routes {
            routes.accept_results();
        }
        firing.tick(Instant::now());
        if let Some(aim) = &mut aim {
            if let Some(mut result) = aim.try_result()? {
                let now = Instant::now();
                if !result.cancelled && result.verified.is_none() {
                    map_feed.record_aim(result.job.progress.epoch, result.search_duration_ms);
                }
                let prepared_rejection = result.verified.as_ref().and_then(|verified| {
                    if prepared_state_changed(&result.job, map_feed, local_boundary.as_deref()) {
                        return Some("prepared_state_changed");
                    }
                    // Rank the verified routes with the searched energy and its wait term.
                    let energy = result.job.energy;
                    result.firing_inputs = Some((now_ms, energy));
                    bot_state.set_energy_outlook(result.job.outlook);
                    result.outcome = verified.choose(&bot_state, energy, now_ms);
                    bot_state.set_energy_outlook(None);
                    (result.outcome.choice.is_none()
                        && result.outcome.wait_reason != Some(WaitReason::OwnHitPending))
                    .then_some("prepared_no_safe_hit")
                });
                if !running.load(Ordering::SeqCst) {
                    break 'session;
                }
                let rejection = if board.active() {
                    Some("board")
                } else if result.cancelled || awaiting_own_position {
                    Some("cancelled")
                } else if prepared_rejection.is_some() {
                    prepared_rejection
                } else if let Some(shot) = result.outcome.choice {
                    fire_time_rejection(
                        &result,
                        shot,
                        &bot_state,
                        &aim.changed_players,
                        world_revision,
                    )
                } else {
                    None
                };
                result.firing_control_us =
                    result.verified.as_ref().map(|_| now.elapsed().as_micros());
                if let Some(reason) = rejection {
                    // A rejected prepared result is retried once via ordinary search at once.
                    full_search_next |=
                        result.verified.is_some() && !matches!(reason, "board" | "cancelled");
                    record_discard(&event_log, name, now_ms, &result, reason, None)?;
                    firing.search_finished(now, SearchOutcome::Discarded);
                } else if let Some(shot) = result.outcome.choice {
                    let max_age = if result.verified.is_some() {
                        // Prepared ages count from the dispatch (`prepared_state_changed`).
                        PREPARED_HELD_MAX_AGE
                            .saturating_sub(now.saturating_duration_since(result.job.dispatched_at))
                    } else {
                        HELD_MAX_AGE
                    };
                    let outcome = SearchOutcome::Shot {
                        payload: result,
                        velocity: f64::from(shot.velocity),
                        angle_degrees: shot.angle_degrees,
                        max_age,
                    };
                    if let SearchAction::Replace(result, plan) =
                        firing.search_finished(now, outcome)
                    {
                        // Re-aim: the armed shot went stale before firing; this replaces it,
                        // through the same send-time check as a held shot.
                        if let Some(reason) = send_time_rejection(
                            &result,
                            shot,
                            board.active(),
                            awaiting_own_position,
                            map_feed,
                            local_boundary.as_deref(),
                            &bot_state,
                            world_revision,
                            targeting_settings.flex,
                        ) {
                            record_discard(&event_log, name, now_ms, &result, reason, Some(&plan))?;
                            full_search_next |= result.verified.is_some();
                            firing.rejected(now);
                            continue 'session;
                        }
                        let firing_json = firing_diagnostic(&result, &plan, 0.0, true);
                        let angle = shot.angle_degrees;
                        match commit_target_result(
                            result,
                            Some(firing_json),
                            &bot_state,
                            targeting_settings.angle_step_degrees,
                            stream,
                            map_feed,
                            &event_log,
                            name,
                            running,
                            &mut planner,
                            console,
                        )? {
                            Commit::Sent(requested_at) => {
                                firing.sent(now, plan, angle, requested_at)
                            }
                            Commit::Deferred | Commit::NotSent => {}
                        }
                    }
                } else {
                    commit_target_result(
                        result,
                        None,
                        &bot_state,
                        targeting_settings.angle_step_degrees,
                        stream,
                        map_feed,
                        &event_log,
                        name,
                        running,
                        &mut planner,
                        console,
                    )?;
                    firing.search_finished(now, SearchOutcome::Wait);
                }
            }

            // A held shot is due: check it against the current state (D5), then send it.
            let now = Instant::now();
            if let Some((held, plan)) = firing.take_due(now) {
                let mut result = held.payload;
                let full_angle = result
                    .outcome
                    .choice
                    .expect("held results carry a shot")
                    .angle_degrees;
                if let Some(shot) = result.outcome.choice_for_budget(&planner)
                    && Some(shot) != result.outcome.choice
                    && !became_known(&result.job.state, &bot_state, shot)
                {
                    result.outcome.choice = Some(shot);
                }
                let shot = result.outcome.choice.expect("held results carry a shot");
                let rejection = send_time_rejection(
                    &result,
                    shot,
                    board.active(),
                    awaiting_own_position,
                    map_feed,
                    local_boundary.as_deref(),
                    &bot_state,
                    world_revision,
                    targeting_settings.flex,
                );
                if let Some(reason) = rejection {
                    record_discard(&event_log, name, now_ms, &result, reason, Some(&plan))?;
                    full_search_next |= result.verified.is_some();
                    firing.rejected(now);
                } else {
                    let held_ms =
                        now.saturating_duration_since(held.received).as_secs_f64() * 1000.0;
                    let firing_json = firing_diagnostic(&result, &plan, held_ms, false);
                    match commit_target_result(
                        result,
                        Some(firing_json),
                        &bot_state,
                        targeting_settings.angle_step_degrees,
                        stream,
                        map_feed,
                        &event_log,
                        name,
                        running,
                        &mut planner,
                        console,
                    )? {
                        Commit::Sent(requested_at) => {
                            firing.sent(now, plan, shot.angle_degrees, requested_at);
                            if shot.angle_degrees != full_angle {
                                recording::print(console, || {
                                    format!(
                                        "BudgetAngle bot={name} full={full_angle} sent={}",
                                        shot.angle_degrees
                                    )
                                });
                            }
                        }
                        Commit::Deferred => firing.deferred(now),
                        Commit::NotSent => firing.rejected(now),
                    }
                }
            }

            if opening.as_mut().is_some_and(opening::Opening::poll)
                && let Some(r) = &mut routes
            {
                r.reset();
            }
            // D11: no map wait. The search uses the latest published belief; the fire-time check
            // stays exact on roster and own state (D5). After a boundary the live map must belong
            // to the new round (never the previous epoch's belief) and the roster must be usable.
            let roster_usable = bot_state
                .own_id()
                .is_some_and(|own| bot_state.player_positions().contains_key(&own))
                && bot_state.player_positions().len() > 1;
            if !waiting_for_round
                && !aim.busy()
                && !bot_state.flex_projectile_limit_reached(targeting_settings.flex)
                && !board.active()
                && !awaiting_own_position
                && roster_usable
                && (oracle_map_for_policy
                    || map_feed
                        .progress()
                        .matches_boundary(local_boundary.as_deref()))
                // Replacing an unacknowledged armed shot can race the original launch.
                && (!(targeting_settings.flex.single_projectile || targeting_settings.flex.overtake)
                    || !firing.armed())
                && let Some(request) = firing.search_request(now)
            {
                let (mut progress, mut belief, mut report) = if oracle_map_for_policy {
                    (map_feed.progress(), oracle_belief.clone(), None)
                } else {
                    map_feed.snapshot_with_progress()
                };
                let full_search_only = std::mem::take(&mut full_search_next);
                let map_source = if let Some(b) = opening.as_ref().and_then(|o| {
                    o.select(
                        targeting_settings.sparse_gate_from,
                        progress.pending_paths,
                        belief.as_ref(),
                    )
                }) {
                    belief = Some(b.clone());
                    // The ordinary publication and its cached flights refer to a different map.
                    progress.belief_version = None;
                    report = None;
                    "sparse"
                } else if oracle_map_for_policy {
                    "oracle"
                } else {
                    "online"
                };
                let mut state = bot_state.snapshot_for_aim();
                state.set_map_belief(belief.clone());
                state.set_clock_ms(now_ms);
                state.set_energy_outlook(request.outlook);
                let capture_id = lock_event_log(&event_log)?.map(|log| log.capture_id());
                let route_input = routes.as_ref().map(|search| {
                    let matching_map = progress.matches_boundary(local_boundary.as_deref());
                    let batch = matching_map
                        .then(|| search.usable(progress.epoch))
                        .flatten();
                    let state = if full_search_only {
                        "fallback"
                    } else if !matching_map {
                        "boundary_pending"
                    } else if batch.is_none() {
                        if search.pending() {
                            "searching"
                        } else {
                            "unavailable"
                        }
                    } else if batch.is_some_and(|batch| batch.routes.is_empty()) {
                        "empty"
                    } else {
                        "ready"
                    };
                    RouteInput {
                        state,
                        supplement: route_pool.is_some_and(|pool| pool.wave),
                        refresh_pending: search.pending(),
                        hints: batch
                            .filter(|_| !full_search_only)
                            .map(|batch| Arc::clone(&batch.routes)),
                        flight_paths: matching_map
                            .then(|| search.flight_paths(progress.epoch, progress.belief_version))
                            .flatten(),
                        belief_version: batch.and_then(|batch| batch.belief_version),
                        age_ms: batch.map(|batch| batch.ready_at.elapsed().as_millis()),
                        search_us: batch.map(|batch| batch.search_time.as_micros()),
                        wave_rows: batch.and_then(|batch| batch.wave_rows),
                        ready_before_energy: batch
                            .map(|batch| batch.ready_at <= request.requested_at),
                    }
                });
                firing.search_started();
                aim.start(TargetJob {
                    // Replacement searches keep their original controls for the armed-shot
                    // duplicate check. An ordinary held shot is scheduled by speed alone.
                    budget_preview: (!targeting_settings.disable_budget_angles
                        && !matches!(request.trigger, Trigger::Reaim | Trigger::Refresh)
                        && planner.budget().level(now) < HIT_RESERVE)
                        .then(|| planner.clone()),
                    state,
                    history: bot_state.history_prefix(),
                    dispatched_at: Instant::now(),
                    requested_at: request.requested_at,
                    world_revision,
                    route_input,
                    belief,
                    report,
                    progress,
                    energy: request.energy,
                    outlook: request.outlook,
                    trigger: request.trigger,
                    map_source,
                    capture_id,
                })?;
            }
        }

        if let Some(routes) = &mut routes
            && !waiting_for_round
            && !board.active()
            && !awaiting_own_position
            && bot_state
                .own_id()
                .is_some_and(|own| bot_state.player_positions().contains_key(&own))
            && bot_state.player_positions().len() > 1
        {
            let snapshot = |early| {
                let (_, (progress, belief, _)) = map_feed.snapshot_when(|progress, belief| {
                    (progress.matches_boundary(local_boundary.as_deref())
                        && (early || belief.and_then(|b| b.paths_fitted).is_some_and(|n| n >= 96)))
                    .then_some(())
                })?;
                let mut state = bot_state.snapshot_for_aim();
                let sparse = opening.as_ref().and_then(|o| {
                    o.select(
                        targeting_settings.sparse_gate_from,
                        progress.pending_paths,
                        belief.as_ref(),
                    )
                });
                state.set_map_belief(sparse.cloned().or(belief));
                state.set_clock_ms(now_ms);
                Some((
                    progress.epoch,
                    if sparse.is_some() {
                        None
                    } else {
                        progress.belief_version
                    },
                    state,
                ))
            };
            let early = route_pool.is_some_and(|pool| pool.wave);
            routes.start(targeting_settings, || snapshot(early));
            if canonical && !early {
                routes.start_flights(targeting_settings, || snapshot(false));
            }
        }

        let now = Instant::now();
        planner.budget().set_step_rate(bot_state.step_rate(), now);
        firing.set_step_rate_hint(bot_state.measured_step_rate());
        firing.set_budget_tight(planner.budget().level(now) < TIGHT_LEVEL);
        poll_energy(&mut firing, &mut planner, stream, &event_log, name)?;
        tally.lock().unwrap().activity = if board.active() {
            Activity::BoardMode
        } else if aim.as_ref().is_some_and(TargetWorker::busy) {
            Activity::Aiming
        } else {
            Activity::WaitingEnergy
        };
    }

    // Closing TCP is sufficient to leave the game, and never waits for rate-limit credit.
    if !running.load(Ordering::SeqCst) {
        stream.shutdown(Shutdown::Both)?;
    }

    Ok(())
}

/// Map boundary on the canonical session: restart the live fit (keeping the tracked positions,
/// which upstream may send before the boundary is recognized) and roll the capture over.
fn start_next_map(
    feeds_map: bool,
    map_feed: &LiveMap,
    bot_state: &BotState,
    event_log: &Option<Arc<Mutex<Recording>>>,
    now_ms: i64,
    source: BoundarySource,
    new_map_positions: &[(u32, f32, f32)],
) -> ClientResult<()> {
    // A target commit holds this same lock across its epoch check and outbound records.
    let mut log = lock_event_log(event_log)?;
    if feeds_map {
        map_feed.reset(new_map_positions);
        for (player_id, position) in bot_state.player_positions() {
            map_feed.observe(&ServerEvent::PlayerPosition {
                player_id: *player_id,
                x: position.x,
                y: position.y,
            })?;
        }
        eprintln!("LiveMap reset: new map epoch");
    }
    if let Some(log) = &mut log {
        let capture = log.next_map(now_ms, source.as_str(), new_map_positions.to_vec())?;
        map_feed.set_capture(capture);
    }
    Ok(())
}

fn report_closed_capture(closed: &ClosedCapture) {
    if closed.kept {
        eprintln!(
            "Closed capture {} ({} completed paths)",
            closed.capture_id, closed.completed_paths
        );
    } else {
        eprintln!(
            "Deleted capture {}: {} completed paths, fewer than {}",
            closed.capture_id,
            closed.completed_paths,
            crate::event_store::MIN_COMPLETED_PATHS
        );
    }
}

fn report_board_change(
    event_log: &Option<Arc<Mutex<Recording>>>,
    name: &str,
    now_ms: i64,
    change: BoardChange,
    reason: &str,
) -> ClientResult<()> {
    let active = change == BoardChange::Entered;
    tui::note(format!(
        "{name}: {} ({reason})",
        if active {
            "board mode: pausing commands"
        } else {
            "board mode over: resuming"
        }
    ));
    if let Some(log) = lock_event_log(event_log)? {
        log.diagnostic(
            now_ms,
            name,
            "board_mode",
            serde_json::json!({"active": active, "reason": reason}),
        )?;
    }
    Ok(())
}

struct TargetJob {
    budget_preview: Option<CommandPlanner>,
    state: BotState,
    history: HistoryPrefix,
    dispatched_at: Instant,
    /// When the firing controller asked for this search.
    requested_at: Instant,
    world_revision: u64,
    route_input: Option<RouteInput>,
    belief: Option<MapBelief>,
    report: Option<UpdateReport>,
    progress: MapProgress,
    /// Searched energy: the ledger `firing::HORIZON_TICKS` ahead.
    energy: f64,
    outlook: Option<EnergyOutlook>,
    trigger: Trigger,
    map_source: &'static str,
    capture_id: Option<i64>,
}

struct RouteInput {
    state: &'static str,
    supplement: bool,
    refresh_pending: bool,
    hints: Option<Arc<[PreparedRoute]>>,
    flight_paths: Option<Arc<FlightPaths>>,
    belief_version: Option<u64>,
    age_ms: Option<u128>,
    search_us: Option<u128>,
    wave_rows: Option<usize>,
    ready_before_energy: Option<bool>,
}

struct TargetResult {
    job: TargetJob,
    outcome: Decision,
    verified: Option<VerifiedRoutes>,
    cached_candidates: Option<CandidateSearchWork>,
    route_verification_us: Option<u128>,
    verification_stages: Option<VerificationTiming>,
    energy_to_verification_ready_us: Option<u128>,
    firing_control_us: Option<u128>,
    firing_inputs: Option<(i64, f64)>,
    search_duration_ms: u128,
    queue_delay: Duration,
    cancelled: bool,
}

impl TargetResult {
    fn route_diagnostics(&self) -> Option<serde_json::Value> {
        let routes = self.job.route_input.as_ref()?;
        let mut diagnostic = serde_json::json!({
            "state":routes.state,
            "refresh_pending":routes.refresh_pending,
            "available":routes.hints.as_ref().map(|hints|hints.len()),
            "source_version":routes.belief_version,
            "ready_age_ms":routes.age_ms,
            "precompute_us":routes.search_us,
            "verification_us":self.route_verification_us,
            "verification_stages":self.verification_stages,
            "energy_to_verification_ready_us":self.energy_to_verification_ready_us,
            "ready_before_energy":routes.ready_before_energy,
            "firing_control_us":self.firing_control_us,
            "firing_energy":self.firing_inputs.map(|(_, energy)| energy),
            "firing_clock_ms":self.firing_inputs.map(|(clock, _)| clock),
            "selection":if self.verified.is_some() {"prepared"} else {"full_search"},
        });
        if let Some(rows) = routes.wave_rows {
            diagnostic["wave_rows"] = serde_json::json!(rows);
        }
        if let Some(work) = self.cached_candidates {
            diagnostic["cached_candidates"] = serde_json::json!(work);
        }
        Some(diagnostic)
    }
}

/// One dedicated worker per connection. The receive loop retains exclusive command ownership.
struct TargetWorker {
    requests: Option<mpsc::SyncSender<(TargetJob, Arc<AtomicBool>)>>,
    results: mpsc::Receiver<TargetResult>,
    thread: Option<std::thread::JoinHandle<()>>,
    active: Option<Arc<AtomicBool>>,
    changed_players: BTreeSet<u32>,
}

impl TargetWorker {
    fn spawn(
        mut policy: TargetingPolicy,
        settings: TargetingSettings,
        boost: Option<Arc<TargetBoost>>,
        mut notify: std::os::unix::net::UnixStream,
    ) -> io::Result<Self> {
        let mut boosted_policy = boost
            .as_ref()
            .map(|boost| TargetingPolicy::new(settings).with_pool(Arc::clone(&boost.pool)));
        let (requests, jobs) = mpsc::sync_channel::<(TargetJob, Arc<AtomicBool>)>(1);
        let (completed, results) = mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("target-session".into())
            .spawn(move || {
                let mut local_flights = FlightPaths::default();
                while let Ok((mut job, running)) = jobs.recv() {
                    let started = Instant::now();
                    let mut queue_delay = Duration::ZERO;
                    let mut route_verification_us = None;
                    let mut verification_stages = None;
                    let mut cached_candidates = None;
                    let flight_paths = job
                        .route_input
                        .as_mut()
                        .and_then(|routes| routes.flight_paths.take());
                    let verified = job
                        .route_input
                        .as_ref()
                        .filter(|routes| {
                            !routes.supplement
                                && routes.hints.as_ref().is_some_and(|hints| !hints.is_empty())
                                && running.load(Ordering::Relaxed)
                        })
                        .and_then(|routes| {
                            let started = Instant::now();
                            let (result, stages) = policy.verify_routes(
                                &job.state,
                                job.energy,
                                routes.hints.as_deref()?,
                                routes.belief_version.is_some()
                                    && routes.belief_version == job.progress.belief_version,
                                flight_paths.as_deref(),
                            );
                            route_verification_us = Some(started.elapsed().as_micros());
                            verification_stages = Some(stages);
                            result
                        });
                    let energy_to_verification_ready_us = verified
                        .as_ref()
                        .map(|_| job.requested_at.elapsed().as_micros());
                    let outcome = if verified.is_some() {
                        queue_delay = started.saturating_duration_since(job.dispatched_at);
                        Decision::default()
                    } else {
                        let lease = boost.as_ref().map(|boost| boost.lease());
                        let policy = if lease.as_deref() == Some(&true) {
                            boosted_policy
                                .as_mut()
                                .expect("boosted policy accompanies lease")
                        } else {
                            &mut policy
                        };
                        policy.aim_pressure = job.progress.aim_pressure;
                        policy.sparse_screen = settings.sparse_screen && job.map_source == "sparse";
                        policy.reaim_search = match job.trigger {
                            Trigger::Roster | Trigger::Reaim => settings.reaim_search,
                            _ => Default::default(),
                        };
                        let queued_for_pool_at = Instant::now();
                        let on_start = || {
                            queue_delay = job.dispatched_at.elapsed();
                            if let Some(boost) = &boost {
                                boost.record_aim_queue_delay(queued_for_pool_at.elapsed());
                            }
                        };
                        let supplement = job
                            .route_input
                            .as_ref()
                            .filter(|routes| routes.supplement)
                            .and_then(|routes| {
                                let hints =
                                    routes.hints.as_deref().filter(|hints| !hints.is_empty())?;
                                let same_belief = routes.belief_version.is_some()
                                    && routes.belief_version == job.progress.belief_version;
                                Some((hints, same_belief))
                            });
                        if let Some(routes) = supplement {
                            let (outcome, work) = policy.decide_on_worker_with_cached_candidates(
                                &job.state,
                                job.energy,
                                job.budget_preview.as_ref(),
                                &running,
                                on_start,
                                routes,
                                Some(&mut local_flights),
                            );
                            cached_candidates = Some(work);
                            outcome
                        } else {
                            policy.decide_on_worker(
                                &job.state,
                                job.energy,
                                job.budget_preview.as_ref(),
                                &running,
                                on_start,
                                Some(&mut local_flights),
                            )
                        }
                    };
                    let search_duration_ms = started.elapsed().as_millis();
                    if completed
                        .send(TargetResult {
                            job,
                            outcome,
                            verified,
                            cached_candidates,
                            route_verification_us,
                            verification_stages,
                            energy_to_verification_ready_us,
                            firing_control_us: None,
                            firing_inputs: None,
                            search_duration_ms,
                            queue_delay,
                            cancelled: !running.load(Ordering::Relaxed),
                        })
                        .is_err()
                    {
                        break;
                    }
                    // The result channel is authoritative. A full wake socket already has
                    // a notification pending; a closed one means the session has exited.
                    let _ = notify.write_all(&[1]);
                }
            })?;
        Ok(Self {
            requests: Some(requests),
            results,
            thread: Some(thread),
            active: None,
            changed_players: BTreeSet::new(),
        })
    }

    fn start(&mut self, job: TargetJob) -> ClientResult<()> {
        debug_assert!(!self.busy());
        let running = Arc::new(AtomicBool::new(true));
        self.requests
            .as_ref()
            .unwrap()
            .try_send((job, Arc::clone(&running)))
            .map_err(|_| "targeting worker could not accept decision")?;
        self.changed_players.clear();
        self.active = Some(running);
        Ok(())
    }

    fn busy(&self) -> bool {
        self.active.is_some()
    }

    fn player_changed(&mut self, id: u32) {
        if self.busy() {
            self.changed_players.insert(id);
        }
    }

    fn cancel(&self) {
        if let Some(running) = &self.active {
            running.store(false, Ordering::Relaxed);
        }
    }

    fn try_result(&mut self) -> ClientResult<Option<TargetResult>> {
        match self.results.try_recv() {
            Ok(mut result) => {
                // The session may have invalidated the result after the worker published it.
                let running = self.active.take().expect("result has an active request");
                result.cancelled |= !running.load(Ordering::Relaxed);
                Ok(Some(result))
            }
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err("targeting worker stopped".into()),
        }
    }
}

impl Drop for TargetWorker {
    fn drop(&mut self) {
        self.cancel();
        self.requests.take();
        // At most one request exists, so the worker can publish into the empty reply slot
        // while the session waits for it to leave.
        let _ = self.thread.take().unwrap().join();
    }
}

fn became_known(snapshot: &BotState, current: &BotState, shot: ShotChoice) -> bool {
    current.is_known_shot(shot.velocity, shot.angle_degrees)
        && !snapshot.is_known_shot(shot.velocity, shot.angle_degrees)
}

/// A prepared result belongs to another map epoch or round, or is too old to fire.
fn prepared_state_changed(
    job: &TargetJob,
    map_feed: &LiveMap,
    local_boundary: Option<&[(u32, f32, f32)]>,
) -> bool {
    let progress = map_feed.progress();
    progress.epoch != job.progress.epoch
        || !progress.matches_boundary(local_boundary)
        || job.dispatched_at.elapsed() > crate::strategy::ROUTE_VERIFICATION_AGE
}

/// The check every send runs (held shots and re-aim replacements): board mode, our respawn
/// wait, a prepared result's round and age, and the fire-time check. Roster changes since the
/// result drop a held shot in the controller already.
#[allow(clippy::too_many_arguments)]
fn send_time_rejection(
    result: &TargetResult,
    shot: ShotChoice,
    board_active: bool,
    awaiting_own_position: bool,
    map_feed: &LiveMap,
    local_boundary: Option<&[(u32, f32, f32)]>,
    state: &BotState,
    world_revision: u64,
    flex: crate::flex::FlexRules,
) -> Option<&'static str> {
    if board_active {
        Some("board")
    } else if awaiting_own_position {
        Some("cancelled")
    } else if state.flex_projectile_limit_reached(flex) {
        Some("flex_projectile_pending")
    } else if (flex.overtake || (flex.long_goodbye && result.job.state.flex_geometry_ready()))
        && result.job.world_revision != world_revision
    {
        Some("flex_timing_state_changed")
    } else if flex.uses_geometry()
        && !result.job.state.flex_geometry_ready()
        && map_feed
            .snapshot_with_progress()
            .1
            .as_ref()
            .is_some_and(MapBelief::flex_geometry_ready)
    {
        Some("flex_map_matured")
    } else if result.verified.is_some()
        && prepared_state_changed(&result.job, map_feed, local_boundary)
    {
        Some("prepared_state_changed")
    } else {
        fire_time_rejection(result, shot, state, &BTreeSet::new(), world_revision)
    }
}

/// The fire-time check (D5) of a search result's shot against the current state: own life,
/// position and projectiles (prepared routes), the victim and the roster (`changed` players since
/// the search started), an observed retry's world, and a shot fired meanwhile. The energy is the
/// firing controller's ledger; the map may be delayed.
fn fire_time_rejection(
    result: &TargetResult,
    shot: ShotChoice,
    state: &BotState,
    changed: &BTreeSet<u32>,
    world_revision: u64,
) -> Option<&'static str> {
    if result.outcome.observed_retry.is_some() && world_revision != result.job.world_revision {
        return Some("observed_retry_state_changed");
    }
    if let Some(reason) = result
        .verified
        .as_ref()
        .and_then(|verified| verified.fire_time_change(shot, state))
    {
        return Some(reason);
    }
    if shot.predicted_victim.is_some_and(|victim| {
        changed.contains(&victim) || !state.player_positions().contains_key(&victim)
    }) {
        return Some("victim_changed");
    }
    if !changed.is_empty() {
        return Some("roster_changed");
    }
    became_known(&result.job.state, state, shot).then_some("already_known")
}

fn record_discard(
    event_log: &Option<Arc<Mutex<Recording>>>,
    name: &str,
    now_ms: i64,
    result: &TargetResult,
    reason: &str,
    plan: Option<&FirePlan>,
) -> ClientResult<()> {
    if let Some(log) = lock_event_log(event_log)?.as_deref_mut()
        && result.job.capture_id == Some(log.capture_id())
    {
        log.diagnostic(
            now_ms,
            name,
            "target_discarded",
            serde_json::json!({
                "reason": reason,
                "trigger": result.job.trigger,
                "aim_queue_delay_ms": result.queue_delay.as_millis(),
                "search_duration_ms": result.search_duration_ms,
                "route_search": result.route_diagnostics(),
                "fire_plan": plan,
            }),
        )?;
    }
    Ok(())
}

/// The `firing` part of a sent decision: why it was searched, the energy it searched with, how
/// long the result was held and the plan it was sent with.
fn firing_diagnostic(
    result: &TargetResult,
    plan: &FirePlan,
    held_ms: f64,
    replacement: bool,
) -> serde_json::Value {
    serde_json::json!({
        "trigger": result.job.trigger,
        "search_energy": result.job.energy,
        "outlook": result.job.outlook,
        "held_ms": held_ms,
        "plan": plan,
        "replacement": replacement,
    })
}

/// Send an energy request when the firing controller wants one and the budget allows it.
fn poll_energy(
    firing: &mut FiringController<TargetResult>,
    planner: &mut CommandPlanner,
    stream: &mut TcpStream,
    event_log: &Option<Arc<Mutex<Recording>>>,
    name: &str,
) -> ClientResult<()> {
    let now = Instant::now();
    if firing.poll_due(now) {
        match planner.energy_poll(now) {
            Some(poll) => {
                send_command(stream, event_log, name, poll)?;
                firing.poll_sent(now);
            }
            None => firing.poll_refused(now),
        }
    }
    Ok(())
}

enum Commit {
    Sent(Instant),
    /// The byte budget deferred the shot.
    Deferred,
    /// No shot (a wait), or the result no longer applies (map, capture, age).
    NotSent,
}

/// Record a decision and send its shot. The capture mutex serializes the validation, decision
/// and shot with map rollover.
fn commit_target_result(
    result: TargetResult,
    firing: Option<serde_json::Value>,
    live_state: &BotState,
    angle_step_degrees: u16,
    stream: &mut TcpStream,
    map_feed: &LiveMap,
    event_log: &Option<Arc<Mutex<Recording>>>,
    name: &str,
    running: &AtomicBool,
    planner: &mut CommandPlanner,
    console: Option<&mpsc::SyncSender<String>>,
) -> ClientResult<Commit> {
    let job = &result.job;
    let choice = result.outcome.choice;
    let capture = job.capture_id;
    let mut log = lock_event_log(event_log)?;
    if job.progress.epoch != map_feed.progress().epoch
        || capture != log.as_deref().map(Recording::capture_id)
        || !running.load(Ordering::SeqCst)
    {
        return Ok(Commit::NotSent);
    }

    let now = now_unix_ms()?;
    let expired = choice
        .zip(result.verified.as_ref())
        .is_some_and(|(shot, verified)| {
            // Sent now, the shot fires within the arming lead: race from now.
            let shot = ShotChoice {
                wait_ticks: 0,
                ..shot
            };
            job.dispatched_at.elapsed() > crate::strategy::ROUTE_VERIFICATION_AGE
                || !verified.can_fire(shot, live_state.step_rate(), now)
        });
    let prepared = result.verified.is_some();
    let requested_at = job.requested_at;
    let paths_fitted = job.belief.as_ref().and_then(|belief| belief.paths_fitted);
    if let Some(log) = log.as_deref_mut() {
        let contacts = job
            .belief
            .as_ref()
            .map_or(&[][..], MapBelief::contact_points);
        let Some(history) = live_state.decision_history(job.history, contacts) else {
            return Ok(Commit::NotSent);
        };
        let staged = log.history.stage(name, &history);
        let history_position = staged.position();
        let budget = planner.budget();
        let budget = (budget.level(Instant::now()), budget.refill());
        let recorded_name = name.to_owned();
        log.record(move |log| {
            let name = recorded_name;
            let mut diagnostic = target_diagnostic(&result, angle_step_degrees, budget, firing);
            let sequence = log.append_staged_decision(now, &name, &mut diagnostic, staged)?;
            if expired {
                log.append_diagnostic(
                    now,
                    &name,
                    "target_discarded",
                    &serde_json::json!({
                        "reason": "prepared_expired_before_send",
                        "decision_sequence": sequence,
                        "aim_queue_delay_ms": result.queue_delay.as_millis(),
                        "search_duration_ms": result.search_duration_ms,
                        "route_search": result.route_diagnostics(),
                    }),
                )?;
            }
            Ok(())
        })?;
        log.history.advance(name, history_position);
    }
    if expired {
        return Ok(Commit::NotSent);
    }
    let Some(shot) = choice else {
        return Ok(Commit::NotSent);
    };
    {
        let (velocity, angle, priority) = shot_of_choice(shot);
        let sent = running.load(Ordering::SeqCst)
            && send_shot(
                stream,
                log.as_deref_mut(),
                name,
                planner,
                velocity,
                angle,
                priority,
            )?;
        let write_elapsed = sent.then(|| requested_at.elapsed().as_micros());
        drop(log);
        if prepared && let Some(elapsed) = write_elapsed {
            recording::print(console, || {
                format!(
                    "PreparedShotTiming bot={name} capture={capture:?} fitted={paths_fitted:?} energy_to_write_us={elapsed}"
                )
            });
        }
        recording::print(console, || {
            format!(
                "TargetChoice reason={:?} velocity={} angle={} miss={:.2} information={:.3}",
                shot.reason,
                shot.velocity,
                shot.angle_degrees,
                shot.miss_distance,
                shot.information_score
            )
        });
        Ok(if sent {
            Commit::Sent(requested_at)
        } else {
            Commit::Deferred
        })
    }
}

fn target_diagnostic(
    result: &TargetResult,
    angle_step_degrees: u16,
    budget: (f64, f64),
    firing: Option<serde_json::Value>,
) -> serde_json::Value {
    let TargetResult {
        job,
        outcome,
        search_duration_ms,
        queue_delay,
        ..
    } = result;
    let TargetJob {
        state: bot_state,
        belief: map_belief,
        report: update_report,
        progress,
        energy,
        map_source,
        ..
    } = job;
    let belief = map_belief.as_ref().map(MapBelief::compact_diagnostic_json);
    let decision = outcome.choice.map(|choice| {
        serde_json::json!({
            "reason": format!("{:?}", choice.reason),
            "velocity": choice.velocity,
            "angle_degrees": choice.angle_degrees,
            "miss_distance": choice.miss_distance,
            "predicted_hit": choice.predicted_hit,
            "predicted_victim": choice.predicted_victim,
            "information_score": choice.information_score,
            "uncertainty_available": choice.uncertainty_available,
            "covered_fraction": choice.covered_fraction,
            "contact_before_target": choice.contact_before_target,
            "victim_doom": choice.victim_doom,
            "doomed_hits_skipped": choice.doomed_hits_skipped,
            "victim_energy": choice.victim_energy,
            "victim_bounty": choice.victim_bounty,
            "flight_ticks": choice.flight_ticks,
            "wait_ticks": choice.wait_ticks,
        })
    });
    serde_json::json!({
            "energy": energy,
            "map_epoch": progress.epoch,
            "map_submitted_watermark": progress.submitted,
            "map_processed_watermark": progress.processed,
            "map_pending_events": progress.pending,
            "map_pending_paths": progress.pending_paths,
            "map_source": map_source,
            "map_belief_version": progress.belief_version,
            "map_belief": belief,
            "map_update_report": update_report,
            "bot_state": bot_state.compact_diagnostic_snapshot(),
            "angle_step_degrees": angle_step_degrees,
            "search_duration_ms": search_duration_ms,
            "aim_queue_delay_ms": queue_delay.as_millis(),
            "route_search": result.route_diagnostics(),
            "choice": decision,
            "decision": outcome.diagnostic_json(),
            "byte_budget": {"level_bytes": budget.0, "refill_bytes_per_second": budget.1},
            "firing": firing,
    })
}

/// Predicted hits may spend the byte reserve; approach and probe shots may not.
fn shot_of_choice(choice: ShotChoice) -> (f64, f64, Priority) {
    let priority = if choice.reason == ShotReason::Hit {
        Priority::Hit
    } else {
        Priority::Routine
    };
    (f64::from(choice.velocity), choice.angle_degrees, priority)
}

fn byte_budget_json(planner: &mut CommandPlanner) -> serde_json::Value {
    let budget = planner.budget();
    serde_json::json!({
        "level_bytes": budget.level(Instant::now()),
        "refill_bytes_per_second": budget.refill(),
    })
}

/// Send one shot if the byte budget covers it at its priority; otherwise record the deferral.
fn send_shot(
    stream: &mut TcpStream,
    log: Option<&mut Recording>,
    name: &str,
    planner: &mut CommandPlanner,
    velocity: f64,
    angle: f64,
    priority: Priority,
) -> ClientResult<bool> {
    match planner.shot(velocity, angle, priority, Instant::now())? {
        Some(commands) => {
            let mut wire = String::with_capacity(32);
            for command in commands {
                let line = command.wire_line()?;
                if let Some(log) = &log {
                    log.event(now_unix_ms()?, Some(name), RecordedEvent::Outbound(command))?;
                }
                wire.push_str(&line);
            }
            // The referee must receive both lines before it can launch. A separate
            // small write for the angle can wait behind the velocity's TCP ACK.
            stream.write_all(wire.as_bytes())?;
            Ok(true)
        }
        None => {
            tui::note(format!(
                "{name}: shot deferred, the byte budget is too low ({priority:?})"
            ));
            if let Some(log) = log {
                log.diagnostic(
                    now_unix_ms()?,
                    name,
                    "byte_budget_deferred",
                    serde_json::json!({
                        "velocity": velocity,
                        "angle_degrees": angle,
                        "priority": format!("{priority:?}"),
                        "byte_budget": byte_budget_json(planner),
                    }),
                )?;
            }
            Ok(false)
        }
    }
}

fn is_bot_specific(event: &ServerEvent) -> bool {
    matches!(
        event,
        ServerEvent::OwnId { .. } | ServerEvent::OwnEnergy { .. }
    )
}

fn should_record_event(bot_index: usize, event: &ServerEvent) -> bool {
    bot_index == 0 || is_bot_specific(event)
}

fn event_summary(event: &ServerEvent) -> String {
    match event {
        ServerEvent::ShotFinished { player_id, points } => {
            format!("ShotFinished player={player_id} points={}", points.len())
        }
        ServerEvent::ShotFin {
            player_id,
            angle,
            velocity,
            points,
        } => format!(
            "ShotFin player={player_id} angle={angle:.1} velocity={velocity:.1} points={}",
            points.len()
        ),
        ServerEvent::Planets { planets } => format!("Planets count={}", planets.len()),
        event => format!("{event:?}"),
    }
}

/// Write a command the byte budget has already covered.
fn send_command(
    stream: &mut TcpStream,
    event_log: &Option<Arc<Mutex<Recording>>>,
    bot_name: &str,
    command: ClientCommand,
) -> ClientResult<()> {
    let line = command.wire_line()?;
    let log = lock_event_log(event_log)?;
    if let Some(log) = &log {
        log.event(
            now_unix_ms()?,
            Some(bot_name),
            RecordedEvent::Outbound(command),
        )?;
    }
    stream.write_all(line.as_bytes())?;
    Ok(())
}

fn lock_event_log(
    event_log: &Option<Arc<Mutex<Recording>>>,
) -> ClientResult<Option<std::sync::MutexGuard<'_, Recording>>> {
    Ok(event_log
        .as_ref()
        .map(|log| log.lock().map_err(|_| "event log mutex poisoned"))
        .transpose()?)
}

/// Leading text bytes before the first binary frame. Until the server processes `b 8` it
/// treats the connection as a text client and may still send it broadcast text (kill messages
/// such as `\r\nA killed B\r\n> `, or a prompt that `read_prompt` did not consume). Binary
/// frames start with their type as a u32 (1-9, little-endian on the servers in use), never with printable ASCII, a
/// carriage return or a newline, and no text follows the first frame.
fn handshake_text_len(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .position(|byte| !matches!(byte, b'\r' | b'\n' | b' '..=b'~'))
        .unwrap_or(bytes.len())
}

fn read_prompt(reader: &mut impl Read) -> ClientResult<Vec<u8>> {
    let mut welcome = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match reader.read(&mut byte) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "server closed before sending its welcome prompt",
                )
                .into());
            }
            Ok(_) => {
                welcome.push(byte[0]);
                if welcome.ends_with(b"> ") {
                    return Ok(welcome);
                }
                if welcome.len() > 4096 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "server welcome exceeded 4096 bytes without a prompt",
                    )
                    .into());
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn paced_clients_stop_scaling_after_a_refusal_and_keep_playing() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let spacing = Duration::from_millis(100);
        let server = std::thread::spawn(move || {
            let accept = || {
                let until = Instant::now() + Duration::from_secs(3);
                loop {
                    match listener.accept() {
                        Ok((socket, _)) => {
                            socket.set_nonblocking(false).unwrap();
                            socket
                                .set_read_timeout(Some(Duration::from_secs(3)))
                                .unwrap();
                            return (socket, Instant::now());
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            assert!(Instant::now() < until, "client did not connect");
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(error) => panic!("{error}"),
                    }
                }
            };
            let read_command = |socket: &mut BufReader<TcpStream>| {
                let mut line = String::new();
                assert_ne!(
                    socket.read_line(&mut line).unwrap(),
                    0,
                    "client disconnected"
                );
                line.trim().to_owned()
            };
            let admit = |mut socket: TcpStream, name: &str, player_id: u32| {
                socket.write_all(b"welcome> ").unwrap();
                let mut socket = BufReader::new(socket);
                assert_eq!(read_command(&mut socket), format!("n {name}"));
                socket.get_mut().write_all(b"> ").unwrap();
                assert_eq!(read_command(&mut socket), "b 8");
                socket.get_mut().write_all(&1u32.to_le_bytes()).unwrap();
                socket
                    .get_mut()
                    .write_all(&player_id.to_le_bytes())
                    .unwrap();
                assert_eq!(read_command(&mut socket), "u");
                socket
            };

            let (first, first_at) = accept();
            let mut first = admit(first, "Einstein", 1);
            let (second, second_at) = accept();
            assert!(second_at.duration_since(first_at) >= spacing);
            let _second = admit(second, "Curie", 2);
            let (third, third_at) = accept();
            assert!(third_at.duration_since(second_at) >= spacing);
            drop(third); // NewtonWars denies admission by closing before the welcome prompt.
            assert_eq!(
                read_command(&mut first),
                "u",
                "the first bot must keep playing"
            );
            assert!(
                matches!(listener.accept(), Err(error) if error.kind() == io::ErrorKind::WouldBlock)
            );
        });
        let config = crate::config::load_args(
            [
                "--name",
                "Einstein",
                "--clients",
                "4",
                "--port",
                &address.port().to_string(),
                "--no-record",
                "--no-target",
                "--no-tui",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .unwrap()
        .unwrap();

        let result = run_with_startup(&config, None, Some(spacing));
        server.join().unwrap();
        result.unwrap();
    }

    #[test]
    fn worker_uses_the_current_jobs_pressure_for_early_screening() {
        let settings = TargetingSettings {
            sparse_screen: true,
            ..Default::default()
        };
        let (_wake, notify) = TargetWake::pair().unwrap();
        let mut worker =
            TargetWorker::spawn(TargetingPolicy::new(settings), settings, None, notify).unwrap();
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        state.set_player_position(2, Point { x: 450.0, y: 100.0 });
        let mut belief = MapBelief::new(
            PlanetMap {
                planets: vec![crate::protocol::Planet {
                    x: 900.0,
                    y: 650.0,
                    radius: 30.0,
                    mass: 2700.0,
                }],
            },
            None,
        );
        for (paths, aim_pressure, map_source, screened) in [
            (8, false, "sparse", true),
            (15, true, "online", false),
            (15, false, "online", false),
            (16, true, "online", true),
            (16, false, "online", true),
        ] {
            belief.paths_fitted = Some(paths);
            state.set_map_belief(Some(belief.clone()));
            let now = Instant::now();
            worker
                .start(TargetJob {
                    budget_preview: None,
                    state: state.clone(),
                    history: state.history_prefix(),
                    dispatched_at: now,
                    requested_at: now,
                    world_revision: 0,
                    route_input: None,
                    belief: Some(belief.clone()),
                    report: None,
                    progress: MapProgress {
                        aim_pressure,
                        ..MapProgress::default()
                    },
                    energy: 25.0,
                    outlook: None,
                    trigger: Trigger::Start,
                    map_source,
                    capture_id: None,
                })
                .unwrap();
            let result = worker.results.recv_timeout(Duration::from_secs(2)).unwrap();
            worker.active.take();
            let recorded = target_diagnostic(&result, 8, (0., 0.), None);
            assert_eq!(recorded["map_source"], map_source);
            assert_eq!(recorded["map_belief"]["paths_fitted"], paths);
            assert_eq!(result.outcome.choice.unwrap().predicted_victim, Some(2));
            assert_eq!(result.outcome.candidates <= 8, screened);
        }
    }

    #[test]
    fn wave_batches_supplement_the_worker_and_reuse_only_matching_physics() {
        let settings = TargetingSettings::default();
        let policy = TargetingPolicy::new(settings);
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        state.set_player_position(2, Point { x: 300.0, y: 100.0 });
        let hints: Arc<[PreparedRoute]> = policy.prepare_route_controls(&state, [(2, 8, 0)]).into();
        assert_eq!(hints.len(), 1);
        let (_wake, notify) = TargetWake::pair().unwrap();
        let mut worker = TargetWorker::spawn(policy, settings, None, notify).unwrap();
        let mut choices = Vec::new();
        for (belief_version, moved) in [(Some(2), false), (Some(1), false), (Some(1), true)] {
            let now = Instant::now();
            if moved {
                state.set_player_position(1, Point { x: 90.0, y: 100.0 });
            }
            worker
                .start(TargetJob {
                    budget_preview: None,
                    state: state.clone(),
                    history: state.history_prefix(),
                    dispatched_at: now,
                    requested_at: now,
                    world_revision: 0,
                    route_input: Some(RouteInput {
                        state: "ready",
                        supplement: true,
                        refresh_pending: false,
                        hints: Some(Arc::clone(&hints)),
                        flight_paths: None,
                        belief_version,
                        age_ms: Some(0),
                        search_us: None,
                        wave_rows: Some(4),
                        ready_before_energy: Some(true),
                    }),
                    belief: None,
                    report: None,
                    progress: MapProgress {
                        belief_version: Some(1),
                        ..MapProgress::default()
                    },
                    energy: 8.0,
                    outlook: None,
                    trigger: Trigger::Start,
                    map_source: "online",
                    capture_id: None,
                })
                .unwrap();
            let result = worker.results.recv_timeout(Duration::from_secs(2)).unwrap();
            worker.active.take();
            assert!(result.verified.is_none());
            let work = result.cached_candidates.unwrap();
            assert_eq!(work.safe_wave_candidates, usize::from(!moved));
            assert_eq!(work.reused_paths > 0, belief_version == Some(1) && !moved);
            let choice = result.outcome.choice.unwrap();
            assert_eq!(choice.predicted_victim, Some(2));
            if moved {
                assert_eq!(
                    Some(choice),
                    TargetingPolicy::new(settings).decide(&state, 8.0).choice
                );
            } else {
                choices.push(choice);
            }
        }
        assert_eq!(choices[0], choices[1]);
    }

    #[test]
    fn commands_reach_the_socket_while_the_capture_writer_is_blocked() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;

        let metadata = CaptureMetadata {
            started_at_unix_ms: 1,
            process_id: 42,
            host: "localhost".into(),
            port: 3490,
            client_name: "Einstein".into(),
            protocol_version: 8,
        };
        let capture = EventLog::create(":memory:", &metadata).unwrap();
        let mut writer = Recording::spawn(capture).unwrap();
        let (started, waiting) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        writer
            .record(move |_| {
                started.send(())?;
                blocked.recv()?;
                Ok(())
            })
            .unwrap();
        waiting.recv_timeout(Duration::from_secs(2)).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (peer, _) = listener.accept().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut planner = CommandPlanner::new(Instant::now());
        let sent = send_shot(
            &mut stream,
            Some(&mut writer),
            "Einstein",
            &mut planner,
            12.0,
            45.0,
            Priority::Hit,
        );
        let mut reader = BufReader::new(peer);
        let mut first = String::new();
        let mut second = String::new();
        let got_first = reader.read_line(&mut first);
        let got_second = reader.read_line(&mut second);
        let (report, rows) = mpsc::channel();
        let enqueued = writer.record(move |log| {
            report.send(log.read_events()?)?;
            Ok(())
        });
        release.send(()).unwrap();
        writer.finish(2).unwrap();
        assert!(sent.unwrap());
        got_first.unwrap();
        got_second.unwrap();
        assert_eq!(first.trim(), "v 12");
        assert_eq!(second.trim(), "45");
        enqueued.unwrap();
        let events = rows.try_recv().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].event.kind(), "set_velocity");
        assert_eq!(events[1].event.kind(), "set_angle");
        assert!(
            events
                .iter()
                .all(|event| event.bot_name.as_deref() == Some("Einstein"))
        );
    }

    #[test]
    fn targeting_does_not_wait_for_pending_map_work() {
        check_targeting_while_map_work_is_pending(false, false);
    }

    #[test]
    fn targeting_aims_with_the_latest_publication_during_pending_work() {
        check_targeting_while_map_work_is_pending(true, false);
    }

    #[test]
    fn targeting_uses_a_newton_batch_prepared_before_the_energy_reply() {
        check_targeting_while_map_work_is_pending(true, true);
    }

    #[test]
    fn the_first_decision_after_a_boundary_waits_for_the_new_rounds_map() {
        // D11 removed the map wait, not the round check: after a boundary (every player moved),
        // a session whose live map still holds the previous round's publication must not aim
        // with it; once the map is reset for the new round it aims at once.
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;
        let (feed, fitter) = LiveMap::spawn_with(Settings::default(), move |_, event, _| {
            matches!(event, ServerEvent::PlayerLeave { player_id: 98 }).then(|| {
                let mut belief = MapBelief::new(PlanetMap { planets: vec![] }, None);
                belief.paths_fitted = Some(192);
                belief
            })
        });
        // The previous round's mature publication.
        feed.observe(&ServerEvent::PlayerLeave { player_id: 98 })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while feed.progress().belief_version.is_none() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let (early_tx, early_rx) = mpsc::channel();
        let (go_tx, go_rx) = mpsc::channel::<()>();
        let (shots_tx, shots_rx) = mpsc::channel();
        let new_positions = [(1u32, 110.0f32, 110.0f32), (2, 210.0, 110.0)];
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.write_all(b"welcome> ").unwrap();
            let mut reader = BufReader::new(socket.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            socket.write_all(b"> ").unwrap();
            for _ in 0..3 {
                line.clear();
                reader.read_line(&mut line).unwrap();
            }
            let mut frames = Vec::new();
            frames.extend(1u32.to_ne_bytes());
            frames.extend(1u32.to_ne_bytes());
            for (id, x, y) in [(1u32, 100.0f32, 100.0f32), (2, 200.0, 100.0)]
                .into_iter()
                .chain(new_positions)
            {
                frames.extend(3u32.to_ne_bytes());
                frames.extend(id.to_ne_bytes());
                frames.extend(x.to_ne_bytes());
                frames.extend(y.to_ne_bytes());
            }
            frames.extend(8u32.to_ne_bytes());
            frames.extend(1u32.to_ne_bytes());
            frames.extend(8.0f64.to_ne_bytes());
            socket.write_all(&frames).unwrap();
            let is_shot = |line: &str| line.trim().parse::<f64>().is_ok() || line.starts_with("v ");
            socket
                .set_read_timeout(Some(Duration::from_millis(50)))
                .unwrap();
            let quiet_until = Instant::now() + Duration::from_millis(500);
            let mut early = 0;
            while Instant::now() < quiet_until {
                line.clear();
                if reader.read_line(&mut line).is_ok_and(|n| n > 0) && is_shot(&line) {
                    early += 1;
                }
            }
            early_tx.send(early).unwrap();
            go_rx.recv().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut shots = 0;
            while shots < 2 {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) if is_shot(&line) => shots += 1,
                    _ => {}
                }
            }
            shots_tx.send(shots).unwrap();
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
            }
        });
        let running = Arc::new(AtomicBool::new(true));
        let worker_running = Arc::clone(&running);
        let worker_feed = feed.clone();
        let path = std::env::temp_dir().join(format!(
            "einsteinbot-boundary-{}-{}.sqlite",
            std::process::id(),
            now_unix_ms().unwrap()
        ));
        let log = Arc::new(Mutex::new(
            Recording::spawn(
                EventLog::create(
                    &path,
                    &CaptureMetadata {
                        started_at_unix_ms: 1,
                        process_id: 42,
                        host: "localhost".into(),
                        port: 3490,
                        client_name: "Einstein".into(),
                        protocol_version: 8,
                    },
                )
                .unwrap(),
            )
            .unwrap(),
        ));
        let worker_log = Arc::clone(&log);
        let client = std::thread::spawn(move || {
            let mut socket = TcpStream::connect(address).unwrap();
            // Not the canonical session: the live map is reset by another session.
            run_session(
                &mut socket,
                "Einstein",
                1,
                false,
                true,
                false,
                TargetingSettings::default(),
                &worker_running,
                Some(worker_log),
                &worker_feed,
                &Mutex::new(SessionTally::new("Einstein")),
                None,
                None,
                None,
                &mut SessionStartup::default(),
            )
        });
        assert_eq!(
            early_rx.recv_timeout(Duration::from_secs(3)).unwrap(),
            0,
            "aimed with the previous round's map"
        );
        feed.reset(&new_positions);
        go_tx.send(()).unwrap();
        assert_eq!(shots_rx.recv_timeout(Duration::from_secs(3)).unwrap(), 2);
        running.store(false, Ordering::SeqCst);
        client.join().unwrap().unwrap();
        server.join().unwrap();
        drop(feed);
        fitter.join().unwrap();
        log.lock().unwrap().drain().unwrap();
        let db = rusqlite::Connection::open(&path).unwrap();
        let data: String = db
            .query_row(
                "SELECT data_json FROM diagnostics WHERE kind = 'target_decision' ORDER BY sequence LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let decision: serde_json::Value = serde_json::from_str(&data).unwrap();
        assert_eq!(decision["map_epoch"], 1);
        assert!(decision["map_belief"].is_null());
        drop(db);
        drop(log);
        std::fs::remove_file(path).unwrap();
    }

    /// D11: a search starts without waiting for queued map work, on the latest publication
    /// (`mature`: one with 192 fitted paths was published before the work that blocks).
    fn check_targeting_while_map_work_is_pending(mature: bool, prepared: bool) {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;
        use std::sync::mpsc;
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (feed, fitter) = LiveMap::spawn_with(Settings::default(), move |_, event, _| {
            if matches!(event, ServerEvent::PlayerLeave { player_id: 98 }) {
                let mut belief = MapBelief::new(PlanetMap { planets: vec![] }, None);
                belief.paths_fitted = Some(192);
                return Some(belief);
            }
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            None
        });
        if mature {
            feed.observe(&ServerEvent::PlayerLeave { player_id: 98 })
                .unwrap();
        }
        feed.observe(&ServerEvent::PlayerLeave { player_id: 99 })
            .unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let (shots_tx, shots_rx) = mpsc::channel();
        let energy: f64 = if prepared { 12.0 } else { 8.0 };
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            socket.write_all(b"welcome> ").unwrap();
            let mut reader = BufReader::new(socket.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            socket.write_all(b"> ").unwrap();
            line.clear();
            reader.read_line(&mut line).unwrap();
            line.clear();
            reader.read_line(&mut line).unwrap();
            line.clear();
            reader.read_line(&mut line).unwrap(); // Initial energy request.
            let mut frames = Vec::new();
            frames.extend(1u32.to_ne_bytes());
            frames.extend(1u32.to_ne_bytes());
            for (id, x, y) in [(1u32, 100.0f32, 100.0f32), (2, 200.0, 100.0)] {
                frames.extend(3u32.to_ne_bytes());
                frames.extend(id.to_ne_bytes());
                frames.extend(x.to_ne_bytes());
                frames.extend(y.to_ne_bytes());
            }
            if prepared {
                socket.write_all(&frames).unwrap();
                frames.clear();
                // Let the client see positions while it still has no energy report.
                // Another poll supplies the timing boundary without a fixed sleep.
                line.clear();
                reader.read_line(&mut line).unwrap();
                assert_eq!(line.trim(), "u");
            }
            frames.extend(8u32.to_ne_bytes());
            frames.extend(1u32.to_ne_bytes());
            frames.extend(energy.to_ne_bytes());
            socket.write_all(&frames).unwrap();
            let energy_sent = Instant::now();

            let mut shots = 0;
            while shots < 2 {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) if line.trim().parse::<f64>().is_ok() || line.starts_with("v ") => {
                        shots += 1
                    }
                    _ => {}
                }
            }
            shots_tx.send((shots, energy_sent.elapsed())).unwrap();
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
            }
        });
        let running = Arc::new(AtomicBool::new(true));
        let worker_running = Arc::clone(&running);
        let worker_feed = feed.clone();
        let path = std::env::temp_dir().join(format!(
            "einsteinbot-diagnostic-{mature}-{prepared}-{}-{}.sqlite",
            std::process::id(),
            now_unix_ms().unwrap()
        ));
        let log = Arc::new(Mutex::new(
            Recording::spawn(
                EventLog::create(
                    &path,
                    &CaptureMetadata {
                        started_at_unix_ms: 1,
                        process_id: 42,
                        host: "localhost".into(),
                        port: 3490,
                        client_name: "Einstein".into(),
                        protocol_version: 8,
                    },
                )
                .unwrap(),
            )
            .unwrap(),
        ));
        let worker_log = Arc::clone(&log);
        let client = std::thread::spawn(move || {
            let mut socket = TcpStream::connect(address).unwrap();
            let routes = prepared.then(|| RoutePool::spawn().unwrap());
            run_session(
                &mut socket,
                "Einstein",
                1,
                false,
                true,
                false,
                TargetingSettings::default(),
                &worker_running,
                Some(worker_log),
                &worker_feed,
                &Mutex::new(SessionTally::new("Einstein")),
                None,
                routes.as_ref(),
                None,
                &mut SessionStartup::default(),
            )
        });
        // The pending fit has not finished when the bot fires, well within the former
        // 300-500 ms map wait.
        let (shots, elapsed) = shots_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(shots, 2);
        assert!(
            elapsed < Duration::from_millis(300),
            "fired after {elapsed:?}"
        );
        release_tx.send(()).unwrap();
        running.store(false, Ordering::SeqCst);
        client.join().unwrap().unwrap();
        server.join().unwrap();
        drop(feed);
        fitter.join().unwrap();
        log.lock().unwrap().drain().unwrap();
        let db = rusqlite::Connection::open(&path).unwrap();
        let data: String = db.query_row(
            "SELECT data_json FROM diagnostics WHERE kind = 'target_decision' ORDER BY sequence LIMIT 1",
            [], |row| row.get(0),
        ).unwrap();
        let decision: serde_json::Value = serde_json::from_str(&data).unwrap();
        assert_eq!(decision["energy"], energy);
        if prepared {
            assert_eq!(decision["route_search"]["selection"], "prepared");
            assert_eq!(decision["route_search"]["ready_before_energy"], true);
            assert_eq!(decision["choice"]["predicted_victim"], 2);
        }
        assert_eq!(
            decision["map_submitted_watermark"],
            if mature { 2 } else { 1 }
        );
        assert_eq!(
            decision["map_processed_watermark"],
            if mature { 1 } else { 0 }
        );
        assert_eq!(decision["map_pending_paths"], 0);
        // The fake fit reports no update; the key is still recorded (null, not omitted).
        assert!(decision["map_update_report"].is_null());
        assert!(
            decision
                .as_object()
                .unwrap()
                .contains_key("map_update_report")
        );
        assert!(
            !decision
                .as_object()
                .unwrap()
                .keys()
                .any(|key| key.starts_with("map_wait"))
        );
        assert_eq!(decision["map_belief_version"].as_u64(), mature.then_some(1));
        assert_eq!(
            decision["map_belief"]["paths_fitted"].as_u64(),
            mature.then_some(192)
        );
        drop(db);
        drop(log);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn cancels_an_active_aim_when_the_victim_leaves() {
        assert_aim_invalidated_during_worker_search(false);
    }

    #[test]
    fn own_shot_begin_invalidates_a_search_on_the_earlier_energy() {
        assert_aim_invalidated_during_worker_search(true);
    }

    #[test]
    fn own_debris_cancels_firing_until_the_new_placement_and_energy_arrive() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let mut socket = TcpStream::connect(address).unwrap();
            let (feed, _) = LiveMap::spawn(false, Settings::default(), None);
            run_session(
                &mut socket,
                "Einstein",
                1,
                false,
                true,
                false,
                TargetingSettings::default(),
                &AtomicBool::new(true),
                None,
                &feed,
                &Mutex::new(SessionTally::new("Einstein")),
                None,
                None,
                None,
                &mut SessionStartup::default(),
            )
        });
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut reader = BufReader::new(socket.try_clone().unwrap());
        let mut line = String::new();
        socket.write_all(b"welcome> ").unwrap();
        reader.read_line(&mut line).unwrap();
        socket.write_all(b"> ").unwrap();
        for _ in 0..3 {
            line.clear();
            reader.read_line(&mut line).unwrap();
        }
        assert_eq!(line, "u\n");

        let energy = [
            8u32.to_ne_bytes().to_vec(),
            1u32.to_ne_bytes().to_vec(),
            8f64.to_ne_bytes().to_vec(),
        ]
        .concat();
        let debris = |angle: f64| {
            [
                5u32.to_ne_bytes().to_vec(),
                1u32.to_ne_bytes().to_vec(),
                angle.to_ne_bytes().to_vec(),
                3f64.to_ne_bytes().to_vec(),
            ]
            .concat()
        };
        let mut packet = Vec::new();
        for word in [
            1u32,
            1,
            3,
            1,
            100.0f32.to_bits(),
            100.0f32.to_bits(),
            3,
            2,
            200.0f32.to_bits(),
            100.0f32.to_bits(),
        ] {
            packet.extend(word.to_ne_bytes());
        }
        // The position is still in the unread suffix of our death burst.
        packet.extend(&energy);
        // Aim the debris away from the target so this fixture isolates the respawn guard.
        packet.extend(debris(90.125));
        socket.write_all(&packet).unwrap();
        line.clear();
        reader.read_line(&mut line).unwrap();
        assert_eq!(line, "u\n", "shot before the new placement");

        packet.clear();
        for angle in 1..10 {
            packet.extend(debris(f64::from(angle) + 90.125));
        }
        for word in [3u32, 1, 100.0f32.to_bits(), 80.0f32.to_bits()] {
            packet.extend(word.to_ne_bytes());
        }
        packet.extend(energy);
        socket.write_all(&packet).unwrap();
        line.clear();
        reader.read_line(&mut line).unwrap();
        assert!(line.starts_with("v "), "{line:?}");
        line.clear();
        reader.read_line(&mut line).unwrap();
        let angle: f64 = line.trim().parse().unwrap();
        assert!((-16.0..-8.0).contains(&angle), "{angle}");
        socket.shutdown(Shutdown::Both).unwrap();
        client.join().unwrap().unwrap();
    }

    fn assert_aim_invalidated_during_worker_search(own_launch: bool) {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let pool = Arc::new(
            rayon::ThreadPoolBuilder::new()
                .num_threads(1)
                .build()
                .unwrap(),
        );
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        pool.spawn(move || {
            started_tx.send(()).unwrap();
            let _ = release_rx.recv();
        });
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        let path = std::env::temp_dir().join(format!(
            "einsteinbot-aim-invalidation-{own_launch}-{}-{}.sqlite",
            std::process::id(),
            now_unix_ms().unwrap()
        ));
        let log = Arc::new(Mutex::new(
            Recording::spawn(
                EventLog::create(
                    &path,
                    &CaptureMetadata {
                        started_at_unix_ms: 1,
                        process_id: std::process::id(),
                        host: "localhost".into(),
                        port: address.port(),
                        client_name: "Einstein".into(),
                        protocol_version: PROTOCOL_VERSION,
                    },
                )
                .unwrap(),
            )
            .unwrap(),
        ));
        let worker_log = Arc::clone(&log);
        let tally = Arc::new(Mutex::new(SessionTally::new("Einstein")));
        let client_tally = Arc::clone(&tally);
        let client = std::thread::spawn(move || {
            let mut socket = TcpStream::connect(address).unwrap();
            let (feed, _) = LiveMap::spawn(false, Settings::default(), None);
            run_session(
                &mut socket,
                "Einstein",
                0,
                false,
                true,
                true,
                TargetingSettings::default(),
                &AtomicBool::new(true),
                Some(worker_log),
                &feed,
                &client_tally,
                Some(pool),
                None,
                None,
                &mut SessionStartup::default(),
            )
        });

        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut reader = BufReader::new(socket.try_clone().unwrap());
        let mut line = String::new();
        socket.write_all(b"welcome> ").unwrap();
        reader.read_line(&mut line).unwrap();
        socket.write_all(b"> ").unwrap();
        // Protocol negotiation has two lines, followed by the initial energy request.
        for _ in 0..3 {
            line.clear();
            reader.read_line(&mut line).unwrap();
        }
        assert_eq!(line, "u\n");
        let mut packet = Vec::new();
        for n in [
            1u32,
            1,
            3,
            1,
            100.0f32.to_bits(),
            100.0f32.to_bits(),
            3,
            2,
            200.0f32.to_bits(),
            100.0f32.to_bits(),
            8,
            1,
        ] {
            packet.extend(n.to_ne_bytes());
        }
        packet.extend(8.0f64.to_ne_bytes());
        socket.write_all(&packet).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while tally.lock().unwrap().activity != Activity::Aiming {
            assert!(Instant::now() < deadline, "targeting did not dispatch");
            std::thread::sleep(Duration::from_millis(5));
        }

        // Invalidate the decision, then send a telemetry marker that the test can observe
        // while the single targeting pool thread is still blocked. The firing controller then
        // searches again, which finds no shot: 1 energy left, or no opponent.
        packet.clear();
        if own_launch {
            packet.extend(5u32.to_ne_bytes());
            packet.extend(1u32.to_ne_bytes());
            packet.extend(130f64.to_ne_bytes());
            packet.extend(7f64.to_ne_bytes());
        } else {
            for n in [2u32, 2] {
                packet.extend(n.to_ne_bytes());
            }
        }
        for n in [6u32, 1] {
            packet.extend(n.to_ne_bytes());
        }
        packet.extend(172.0f64.to_ne_bytes());
        packet.extend(111.0f64.to_ne_bytes());
        for n in [
            2u32,
            100.0f32.to_bits(),
            100.0f32.to_bits(),
            190.0f32.to_bits(),
            100.0f32.to_bits(),
        ] {
            packet.extend(n.to_ne_bytes());
        }
        socket.write_all(&packet).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while tally.lock().unwrap().current_game().finished == 0 {
            assert!(
                Instant::now() < deadline,
                "receive loop stalled during aiming"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        release_tx.send(()).unwrap();

        line.clear();
        reader.read_line(&mut line).unwrap();
        assert_eq!(line, "u\n", "an invalidated aim sent a command");
        let db = rusqlite::Connection::open(&path).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let reason: String = loop {
            match db.query_row(
                "SELECT json_extract(data_json, '$.reason') FROM diagnostics
                 WHERE kind = 'target_discarded' ORDER BY sequence LIMIT 1",
                [],
                |row| row.get(0),
            ) {
                Ok(reason) => break reason,
                Err(rusqlite::Error::QueryReturnedNoRows) => {
                    assert!(Instant::now() < deadline, "the search was not discarded");
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("{error}"),
            }
        };
        socket.shutdown(Shutdown::Both).unwrap();
        client.join().unwrap().unwrap();
        drop(db);
        log.lock().unwrap().drain().unwrap();
        drop(log);
        std::fs::remove_file(path).unwrap();
        assert_eq!(reason, "cancelled");
    }

    #[test]
    fn shutdown_is_prompt_with_an_exhausted_byte_budget() {
        // Cancellation used to be checked only before socket reads: a buffered energy burst
        // kept firing and waiting for rate credit. Shots are now deferred instead of waiting;
        // exhaust the budget down to the hit reserve (512 - 96 bytes, 17 of them for setup and
        // the first energy request) before cancelling.
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;
        use std::sync::mpsc;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let running = Arc::new(AtomicBool::new(true));
        let worker_running = Arc::clone(&running);
        let (ready_tx, ready_rx) = mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            socket.write_all(b"welcome> ").unwrap();
            let mut reader = BufReader::new(socket.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            socket.write_all(b"> ").unwrap();
            line.clear();
            reader.read_line(&mut line).unwrap();
            line.clear();
            reader.read_line(&mut line).unwrap();
            let mut frames = Vec::new();
            for _ in 0..256 {
                frames.extend(8u32.to_ne_bytes());
                frames.extend(1u32.to_ne_bytes());
                frames.extend(8f64.to_ne_bytes());
            }
            socket.write_all(&frames).unwrap();
            let mut bytes = 0;
            while bytes < 380 {
                line.clear();
                let count = reader.read_line(&mut line).unwrap();
                assert!(count > 0);
                bytes += count;
            }
            ready_tx.send(()).unwrap();
            // Keep draining until cancellation closes the socket; do not force the client out.
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap() == 0 {
                    break;
                }
            }
        });
        let (done_tx, done_rx) = mpsc::channel();
        let client = std::thread::spawn(move || {
            let (feed, fitter) = LiveMap::spawn(false, Settings::default(), None);
            let mut socket = TcpStream::connect(address).unwrap();
            let result = run_session(
                &mut socket,
                "Einstein",
                0,
                true,
                false,
                false,
                TargetingSettings::default(),
                &worker_running,
                None,
                &feed,
                &Mutex::new(SessionTally::new("Einstein")),
                None,
                None,
                None,
                &mut SessionStartup::default(),
            );
            drop(fitter);
            done_tx
                .send(result.map_err(|error| error.to_string()))
                .unwrap();
        });
        ready_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        running.store(false, Ordering::SeqCst);
        assert!(
            done_rx
                .recv_timeout(Duration::from_millis(500))
                .unwrap()
                .is_ok()
        );
        client.join().unwrap();
        server.join().unwrap();
    }

    #[test]
    fn end_card_pauses_commands_and_a_new_map_starts_a_new_capture() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;
        use std::sync::mpsc;
        fn frame(words: &[[u8; 4]]) -> Vec<u8> {
            words.concat()
        }
        let u = |value: u32| value.to_ne_bytes();
        let f = |value: f32| value.to_ne_bytes();
        let position = move |id, x, y| frame(&[u(3), u(id), f(x), f(y)]);
        let energy = move || [u(8).to_vec(), u(1).to_vec(), 8f64.to_ne_bytes().to_vec()].concat();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let (lines_tx, lines_rx) = mpsc::channel::<String>();
        let (phase_tx, phase_rx) = mpsc::channel::<&str>();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.write_all(b"welcome> ").unwrap();
            let mut reader = BufReader::new(socket.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            socket.write_all(b"> ").unwrap();
            std::thread::spawn(move || {
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    if lines_tx.send(line).is_err() {
                        break;
                    }
                }
            });
            let mut frames = frame(&[u(1), u(1)]);
            frames.extend(position(1, 100.0, 100.0));
            frames.extend(position(2, 300.0, 300.0));
            for _ in 0..3 {
                // ShotFin of player 2 ending far from everyone.
                frames.extend(frame(&[u(6), u(2)]));
                frames.extend([0f64.to_ne_bytes(), 5f64.to_ne_bytes()].concat());
                frames.extend(frame(&[u(1), f(900.0), f(900.0)]));
            }
            for _ in 0..3 {
                frames.extend(frame(&[u(5), u(2)]));
                frames.extend([0f64.to_ne_bytes(), 5f64.to_ne_bytes()].concat());
            }
            socket.write_all(&frames).unwrap();
            // No shot finishes any more: the end card.
            let quiet = crate::map_change::BOARD_QUIET_MS as u64 + 400;
            std::thread::sleep(Duration::from_millis(quiet));
            phase_tx.send("end card").unwrap();
            socket.write_all(&energy()).unwrap();
            std::thread::sleep(Duration::from_millis(400));
            phase_tx.send("new map").unwrap();
            let mut burst = position(1, 500.0, 500.0);
            burst.extend(position(2, 700.0, 100.0));
            socket.write_all(&burst).unwrap();
            socket.write_all(&energy()).unwrap();
            std::thread::sleep(Duration::from_millis(600));
            socket
        });
        let path = std::env::temp_dir().join(format!(
            "einsteinbot-end-card-{}-{}.sqlite",
            std::process::id(),
            now_unix_ms().unwrap()
        ));
        let log = Arc::new(Mutex::new(
            Recording::spawn(
                EventLog::create_session(
                    &path,
                    &CaptureMetadata {
                        started_at_unix_ms: 1,
                        process_id: 42,
                        host: "localhost".into(),
                        port: 3490,
                        client_name: "Einstein".into(),
                        protocol_version: 8,
                    },
                )
                .unwrap(),
            )
            .unwrap(),
        ));
        let first_capture = log.lock().unwrap().capture_id();
        let running = Arc::new(AtomicBool::new(true));
        let worker_running = Arc::clone(&running);
        let worker_log = Arc::clone(&log);
        let client = std::thread::spawn(move || {
            let (feed, _) = LiveMap::spawn(false, Settings::default(), None);
            let mut socket = TcpStream::connect(address).unwrap();
            run_session(
                &mut socket,
                "Einstein",
                0,
                true,
                false,
                false,
                TargetingSettings::default(),
                &worker_running,
                Some(worker_log),
                &feed,
                &Mutex::new(SessionTally::new("Einstein")),
                None,
                None,
                None,
                &mut SessionStartup::default(),
            )
        });
        assert_eq!(
            phase_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            "end card"
        );
        assert_eq!(
            phase_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            "new map"
        );
        let _socket = server.join().unwrap();
        running.store(false, Ordering::SeqCst);
        client.join().unwrap().unwrap();
        let lines: Vec<String> = lines_rx.try_iter().collect();
        let commands: Vec<&str> = lines
            .iter()
            .map(|line| line.trim())
            .filter(|line| *line != "u" && !line.starts_with("b "))
            .collect();
        // One velocity + angle pair, sent after the new map's energy, none on the end card.
        assert_eq!(commands.len(), 2, "{lines:?}");
        assert!(commands[0].starts_with("v "));

        log.lock().unwrap().drain().unwrap();
        let db = rusqlite::Connection::open(&path).unwrap();
        let second_capture = log.lock().unwrap().capture_id();
        assert_ne!(second_capture, first_capture);
        let count = |capture: i64, kind: &str| -> i64 {
            db.query_row(
                "SELECT COUNT(*) FROM events WHERE capture_id = ?1 AND event_type = ?2",
                rusqlite::params![capture, kind],
                |row| row.get(0),
            )
            .unwrap()
        };
        assert_eq!(count(first_capture, "set_velocity"), 0);
        assert_eq!(count(second_capture, "set_velocity"), 1);
        assert_eq!(count(first_capture, "shot_fin"), 3);
        let board: String = db
            .query_row(
                "SELECT data_json FROM diagnostics WHERE capture_id = ?1 AND kind = 'board_mode'",
                [first_capture],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&board).unwrap()["active"],
            true
        );
        let metadata: String = db
            .query_row(
                "SELECT metadata_json FROM captures WHERE id = ?1",
                [second_capture],
                |row| row.get(0),
            )
            .unwrap();
        let metadata: serde_json::Value = serde_json::from_str(&metadata).unwrap();
        assert_eq!(
            metadata["map"]["boundary_source"],
            "all_players_repositioned"
        );
        assert_eq!(metadata["session"]["map_index"], 1);
        // The new capture starts with the new map's positions, not the old map's.
        let initial: Vec<String> = db
            .prepare(
                "SELECT event_json FROM events WHERE capture_id = ?1 AND event_type = 'player_position' ORDER BY sequence LIMIT 2",
            )
            .unwrap()
            .query_map([second_capture], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let initial: Vec<(f64, f64)> = initial
            .iter()
            .map(|text| {
                let event: serde_json::Value = serde_json::from_str(text).unwrap();
                (
                    event["event"]["x"].as_f64().unwrap(),
                    event["event"]["y"].as_f64().unwrap(),
                )
            })
            .collect();
        assert_eq!(initial, [(500.0, 500.0), (700.0, 100.0)]);
        drop(db);
        drop(log);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn text_before_the_first_binary_frame_is_skipped() {
        // Capture-free reproduction of a jolly run: a kill message broadcast while `b 8` was
        // in flight reached the binary parser ("unknown message type" from b"\r\nC ").
        let mut frame = 7u32.to_ne_bytes().to_vec();
        frame.extend([0; 8]);
        let text = b"\r\nC killed Anonymous\r\n> ";
        let chunk = [text.as_slice(), &frame].concat();
        assert_eq!(handshake_text_len(&chunk), text.len());
        assert_eq!(handshake_text_len(text), text.len());
        assert_eq!(handshake_text_len(&frame), 0);
    }

    #[test]
    fn reads_text_prompts_separately_before_binary_mode() {
        let mut stream = Cursor::new(b"welcome> > ".to_vec());

        assert_eq!(read_prompt(&mut stream).unwrap(), b"welcome> ");
        assert_eq!(read_prompt(&mut stream).unwrap(), b"> ");
    }

    #[test]
    fn only_canonical_bot_records_shared_world_events() {
        let world_event = ServerEvent::PlayerPosition {
            player_id: 9,
            x: 10.0,
            y: 20.0,
        };
        let own_event = ServerEvent::OwnEnergy {
            player_id: 3,
            energy: 4.0,
        };
        assert!(should_record_event(0, &world_event));
        assert!(!should_record_event(1, &world_event));
        assert!(should_record_event(1, &own_event));
    }

    #[test]
    fn a_dropped_server_connection_counts_as_a_stop_not_a_failure() {
        let boxed = |error: Box<dyn Error + Send + Sync>| connection_lost(error.as_ref());
        assert!(boxed(Box::new(io::Error::from(io::ErrorKind::BrokenPipe))));
        assert!(boxed(Box::new(io::Error::from(
            io::ErrorKind::ConnectionReset
        ))));
        assert!(!boxed(Box::new(io::Error::from(
            io::ErrorKind::PermissionDenied
        ))));
        assert!(!boxed("event log mutex poisoned".into()));
    }

    #[test]
    fn local_client_names_are_unique_for_parameter_variants() {
        let config = AppConfig {
            precompute_targets: Some(false),
            host: "127.0.0.1".to_owned(),
            port: 3490,
            name: "Einstein".to_owned(),
            record: false,
            dummy: false,
            targeting: true,
            oracle_map_for_policy: false,
            clients: 3,
            dummies: 2,
            db_path: "unused.sqlite".into(),
            planets: None,
            learn_planets: false,
            carry_planets: true,
            tui: false,
            targeting_settings: TargetingSettings::default(),
        };
        assert_eq!(
            session_names(&config),
            ["Einstein", "Curie", "Galilei", "Dummy1", "Dummy2"]
        );
    }
}

fn now_unix_ms() -> ClientResult<i64> {
    let millis = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    Ok(millis.try_into()?)
}
