//! Writes files on a thread of its own, so that the game thread never waits for a disk to flush
//! (2 to 5 ms a file on Windows, more on a busy or slow disk).
//!
//! Ownership: [`Writer`] and its thread share one [`Shared`] through an `Arc` (a counted
//! pointer, freed by whichever side lets go last); everything in it sits behind one mutex, which
//! the thread never holds during a write. In C terms: a mutex, a condition variable and a list
//! of (path, malloc'd buffer) that one thread fills and the other empties.
//!
//! Jobs run in the order they came. A newer job for a file replaces the one still waiting, so a
//! game that saves faster than the disk writes costs one buffer per file. [`Writer::pending`]
//! answers for files not written yet, so reads see what was written last. Dropping the writer
//! finishes every job first.

use crate::offline::write_atomic;
use crate::{PlatformError, Result};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::SystemTime;

/// Bytes that may wait before a write waits for the disk after all: memory stays bounded when
/// the disk stands still.
const MAX_WAITING: usize = 64 << 20;

/// A file as it will be: `data` is `None` for one to delete.
#[derive(Clone)]
pub(crate) struct Pending {
    path: PathBuf,
    pub data: Option<Arc<[u8]>>,
    /// When the game asked for it.
    pub at: SystemTime,
}

impl Pending {
    fn len(&self) -> usize {
        self.data.as_ref().map_or(0, |d| d.len())
    }

    fn run(&self) -> Result<()> {
        match &self.data {
            Some(data) => write_atomic(&self.path, data),
            None => match std::fs::remove_file(&self.path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(crate::offline::io(&self.path, e)),
                _ => Ok(()),
            },
        }
    }
}

#[derive(Default)]
struct Jobs {
    waiting: VecDeque<Pending>,
    /// The one the thread is at. It stays here until it is done, so that reads find it.
    running: Option<Pending>,
    /// The first failure nobody has been told of.
    error: Option<PlatformError>,
    stop: bool,
}

impl Jobs {
    fn bytes(&self) -> usize {
        self.waiting.iter().map(Pending::len).sum()
    }

    fn done(&mut self, result: Result<()>) {
        if let Err(e) = result {
            self.error.get_or_insert(e);
        }
    }
}

#[derive(Default)]
struct Shared {
    jobs: Mutex<Jobs>,
    changed: Condvar,
}

impl Shared {
    // A panic elsewhere cannot leave `Jobs` half changed, so a poisoned lock is still good.
    fn lock(&self) -> MutexGuard<'_, Jobs> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, jobs: MutexGuard<'a, Jobs>) -> MutexGuard<'a, Jobs> {
        self.changed.wait(jobs).unwrap_or_else(PoisonError::into_inner)
    }

    fn work(&self) {
        let mut jobs = self.lock();
        loop {
            if let Some(job) = jobs.waiting.pop_front() {
                // Copies a path and a counted pointer, not the data: reads need the job too.
                jobs.running = Some(job.clone());
                drop(jobs);
                let result = job.run();
                jobs = self.lock();
                jobs.running = None;
                jobs.done(result);
                self.changed.notify_all();
            } else if jobs.stop {
                return;
            } else {
                jobs = self.wait(jobs);
            }
        }
    }
}

/// See the module. The thread starts with the first write.
#[derive(Default)]
pub(crate) struct Writer {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    /// Puts a file (`None`: its deletion) in line. Failures come back from [`Writer::error`].
    pub fn put(&mut self, path: PathBuf, data: Option<&[u8]>) {
        self.add(path, data, false);
    }

    /// Like [`Writer::put`], but takes the place in line of a version that still waits. For a
    /// note about files that must not reach the disk after them.
    pub fn put_in_place(&mut self, path: PathBuf, data: &[u8]) {
        self.add(path, Some(data), true);
    }

    fn add(&mut self, path: PathBuf, data: Option<&[u8]>, in_place: bool) {
        let job = Pending {
            path,
            data: data.map(Arc::from),
            at: SystemTime::now(),
        };
        if self.thread.is_none() {
            let shared = Arc::clone(&self.shared);
            self.thread = std::thread::Builder::new()
                .name("platform-files".into())
                .spawn(move || shared.work())
                .ok();
        }
        let mut jobs = self.shared.lock();
        if self.thread.is_none() {
            // No threads here (a web page): write now.
            let result = job.run();
            jobs.done(result);
            return;
        }
        if in_place && let Some(w) = jobs.waiting.iter_mut().find(|w| w.path == job.path) {
            *w = job;
            return;
        }
        jobs.waiting.retain(|w| w.path != job.path);
        while !jobs.waiting.is_empty() && jobs.bytes() + job.len() > MAX_WAITING {
            jobs = self.shared.wait(jobs);
        }
        jobs.waiting.push_back(job);
        self.shared.changed.notify_all();
    }

    /// What `path` will be once every job is done; `None` when no job is about it.
    pub fn pending(&self, path: &Path) -> Option<Pending> {
        let jobs = self.shared.lock();
        let found = jobs.waiting.iter().chain(&jobs.running).find(|j| j.path == path);
        // Copies a path and a counted pointer: the lock ends here.
        found.cloned()
    }

    /// Every file in `dir` that jobs are about, with its size (`None`: to be deleted).
    pub fn pending_in(&self, dir: &Path) -> Vec<(String, Option<u64>)> {
        let jobs = self.shared.lock();
        // The running job first: a waiting one for the same file is newer.
        jobs.running
            .iter()
            .chain(&jobs.waiting)
            .filter(|j| j.path.parent() == Some(dir))
            .filter_map(|j| {
                let name = j.path.file_name()?.to_string_lossy().into_owned();
                Some((name, j.data.as_ref().map(|d| d.len() as u64)))
            })
            .collect()
    }

    /// The first failure since the last call, once.
    pub fn error(&self) -> Result<()> {
        self.shared.lock().error.take().map_or(Ok(()), Err)
    }

    /// Waits until every job is done, then answers as [`Writer::error`].
    pub fn flush(&self) -> Result<()> {
        let mut jobs = self.shared.lock();
        while !jobs.waiting.is_empty() || jobs.running.is_some() {
            jobs = self.shared.wait(jobs);
        }
        jobs.error.take().map_or(Ok(()), Err)
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.changed.notify_all();
        if let Some(t) = self.thread.take() {
            // An `Err` is a panic in the thread; there is nobody left to tell.
            let _ = t.join();
        }
    }
}
