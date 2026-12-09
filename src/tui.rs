//! Live terminal view of a run (P22): per bot its energy, shots, hits and activity, the current
//! map's live estimate figures, and a few important events. It runs on its own thread and only
//! reads small snapshots under the locks the sessions and the live map already hold (the shot
//! tallies, `LiveMap::try_status`); it never calls the estimator or simulates.
//!
//! While the view is up the terminal is in raw mode on the alternate screen, and the process's
//! stdout and stderr (fd 1 and 2) point to a log file, so the existing plain logging cannot
//! corrupt the screen. `restore` undoes both; it is idempotent and runs on every exit path (the
//! first stop request, a second Ctrl+C, a panic, dropping `Tui`), always before the stop-time
//! statistics are printed. In raw mode Ctrl+C is a key, not a signal: the view routes it to the
//! same interrupt handler as the signal.
use crate::game_stats::{Activity, SessionTally, ShotTally};
use crate::live_map::{LiveMap, MapStatus};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::crossterm::{cursor, execute, terminal};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Redraw period (4 Hz); also the longest a stop request waits for the view to go away.
const REFRESH: Duration = Duration::from_millis(250);
/// Events kept for the log area.
const LOG_LINES: usize = 5;
/// Size at which the run log is rotated (checked at start and on every redraw): it becomes
/// `<log>.1`, replacing the previous one, and a new log is started. At most twice this is kept.
const LOG_CAP: u64 = 32 << 20;

/// The original stdout and stderr while the view is up (`None` otherwise).
static SAVED: Mutex<Option<Saved>> = Mutex::new(None);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static LOG: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

struct Saved {
    out: RawFd,
    err: RawFd,
}

fn saved() -> MutexGuard<'static, Option<Saved>> {
    SAVED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// An important event (map change, end card, connection loss): logged as before, and shown in
/// the view's log area while it is up.
pub fn note(message: impl std::fmt::Display) {
    let line = message.to_string();
    eprintln!("{line}");
    if ACTIVE.load(Ordering::Relaxed)
        && let Ok(mut log) = LOG.try_lock()
    {
        if log.len() == LOG_LINES {
            log.pop_front();
        }
        log.push_back(line);
    }
}

/// Leave the view: back to the normal screen and cooked mode, stdout and stderr to their
/// original targets. Does nothing when the view is not up.
pub fn restore() {
    let mut saved = saved();
    let Some(Saved { out, err }) = saved.take() else {
        return;
    };
    ACTIVE.store(false, Ordering::Relaxed);
    let _ = io::stdout().flush();
    let _ = io::stderr().flush();
    // SAFETY: `out` and `err` are descriptors this module duplicated and still owns.
    unsafe {
        libc::dup2(out, libc::STDOUT_FILENO);
        libc::dup2(err, libc::STDERR_FILENO);
        libc::close(out);
        libc::close(err);
    }
    let _ = execute!(io::stdout(), terminal::LeaveAlternateScreen, cursor::Show);
    let _ = terminal::disable_raw_mode();
}

/// What the view reads; all of it is shared with the sessions and the live map.
pub struct Sources {
    pub tallies: Vec<Arc<Mutex<SessionTally>>>,
    /// The live map, when the run fits one.
    pub map: Option<LiveMap>,
    /// Stop requests so far (Ctrl+C presses and lost connections); the view ends at the first.
    pub stops: Arc<AtomicUsize>,
    /// The Ctrl+C handler, called for a Ctrl+C key after the terminal is restored.
    pub interrupt: Arc<dyn Fn() + Send + Sync>,
}

/// The running view; dropping it ends the view and restores the terminal.
pub struct Tui {
    quit: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Tui {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        restore();
    }
}

/// The rotated run log: `<log>.1`.
fn rotated(log_path: &Path) -> PathBuf {
    let mut name = log_path.as_os_str().to_owned();
    name.push(".1");
    PathBuf::from(name)
}

/// If the log at `log_path` has reached `cap` bytes, move it to `<log>.1` (replacing an older
/// one) and return a new, empty log there; `None` while it is below the cap.
fn rotate_if_full(log_path: &Path, cap: u64) -> io::Result<Option<File>> {
    if std::fs::metadata(log_path).map_or(0, |m| m.len()) < cap {
        return Ok(None);
    }
    std::fs::rename(log_path, rotated(log_path))?;
    match File::options().create(true).append(true).open(log_path) {
        Ok(log) => Ok(Some(log)),
        Err(error) => {
            // Put the log back, so the next check sees it full again instead of growing `.1`.
            let _ = std::fs::rename(rotated(log_path), log_path);
            Err(error)
        }
    }
}

/// Point stdout and stderr at `log`.
fn redirect(log: &File) {
    let _ = io::stdout().flush();
    let _ = io::stderr().flush();
    // SAFETY: `log` is an open file; fd 1 and 2 refer to it until the next `redirect` or
    // `restore`.
    unsafe {
        libc::dup2(log.as_raw_fd(), libc::STDOUT_FILENO);
        libc::dup2(log.as_raw_fd(), libc::STDERR_FILENO);
    }
}

/// Start the view, sending stdout and stderr to `log_path` (appended; rotated at `LOG_CAP`)
/// meanwhile.
pub fn start(sources: Sources, log_path: &Path) -> io::Result<Tui> {
    let log = match rotate_if_full(log_path, LOG_CAP) {
        Ok(Some(log)) => log,
        // Not full, or it cannot be rotated: append to it as it is.
        Ok(None) | Err(_) => File::options().create(true).append(true).open(log_path)?,
    };
    let _ = io::stdout().flush();
    let _ = io::stderr().flush();
    // SAFETY: duplicating the process's own standard descriptors; each result is checked.
    let (out, err, screen) = unsafe {
        let out = libc::dup(libc::STDOUT_FILENO);
        let err = libc::dup(libc::STDERR_FILENO);
        let screen = libc::dup(libc::STDOUT_FILENO);
        if out < 0 || err < 0 || screen < 0 {
            return Err(io::Error::last_os_error());
        }
        (out, err, File::from_raw_fd(screen))
    };
    let mut screen = BufWriter::new(screen);
    {
        *saved() = Some(Saved { out, err });
        ACTIVE.store(true, Ordering::Relaxed);
    }
    if let Err(error) = terminal::enable_raw_mode() {
        restore();
        return Err(error);
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore();
        previous(info);
    }));
    let entered = execute!(screen, terminal::EnterAlternateScreen, cursor::Hide);
    redirect(&log);
    drop(log);
    let log_path = log_path.to_owned();
    let mut terminal = match entered.and_then(|()| Terminal::new(CrosstermBackend::new(screen))) {
        Ok(terminal) => terminal,
        Err(error) => {
            restore();
            return Err(error);
        }
    };
    let started = Instant::now();
    let quit = Arc::new(AtomicBool::new(false));
    let thread_quit = Arc::clone(&quit);
    let thread = std::thread::Builder::new()
        .name("tui".to_owned())
        .spawn(move || {
            let mut view = View::for_sources(&sources);
            while !thread_quit.load(Ordering::SeqCst) && sources.stops.load(Ordering::SeqCst) == 0 {
                {
                    // Draw only while the view is up, so no frame lands on the restored screen.
                    let up = saved();
                    if up.is_none() {
                        break;
                    }
                    // Under the lock, so a rotation never redirects a restored stdout.
                    if let Ok(Some(log)) = rotate_if_full(&log_path, LOG_CAP) {
                        redirect(&log);
                    }
                    view.refresh(&sources, started.elapsed());
                    let log: Vec<String> = LOG
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .iter()
                        .cloned()
                        .collect();
                    if terminal.draw(|frame| draw(frame, &view, &log)).is_err() {
                        break;
                    }
                }
                match event::poll(REFRESH) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(_) => break,
                }
                if is_ctrl_c(event::read()) {
                    restore();
                    (sources.interrupt)();
                    // Presses read along with this one, before the restore made Ctrl+C a
                    // signal again, count too.
                    while let Ok(true) = event::poll(Duration::ZERO) {
                        if is_ctrl_c(event::read()) {
                            (sources.interrupt)();
                        }
                    }
                }
            }
            restore();
            let wall = started.elapsed().as_secs_f64();
            let cpu = thread_cpu_seconds();
            eprintln!(
                "Live view: thread CPU {cpu:.2} s over {wall:.0} s ({:.2}% of a core)",
                100.0 * cpu / wall.max(1e-9)
            );
        })
        .inspect_err(|_| restore())?;
    Ok(Tui {
        quit,
        thread: Some(thread),
    })
}

fn is_ctrl_c(event: io::Result<Event>) -> bool {
    matches!(event, Ok(Event::Key(key)) if key.kind == KeyEventKind::Press
        && key.modifiers.contains(KeyModifiers::CONTROL)
        && key.code == KeyCode::Char('c'))
}

/// CPU time of the calling thread.
fn thread_cpu_seconds() -> f64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` is a valid out pointer.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
    time.tv_sec as f64 + time.tv_nsec as f64 * 1e-9
}

fn draw(frame: &mut ratatui::Frame, view: &View, log: &[String]) {
    let area = frame.area();
    let status = status_lines(view, usize::from(area.height.saturating_sub(2)));
    let status_height = (status.len() as u16 + 2).min(area.height);
    frame.render_widget(
        Paragraph::new(status).block(Block::bordered().title(" Einsteinbot  (Ctrl+C: stop) ")),
        Rect::new(area.x, area.y, area.width, status_height),
    );

    let shown = log
        .len()
        .min(LOG_LINES)
        .min(usize::from(area.height.saturating_sub(status_height + 2)));
    if shown > 0 {
        let tail: Vec<Line> = log[log.len() - shown..]
            .iter()
            .map(|line| Line::from(line.as_str()))
            .collect();
        frame.render_widget(
            Paragraph::new(tail).block(Block::bordered().title(" Recent events ")),
            Rect::new(area.x, area.y + status_height, area.width, shown as u16 + 2),
        );
    }
}

#[derive(Default)]
struct BotView {
    name: String,
    energy: Option<f64>,
    tally: ShotTally,
    activity: Activity,
}

/// Everything one frame shows except the log. Retain the last samples when
/// a gameplay lock is busy so the display never waits for fresh values.
#[derive(Default)]
struct View {
    run_elapsed: Duration,
    bots: Vec<Option<BotView>>,
    map_enabled: bool,
    map: Option<MapStatus>,
    cached: bool,
}

impl View {
    fn for_sources(sources: &Sources) -> Self {
        Self {
            bots: (0..sources.tallies.len()).map(|_| None).collect(),
            map_enabled: sources.map.is_some(),
            ..Self::default()
        }
    }

    fn refresh(&mut self, sources: &Sources, run_elapsed: Duration) {
        self.run_elapsed = run_elapsed;
        self.cached = false;
        for (sample, tally) in self.bots.iter_mut().zip(&sources.tallies) {
            if let Ok(tally) = tally.try_lock() {
                let bot = sample.get_or_insert_with(|| BotView {
                    name: tally.name.clone(),
                    ..BotView::default()
                });
                bot.energy = tally.energy;
                bot.tally = tally.current_game();
                bot.activity = tally.activity;
            } else if sample.is_some() {
                self.cached = true;
            }
        }
        if let Some(status) = sources.map.as_ref().and_then(LiveMap::try_status) {
            self.map = Some(status);
        } else if self.map.is_some() {
            self.cached = true;
        }
    }
}

fn clock(duration: Duration) -> String {
    let seconds = duration.as_secs();
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn milliseconds(value: Option<f64>) -> String {
    value.map_or_else(|| "-".to_owned(), |ms| format!("{ms:.0} ms"))
}

fn status_lines(view: &View, available_rows: usize) -> Vec<Line<'static>> {
    let heading = Style::new().fg(Color::Cyan);
    let warning = Style::new().fg(Color::Yellow);
    let cached = if view.cached {
        "   cached readings"
    } else {
        ""
    };
    let mut lines = vec![Line::styled(
        format!("Run {}{cached}", clock(view.run_elapsed)),
        heading,
    )];

    if let Some(map) = &view.map {
        let elapsed = map
            .started
            .map_or_else(|| "-".to_owned(), |start| clock(start.elapsed()));
        let mut map_header = format!("Map {}   elapsed {elapsed}", map.epoch);
        if let Some(capture) = map.capture {
            let _ = write!(map_header, "   capture #{capture}");
        }
        if map.belief_version > 0 {
            let _ = write!(map_header, "   belief v{}", map.belief_version);
        }
        lines.push(Line::styled(map_header, heading));

        if let Some(estimate) = &map.estimate {
            let mut planets = format!("  Planets {}", estimate.planets);
            if let Some(disclosed) = map.disclosed {
                let _ = write!(planets, " ({disclosed} disclosed)");
            }
            let _ = write!(
                planets,
                "   estimated unseen {:.1}   total {:.1}",
                estimate.unseen, estimate.expected_total
            );
            if let Some(learned) = estimate.learned {
                let _ = write!(planets, "   learned {learned}");
            }
            lines.push(Line::from(planets));

            if let Some(cap) = estimate.limited_count_cap {
                lines.push(Line::styled(
                    format!("  COUNT LIMITED (cap {cap}: more planets?)"),
                    warning,
                ));
            }
            let search = match (estimate.pending, estimate.limit) {
                (true, _) => "pending",
                (false, Some(_)) => "idle",
                (false, None) => "settled",
            };
            let limit = estimate
                .limit
                .map_or_else(String::new, |limit| format!(" ({limit:?})"));
            let progress = format!(
                "  Paths {} seen, {} searched   search {search}{limit}",
                estimate.paths, estimate.searched
            );
            lines.push(Line::styled(
                progress,
                if estimate.pending {
                    warning
                } else {
                    Style::new()
                },
            ));
        } else {
            let mut line = "  Waiting for first estimate".to_owned();
            if let Some(disclosed) = map.disclosed {
                let _ = write!(line, "   planets {disclosed} disclosed");
            }
            lines.push(Line::from(line));
        }
        let lag = (map.lag.paths > 0).then(|| {
            format!(
                "{:.0} ms last / {:.0} ms max",
                map.lag.last_ms, map.lag.max_ms
            )
        });
        lines.push(Line::from(format!(
            "  Queue {} paths, {} events   publish lag {}",
            map.pending_paths,
            map.pending_events,
            lag.as_deref().unwrap_or("-")
        )));
        if let Some(update) = map.update {
            let mut line = format!(
                "  Last publish   {} evals   local refit {}   polish {}",
                update.evaluations,
                milliseconds(update.warm_refit_ms),
                milliseconds(update.polish_ms)
            );
            let style = if update.ceilings_exceeded > 0 {
                let _ = write!(line, "   {} over time cap", update.ceilings_exceeded);
                warning
            } else {
                Style::new()
            };
            lines.push(Line::styled(line, style));
        }
    } else {
        lines.push(Line::from(if view.map_enabled {
            "Map   waiting for status"
        } else {
            "Map   no live estimator (targeting off, dummy or oracle map)"
        }));
    }

    // On short terminals, keep the bot rows ahead of the optional map details.
    let bots = view.bots.iter().flatten();
    let map_rows = available_rows
        .saturating_sub(bots.clone().count() + 2)
        .max(1);
    lines.truncate(1 + map_rows);
    lines.push(Line::styled(
        format!(
            "{:<15} {:>7} {:>6} {:>5}  {:<18} {:>8} {:>8}",
            "Bot", "Energy", "Fired", "Hits", "State", "Fin Hit%", "Spent"
        ),
        heading,
    ));
    for bot in bots {
        let game = &bot.tally;
        let hit_rate = if game.finished == 0 {
            "-".to_owned()
        } else {
            format!(
                "{:.0}%",
                100.0 * f64::from(game.hits) / f64::from(game.finished)
            )
        };
        let activity_style = match bot.activity {
            Activity::Aiming => heading,
            Activity::BoardMode | Activity::Connecting => warning,
            Activity::Stopped => Style::new().fg(Color::DarkGray),
            Activity::WaitingEnergy => Style::new(),
        };
        lines.push(Line::from(vec![
            Span::raw(format!(
                "{:<15} {:>7} {:>6} {:>5}  ",
                bot.name,
                bot.energy
                    .map_or_else(|| "-".to_owned(), |e| format!("{e:.1}")),
                game.shots,
                game.hits
            )),
            Span::styled(format!("{:<18}", bot.activity.as_str()), activity_style),
            Span::raw(format!(" {hit_rate:>8} {:>8.1}", game.energy)),
        ]));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game_stats::Lag;
    use ratatui::backend::TestBackend;

    #[test]
    fn the_dashboard_keeps_the_events_area_to_five_recent_messages() {
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let events: Vec<String> = (0..12).map(|i| format!("test event {i:02}")).collect();
        terminal
            .draw(|frame| draw(frame, &View::default(), &events))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let text = buffer
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(text.contains("test event 07"));
        assert!(text.contains("test event 11"));
        assert!(!text.contains("test event 06"));
    }

    #[test]
    fn a_full_run_log_is_rotated_into_one_older_file() {
        let dir = std::env::temp_dir().join(format!("einsteinbot-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("run.log");
        let read = |path: &Path| std::fs::read_to_string(path).unwrap();
        std::fs::write(&log, "first").unwrap();
        assert!(rotate_if_full(&log, 6).unwrap().is_none());
        assert_eq!(read(&log), "first");
        std::fs::write(&log, "second").unwrap();
        let mut fresh = rotate_if_full(&log, 6).unwrap().expect("at the cap");
        fresh.write_all(b"third").unwrap();
        assert_eq!(
            (read(&log), read(&rotated(&log))),
            ("third".into(), "second".into())
        );
        std::fs::write(&log, "fourth").unwrap();
        rotate_if_full(&log, 6).unwrap().expect("at the cap");
        assert_eq!(
            (read(&log), read(&rotated(&log))),
            ("".into(), "fourth".into())
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn status_lines_show_map_figures_and_per_bot_counters() {
        let view = View {
            run_elapsed: Duration::from_secs(75),
            bots: vec![
                Some(BotView {
                    name: "Einstein".to_owned(),
                    energy: Some(12.34),
                    tally: ShotTally {
                        shots: 8,
                        finished: 5,
                        hits: 2,
                        energy: 47.0,
                    },
                    activity: Activity::Aiming,
                }),
                Some(BotView {
                    name: "Curie".to_owned(),
                    activity: Activity::BoardMode,
                    ..BotView::default()
                }),
            ],
            map: Some(MapStatus {
                epoch: 3,
                capture: Some(280),
                belief_version: 15,
                disclosed: Some(24),
                estimate: Some(crate::live_map::EstimateStatus {
                    paths: 20,
                    searched: 17,
                    planets: 12,
                    expected_total: 24.0,
                    unseen: 12.0,
                    learned: Some(24),
                    pending: true,
                    limit: Some(crate::estimator::SearchLimit::TimeBudget),
                    limited_count_cap: Some(12),
                }),
                update: Some(crate::live_map::UpdateStatus {
                    evaluations: 220,
                    warm_refit_ms: Some(11.0),
                    polish_ms: None,
                    ceilings_exceeded: 1,
                }),
                pending_paths: 2,
                pending_events: 7,
                lag: Lag {
                    paths: 5,
                    last_ms: 120.4,
                    max_ms: 900.0,
                },
                ..MapStatus::default()
            }),
            ..View::default()
        };
        let styled = status_lines(&view, usize::MAX);
        let lines: Vec<String> = styled.iter().map(Line::to_string).collect();
        assert_eq!(lines[0], "Run 1:15");
        assert_eq!(lines[1], "Map 3   elapsed -   capture #280   belief v15");
        assert_eq!(
            lines[2],
            "  Planets 12 (24 disclosed)   estimated unseen 12.0   total 24.0   learned 24"
        );
        assert_eq!(lines[3], "  COUNT LIMITED (cap 12: more planets?)");
        assert_eq!(styled[3].style.fg, Some(Color::Yellow));
        assert_eq!(
            lines[4],
            "  Paths 20 seen, 17 searched   search pending (TimeBudget)"
        );
        assert_eq!(
            lines[5],
            "  Queue 2 paths, 7 events   publish lag 120 ms last / 900 ms max"
        );
        assert_eq!(
            lines[6],
            "  Last publish   220 evals   local refit 11 ms   polish -   1 over time cap"
        );
        let counters = |index: usize| lines[index].split_whitespace().collect::<Vec<_>>();
        assert_eq!(
            counters(8),
            ["Einstein", "12.3", "8", "2", "aiming", "40%", "47.0"]
        );
        assert_eq!(
            counters(9),
            ["Curie", "-", "0", "0", "board", "mode", "-", "0.0"]
        );

        let short = status_lines(&view, 7);
        assert_eq!(short.len(), 7);
        assert!(short[6].to_string().starts_with("Curie"));
        assert!(
            !short
                .iter()
                .any(|line| line.to_string().contains("Last publish"))
        );
    }

    #[test]
    fn refreshing_while_a_tally_is_busy_keeps_the_last_reading() {
        let tally = Arc::new(Mutex::new(SessionTally::new("Curie")));
        tally.lock().unwrap().energy = Some(12.0);
        let sources = Sources {
            tallies: vec![Arc::clone(&tally)],
            map: None,
            stops: Arc::new(AtomicUsize::new(0)),
            interrupt: Arc::new(|| {}),
        };
        let mut view = View::for_sources(&sources);
        view.refresh(&sources, Duration::ZERO);

        let mut locked = tally.lock().unwrap();
        locked.energy = Some(18.0);
        std::thread::scope(|scope| {
            let (done, completion) = std::sync::mpsc::channel();
            let view = &mut view;
            scope.spawn(move || {
                view.refresh(&sources, Duration::from_millis(250));
                assert_eq!(view.bots[0].as_ref().unwrap().energy, Some(12.0));
                assert!(view.cached);
                done.send(()).unwrap();
            });
            let result = completion.recv_timeout(Duration::from_secs(2));
            drop(locked);
            result.expect("the display must finish a refresh while the tally is locked");
        });
    }

    #[test]
    fn status_lines_without_live_map_say_so() {
        assert_eq!(
            status_lines(&View::default(), usize::MAX)[1].to_string(),
            "Map   no live estimator (targeting off, dummy or oracle map)"
        );
    }
}
