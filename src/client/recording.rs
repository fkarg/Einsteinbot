use super::{ClientResult, report_closed_capture};
use crate::event_store::{EventLog, HistoryCursor};
use crate::protocol::RecordedEvent;
use std::io::{self, BufWriter, Write};
use std::sync::mpsc::{self, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const QUEUE_CAPACITY: usize = 4096;
const BATCH_SIZE: usize = 64;
const BATCH_WINDOW: Duration = Duration::from_millis(50);
type Record = Box<dyn FnOnce(&mut EventLog) -> ClientResult<()> + Send>;

enum Output {
    Record(Record),
    Barrier(Record),
}

pub(super) struct Console {
    lines: SyncSender<String>,
    worker: JoinHandle<()>,
}

impl Console {
    pub(super) fn spawn() -> io::Result<Self> {
        let (lines, pending) = mpsc::sync_channel(QUEUE_CAPACITY);
        let worker = thread::Builder::new()
            .name("session-console".into())
            .spawn(move || {
                while let Ok(first) = pending.recv() {
                    let mut out = BufWriter::new(io::stdout().lock());
                    for line in std::iter::once(first)
                        .chain(pending.try_iter())
                        .take(BATCH_SIZE)
                    {
                        if writeln!(out, "{line}").is_err() {
                            return;
                        }
                    }
                    if out.flush().is_err() {
                        return;
                    }
                }
            })?;
        Ok(Self { lines, worker })
    }

    pub(super) fn sender(&self) -> SyncSender<String> {
        self.lines.clone()
    }

    pub(super) fn finish(self) {
        drop(self.lines);
        let _ = self.worker.join();
    }
}

pub(super) fn print(lines: Option<&SyncSender<String>>, line: impl FnOnce() -> String) {
    if let Some(lines) = lines {
        // Detailed events stay in the capture. A stalled console must never pause play
        // or fill the SQLite queue.
        let _ = lines.try_send(line());
    }
}

/// The manager serializes admission and socket command submission. A separate
/// thread owns SQLite and never takes the manager lock.
pub(super) struct Recording {
    sender: Option<SyncSender<Output>>,
    worker: Option<JoinHandle<ClientResult<()>>>,
    capture: i64,
    pub(super) history: HistoryCursor,
}

impl Recording {
    pub(super) fn spawn(log: EventLog) -> ClientResult<Self> {
        Self::spawn_with_window(log, BATCH_WINDOW)
    }

    fn spawn_with_window(mut log: EventLog, batch_window: Duration) -> ClientResult<Self> {
        let capture = log.capture_id();
        let (sender, receiver) = mpsc::sync_channel(QUEUE_CAPACITY);
        let worker = thread::Builder::new()
            .name("capture-writer".into())
            .spawn(move || {
                let mut records = Vec::with_capacity(BATCH_SIZE);
                let mut next = None;
                while let Some(first) = next.take().or_else(|| receiver.recv().ok()) {
                    match first {
                        Output::Record(record) => records.push(record),
                        Output::Barrier(barrier) => {
                            barrier(&mut log)?;
                            continue;
                        }
                    }
                    // Coalesce arrivals before opening the transaction so an idle
                    // recorder doesn't write the same SQLite pages for each event.
                    let deadline = Instant::now() + batch_window;
                    while records.len() < BATCH_SIZE {
                        let Some(remaining) = deadline.checked_duration_since(Instant::now())
                        else {
                            break;
                        };
                        match receiver.recv_timeout(remaining) {
                            Ok(Output::Record(record)) => records.push(record),
                            Ok(output @ Output::Barrier(_)) => {
                                next = Some(output);
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                    log.write_batch(|log| {
                        for record in records.drain(..) {
                            record(log)?;
                        }
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
        Ok(Self {
            sender: Some(sender),
            worker: Some(worker),
            capture,
            history: HistoryCursor::default(),
        })
    }

    pub(super) fn capture_id(&self) -> i64 {
        self.capture
    }

    fn enqueue(&self, output: Output) -> ClientResult<()> {
        self.sender
            .as_ref()
            .ok_or("capture writer is closed")?
            .try_send(output)
            .map_err(|err| match err {
                mpsc::TrySendError::Full(_) => "capture writer queue is full",
                mpsc::TrySendError::Disconnected(_) => "capture writer stopped",
            })?;
        Ok(())
    }

    pub(super) fn record(
        &self,
        record: impl FnOnce(&mut EventLog) -> ClientResult<()> + Send + 'static,
    ) -> ClientResult<()> {
        self.enqueue(Output::Record(Box::new(record)))
    }

    pub(super) fn event(
        &self,
        now: i64,
        name: Option<&str>,
        event: RecordedEvent,
    ) -> ClientResult<()> {
        let name = name.map(str::to_owned);
        self.record(move |log| {
            log.append_for_bot(now, name.as_deref(), &event)?;
            Ok(())
        })
    }

    pub(super) fn diagnostic(
        &self,
        now: i64,
        name: &str,
        kind: &'static str,
        data: serde_json::Value,
    ) -> ClientResult<()> {
        let name = name.to_owned();
        self.record(move |log| {
            log.append_diagnostic(now, &name, kind, &data)?;
            Ok(())
        })
    }

    pub(super) fn next_map(
        &mut self,
        now: i64,
        source: &'static str,
        positions: Vec<(u32, f32, f32)>,
    ) -> ClientResult<i64> {
        let (reply, result) = mpsc::sync_channel(1);
        self.enqueue(Output::Barrier(Box::new(move |log| {
            let closed = log.start_next_map(now, source, &positions)?;
            let _ = reply.send(log.capture_id());
            report_closed_capture(&closed);
            crate::tui::note(format!("Recording map in capture {}", log.capture_id()));
            Ok(())
        })))?;
        self.capture = result.recv()?;
        self.history = HistoryCursor::default();
        Ok(self.capture)
    }

    /// Flush accepted records and report asynchronous I/O failures on normal shutdown.
    pub(super) fn finish(&mut self, now: i64) -> ClientResult<()> {
        let _ = self
            .sender
            .as_ref()
            .unwrap()
            .send(Output::Barrier(Box::new(move |log| {
                if let Some(closed) = log.finish(now)? {
                    report_closed_capture(&closed);
                }
                Ok(())
            })));
        self.drain()
    }

    pub(super) fn drain(&mut self) -> ClientResult<()> {
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            worker.join().map_err(|_| "capture writer panicked")??;
        }
        Ok(())
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let _ = self.drain();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event_store::CaptureMetadata;
    use rusqlite::Connection;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    #[test]
    fn spaced_records_share_the_pending_transaction() {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("einsteinbot-batch-{id}.sqlite"));
        let metadata = CaptureMetadata {
            started_at_unix_ms: 1,
            process_id: std::process::id(),
            host: "localhost".into(),
            port: 3490,
            client_name: "Curie".into(),
            protocol_version: 8,
        };
        let mut writer = Recording::spawn_with_window(
            EventLog::create(&path, &metadata).unwrap(),
            Duration::from_secs(2),
        )
        .unwrap();
        let (ready, idle) = mpsc::channel();
        writer
            .enqueue(Output::Barrier(Box::new(move |_| Ok(ready.send(())?))))
            .unwrap();
        idle.recv_timeout(Duration::from_secs(2)).unwrap();

        let (inserted, first) = mpsc::channel();
        writer
            .record(move |log| {
                log.append_diagnostic(2, "Curie", "probe", &serde_json::Value::Null)?;
                inserted.send(())?;
                Ok(())
            })
            .unwrap();
        // Let the idle writer pick up the first record before sending a second one.
        let _ = first.recv_timeout(Duration::from_millis(20));
        writer
            .record(|_| Err("second record failed".into()))
            .unwrap();
        assert_eq!(
            writer.drain().unwrap_err().to_string(),
            "second record failed"
        );

        let connection = Connection::open(&path).unwrap();
        let rows: i64 = connection
            .query_row("SELECT COUNT(*) FROM diagnostics", [], |row| row.get(0))
            .unwrap();
        drop(connection);
        std::fs::remove_file(path).unwrap();
        assert_eq!(rows, 0, "the failed batch must roll back its first record");
    }
}
