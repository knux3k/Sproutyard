//! Crash-safe file replacements off the frame (decision 0708).
//!
//! [`write_replacing`](crate::write_replacing) flushes the new file to disk before it renames
//! it, which can take tens of milliseconds on a desktop disk: too long for one frame of a
//! save. [`write_replacing_later`] does the same write, either at once on the caller's thread
//! or on one background writer thread:
//!
//! - **Inline (the default).** The write happens inside the call, so headless runs, tests and
//!   agent sessions read what a tick wrote on that tick, as before.
//! - **In the background**, after [`set_background_writes`]`(true)`: the call queues the bytes
//!   and returns. One writer thread does the writes in the order they were queued, so two
//!   writes of one file land in order. A windowed run turns this on and calls [`flush_writes`]
//!   before it returns, so a save made by the frame that closes the window is on disk before
//!   the process ends.
//!
//! [`write_made_later`] also moves the making of the bytes off the frame (decision 0712): the
//! caller hands over a function that produces them, such as one that turns a snapshot into
//! text, and it runs where the write runs. A failure or panic in it fails that write only.
//!
//! [`write_result`] answers once a write has finished (and forgets it). Unread results are
//! bounded: only the newest [`KEPT_RESULTS`] are kept.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};

/// Finished results kept for [`write_result`]; older unread ones are dropped.
pub const KEPT_RESULTS: usize = 64;

/// Names one queued write, to ask for its result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WriteTicket(u64);

/// Makes a write's bytes, where the write runs.
type Make = Box<dyn FnOnce() -> Result<Vec<u8>, String> + Send>;

enum Bytes {
    Ready(Vec<u8>),
    Made(Make),
}

struct Job {
    ticket: u64,
    target: PathBuf,
    bytes: Bytes,
    backup: Option<PathBuf>,
}

#[derive(Default)]
struct State {
    background: bool,
    next: u64,
    /// Queued and not yet finished.
    pending: u64,
    done: VecDeque<(u64, Result<u64, String>)>,
    sender: Option<Sender<Job>>,
}

struct Shared {
    state: Mutex<State>,
    finished: Condvar,
}

fn shared() -> &'static Shared {
    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED.get_or_init(|| Shared {
        state: Mutex::new(State::default()),
        finished: Condvar::new(),
    })
}

fn lock() -> MutexGuard<'static, State> {
    // A writer that panicked holding the lock leaves plain data; carry on with it.
    shared().state.lock().unwrap_or_else(|e| e.into_inner())
}

/// Turns background writes on or off for this process. Turning them off waits for the queued
/// writes first.
pub fn set_background_writes(on: bool) {
    if !on {
        flush_writes();
    }
    lock().background = on;
}

/// Whether [`write_replacing_later`] currently queues writes instead of doing them inline.
pub fn background_writes() -> bool {
    lock().background
}

/// Replaces `target` with `bytes` crash-safely, as [`crate::write_replacing`] does, keeping
/// the previous file at `backup` when given: at once, or queued on the writer thread when
/// background writes are on (see the module notes).
pub fn write_replacing_later(target: &Path, bytes: Vec<u8>, backup: Option<&Path>) -> WriteTicket {
    queue(target, Bytes::Ready(bytes), backup)
}

/// As [`write_replacing_later`], with bytes that `make` produces where the write runs: on the
/// writer thread when background writes are on, otherwise inside this call. An `Err` from
/// `make`, or a panic in it, is that write's error and leaves `target` as it was.
pub fn write_made_later(
    target: &Path,
    backup: Option<&Path>,
    make: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static,
) -> WriteTicket {
    queue(target, Bytes::Made(Box::new(make)), backup)
}

fn queue(target: &Path, bytes: Bytes, backup: Option<&Path>) -> WriteTicket {
    let mut state = lock();
    let ticket = state.next;
    state.next += 1;
    let job = Job {
        ticket,
        target: target.to_path_buf(),
        bytes,
        backup: backup.map(Path::to_path_buf),
    };
    if !state.background {
        drop(state);
        finish(job);
        return WriteTicket(ticket);
    }
    let sender = match &state.sender {
        Some(s) => s.clone(),
        None => match start_writer() {
            Some(s) => {
                state.sender = Some(s.clone());
                s
            }
            None => {
                // No thread to be had: write inline rather than lose the save.
                drop(state);
                finish(job);
                return WriteTicket(ticket);
            }
        },
    };
    state.pending += 1;
    drop(state);
    if let Err(back) = sender.send(job) {
        // The writer is gone (it panicked): write inline.
        let mut state = lock();
        state.pending = state.pending.saturating_sub(1);
        state.sender = None;
        drop(state);
        finish(back.0);
    }
    WriteTicket(ticket)
}

/// The result of a finished write (the bytes written, or the error), once; `None` while it is
/// still queued, or when it was already read or dropped as too old.
pub fn write_result(ticket: WriteTicket) -> Option<Result<u64, String>> {
    let mut state = lock();
    let at = state.done.iter().position(|(t, _)| *t == ticket.0)?;
    state.done.remove(at).map(|(_, r)| r)
}

/// Waits until every queued write has finished.
pub fn flush_writes() {
    let s = shared();
    let mut state = lock();
    while state.pending > 0 {
        state = s.finished.wait(state).unwrap_or_else(|e| e.into_inner());
    }
}

fn start_writer() -> Option<Sender<Job>> {
    let (tx, rx) = channel::<Job>();
    std::thread::Builder::new()
        .name("sproutyard-writes".into())
        .spawn(move || {
            for job in rx {
                finish(job);
                let mut state = lock();
                state.pending = state.pending.saturating_sub(1);
                drop(state);
                shared().finished.notify_all();
            }
        })
        .ok()?;
    Some(tx)
}

/// Does one write and keeps its result.
fn finish(job: Job) {
    let bytes = match job.bytes {
        Bytes::Ready(b) => Ok(b),
        Bytes::Made(make) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(make))
            .unwrap_or_else(|_| Err("making the bytes panicked".to_string())),
    };
    let result = bytes.and_then(|b| {
        crate::write_replacing(&job.target, &b, job.backup.as_deref()).map_err(|e| e.to_string())
    });
    let result = result.map_err(|e| format!("{}: {e}", job.target.display()));
    let mut state = lock();
    state.done.push_back((job.ticket, result));
    while state.done.len() > KEPT_RESULTS {
        state.done.pop_front();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // One test, because background writes are process-wide.
    #[test]
    fn writes_land_inline_or_after_a_flush_in_order() -> std::io::Result<()> {
        let dir = crate::temp_dir("later")?;
        let file = dir.path().join("slot.json");
        let backup = dir.path().join("slot.json.bak");

        let t = write_replacing_later(&file, b"one".to_vec(), Some(&backup));
        assert_eq!(
            std::fs::read(&file)?,
            b"one",
            "inline: on disk when the call returns"
        );
        assert_eq!(write_result(t), Some(Ok(3)));
        assert_eq!(write_result(t), None, "read once");

        set_background_writes(true);
        assert!(background_writes());
        let tickets: Vec<_> = (0..20)
            .map(|i| write_replacing_later(&file, format!("v{i}").into_bytes(), Some(&backup)))
            .collect();
        flush_writes();
        assert_eq!(std::fs::read(&file)?, b"v19", "queued writes land in order");
        assert_eq!(std::fs::read(&backup)?, b"v18");
        for t in tickets {
            assert!(matches!(write_result(t), Some(Ok(_))));
        }

        let made = write_made_later(&file, Some(&backup), || Ok(b"made".to_vec()));
        let refused = write_made_later(&file, None, || Err("no snapshot".to_string()));
        let panicked = write_made_later(&file, None, || panic!("test panic"));
        flush_writes();
        assert_eq!(std::fs::read(&file)?, b"made", "made on the writer thread");
        assert_eq!(write_result(made), Some(Ok(4)));
        assert!(matches!(write_result(refused), Some(Err(e)) if e.contains("no snapshot")));
        assert!(matches!(write_result(panicked), Some(Err(e)) if e.contains("panicked")));
        let after = write_replacing_later(&file, b"after".to_vec(), None);
        flush_writes();
        assert_eq!(write_result(after), Some(Ok(5)), "the writer outlives a panic");

        let bad = dir.path().join("missing-folder").join("x.json");
        let t = write_replacing_later(&bad, b"x".to_vec(), None);
        set_background_writes(false);
        assert!(!background_writes());
        assert!(matches!(write_result(t), Some(Err(e)) if e.contains("x.json")));
        let inline = write_made_later(&file, None, || Ok(b"inline".to_vec()));
        assert_eq!(std::fs::read(&file)?, b"inline", "inline: made inside the call");
        assert_eq!(write_result(inline), Some(Ok(6)));
        Ok(())
    }
}
