use super::{ClientResult, report_closed_capture};
use crate::event_store::{EventLog, HistoryCursor};
use crate::protocol::RecordedEvent;
use std::io::{self, BufWriter, Write};
use std::sync::mpsc::{self, SyncSender};
use std::thread::{self, JoinHandle};

const QUEUE_CAPACITY: usize = 4096;
const BATCH_SIZE: usize = 64;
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
    pub(super) fn spawn(mut log: EventLog) -> ClientResult<Self> {
        let capture = log.capture_id();
        let (sender, receiver) = mpsc::sync_channel(QUEUE_CAPACITY);
        let worker = thread::Builder::new()
            .name("capture-writer".into())
            .spawn(move || {
                let mut records = Vec::with_capacity(BATCH_SIZE);
                let mut next = None;
                while let Some(first) = next.take().or_else(|| receiver.recv().ok()) {
                    if let Output::Barrier(barrier) = first {
                        barrier(&mut log)?;
                        continue;
                    }
                    for output in std::iter::once(first)
                        .chain(receiver.try_iter())
                        .take(BATCH_SIZE)
                    {
                        match output {
                            Output::Record(record) => records.push(record),
                            Output::Barrier(_) => {
                                next = Some(output);
                                break;
                            }
                        }
                    }
                    if !records.is_empty() {
                        log.write_batch(|log| {
                            for record in records.drain(..) {
                                record(log)?;
                            }
                            Ok(())
                        })?;
                    }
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
