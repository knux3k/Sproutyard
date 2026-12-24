//! The per-process run folder and the sweep of folders left by dead processes.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::time::SystemTime;

/// Environment variable that moves the runs root (tests use it to stay isolated).
pub const RUN_ROOT_ENV: &str = "SPROUTYARD_RUN_ROOT";

/// Name of the lock file in every run folder. Its OS lock is held for the owner's lifetime.
const LOCK: &str = "owner.lock";

/// A folder is only judged once its lock file is this old, so a process that has created
/// the file but not locked it yet is never mistaken for a dead one.
const GRACE: Duration = Duration::from_secs(2);

struct Run {
    path: PathBuf,
    _lock: File,
}

static RUN: Mutex<Option<Run>> = Mutex::new(None);

/// A runs root the host set for this process ([`set_runs_root`]).
static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Sets where run folders live for this whole process, over `$SPROUTYARD_RUN_ROOT` and the
/// temp folder. An Android app has no writable shared temp folder, so it puts them in its own
/// cache folder (decision 0592). Only the first call counts (returns false after); call it
/// before anything asks for a run folder.
pub fn set_runs_root(path: PathBuf) -> bool {
    ROOT.set(path).is_ok()
}

/// Where run folders live: the root [`set_runs_root`] set, else `$SPROUTYARD_RUN_ROOT` if set,
/// else `<temp>/sproutyard/runs`.
pub fn runs_root() -> PathBuf {
    if let Some(root) = ROOT.get() {
        return root.clone(); // a path the caller keeps: the static stays as it is
    }
    match std::env::var_os(RUN_ROOT_ENV) {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => std::env::temp_dir().join("sproutyard").join("runs"),
    }
}

fn lock_run() -> std::sync::MutexGuard<'static, Option<Run>> {
    RUN.lock().unwrap_or_else(|p| p.into_inner())
}

/// This process's run folder, created on first use. Everything the engine writes outside a
/// project goes here, so a crash leaves at most this folder, which the next start removes.
pub fn run_dir() -> io::Result<PathBuf> {
    let mut run = lock_run();
    if let Some(r) = run.as_ref() {
        return Ok(r.path.clone());
    }
    let root = runs_root();
    std::fs::create_dir_all(&root)?;
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(crate::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let path = root.join(format!(
        "{}-{nanos:08x}{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&path)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path.join(LOCK))?;
    lock.lock()?;
    *run = Some(Run {
        path: path.clone(),
        _lock: lock,
    });
    Ok(path)
}

/// A folder inside the run folder, removed when dropped (and by the next start's sweep if the
/// process dies first).
#[derive(Debug)]
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// A new empty folder in the run folder; `tag` names what it is for.
pub fn temp_dir(tag: &str) -> io::Result<TempDir> {
    static N: AtomicU64 = AtomicU64::new(0);
    let path = run_dir()?.join(format!("{tag}-{}", N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&path)?;
    Ok(TempDir { path })
}

/// Removes this process's run folder (clean exit). Later calls to [`run_dir`] make a new one.
pub fn shutdown() {
    let taken = lock_run().take();
    if let Some(Run { path, _lock }) = taken {
        drop(_lock);
        let _ = std::fs::remove_dir_all(path);
    }
}

/// Removes run folders under [`runs_root`] whose owner process is gone.
pub fn sweep_stale() -> Vec<PathBuf> {
    sweep_stale_in(&runs_root())
}

/// Whether `name` is one [`run_dir`] gives: a process id, `-`, eight or more hex digits.
fn is_run_name(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .and_then(|n| n.split_once('-'))
        .is_some_and(|(pid, rest)| {
            !pid.is_empty()
                && pid.bytes().all(|b| b.is_ascii_digit())
                && rest.len() > 8
                && rest.bytes().all(|b| b.is_ascii_hexdigit())
        })
}

/// Removes run folders under `root` whose owner process is gone. A folder is stale when it is
/// named as [`run_dir`] names them and its lock file, older than a short grace period, can be
/// locked (the OS drops a dead process's locks). Everything else under `root` belongs to
/// someone else and stays (decision 0777); a root that is a link is not followed. A folder
/// whose owner died before it made the lock file goes only when it is empty.
pub fn sweep_stale_in(root: &Path) -> Vec<PathBuf> {
    if !std::fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
        return Vec::new();
    }
    let own = lock_run().as_ref().map(|r| r.path.clone());
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut swept = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if Some(&path) == own.as_ref()
            || !entry.file_type().is_ok_and(|t| t.is_dir())
            || !is_run_name(&entry.file_name())
        {
            continue;
        }
        let lock_path = path.join(LOCK);
        let judged = std::fs::metadata(&lock_path).or_else(|_| std::fs::metadata(&path));
        let old_enough = judged
            .and_then(|m| m.modified())
            .ok()
            // A file time is the standard library's type; a page has no folders, so this never runs there.
            .and_then(|t| std::time::SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age >= GRACE);
        if !old_enough {
            continue;
        }
        let removed = match OpenOptions::new().read(true).write(true).open(&lock_path) {
            Ok(f) => match f.try_lock() {
                Ok(()) => std::fs::remove_dir_all(&path),
                Err(TryLockError::WouldBlock | TryLockError::Error(_)) => continue,
            },
            // Refused by the system unless the folder is empty.
            Err(e) if e.kind() == io::ErrorKind::NotFound => std::fs::remove_dir(&path),
            Err(_) => continue,
        };
        if removed.is_ok() {
            swept.push(path);
        }
    }
    swept
}
