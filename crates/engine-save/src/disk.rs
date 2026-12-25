//! Where a save folder's files live (decision 0755): a folder on disk, or a folder held in
//! memory for a machine with no disk to write (a web page, which keeps the files in the
//! browser's storage between visits).
//!
//! [`crate::SaveStore`] does every read, write, rename and listing through [`Disk`], so the
//! crash-safe steps of a write (temporary file, rename, backup) are the same on both. In
//! memory a step cannot be cut half way, so each one is atomic on its own; what the page
//! must keep atomic is copying the changed files to its storage, which it does in one
//! storage transaction per frame ([`MemoryFolder::take_changed`]).
//!
//! Ownership: a [`MemoryFolder`] is a handle (`Arc`) to one shared table of files; the store,
//! the save writer and the page each hold a handle, and the table lives as long as the last.
//! The lock is held only for one map operation, never across a call out.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

/// A save folder in memory: file names (relative to the folder, `/`-separated) and bytes,
/// and the names changed since the page last copied them to its storage.
#[derive(Debug, Clone, Default)]
pub struct MemoryFolder(Arc<Mutex<Table>>);

#[derive(Debug, Default)]
struct Table {
    files: BTreeMap<String, Vec<u8>>,
    changed: BTreeSet<String>,
}

impl MemoryFolder {
    pub fn new() -> Self {
        Self::default()
    }

    /// A poisoned lock only means a writer panicked between two map operations; the table
    /// is still well formed.
    fn lock(&self) -> MutexGuard<'_, Table> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Puts a file back as the page's storage kept it (before the game starts). Not counted
    /// as a change.
    pub fn restore(&self, name: &str, bytes: Vec<u8>) {
        self.lock().files.insert(name.to_string(), bytes);
    }

    /// The bytes of `name`, if it exists.
    pub fn get(&self, name: &str) -> Option<Vec<u8>> {
        self.lock().files.get(name).cloned()
    }

    /// Every file name, sorted.
    pub fn names(&self) -> Vec<String> {
        self.lock().files.keys().cloned().collect()
    }

    /// The names written, renamed or removed since the last call, sorted. For each, the page
    /// stores [`MemoryFolder::get`]'s bytes, or removes the name when there are none.
    pub fn take_changed(&self) -> Vec<String> {
        std::mem::take(&mut self.lock().changed).into_iter().collect()
    }

    /// Marks `names` as changed again: the page's storage did not keep them (a failed or
    /// aborted transaction), so the next [`MemoryFolder::take_changed`] reports them again.
    pub fn not_stored(&self, names: Vec<String>) {
        self.lock().changed.extend(names);
    }

    fn put(&self, name: String, bytes: Vec<u8>) {
        let mut t = self.lock();
        t.changed.insert(name.clone());
        t.files.insert(name, bytes);
    }

    fn remove(&self, name: &str) -> bool {
        let mut t = self.lock();
        let had = t.files.remove(name).is_some();
        if had {
            t.changed.insert(name.to_string());
        }
        had
    }

    fn rename(&self, from: &str, to: &str) -> bool {
        let mut t = self.lock();
        let Some(bytes) = t.files.remove(from) else {
            return false;
        };
        t.changed.insert(from.to_string());
        t.changed.insert(to.to_string());
        t.files.insert(to.to_string(), bytes);
        true
    }
}

/// One entry of a folder listing.
pub(crate) struct Entry {
    pub name: String,
    pub len: u64,
    pub is_dir: bool,
}

/// Where a store's files are.
#[derive(Debug, Clone)]
pub(crate) enum Disk {
    /// The folder on disk (`std::fs`).
    Folder,
    /// A [`MemoryFolder`] standing for the store's folder `root`: a path under `root` names the
    /// file of the same relative name.
    Memory { root: PathBuf, files: MemoryFolder },
}

fn not_found(path: &Path) -> Error {
    Error::new(ErrorKind::NotFound, format!("{}: no such file", path.display()))
}

/// `path` relative to `root`, `/`-separated; `None` outside it (or `root` itself).
fn key(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The prefix the files inside folder `path` start with (`""` for the root).
fn prefix(root: &Path, path: &Path) -> String {
    key(root, path).map_or_else(String::new, |k| format!("{k}/"))
}

impl Disk {
    fn mem_key(root: &Path, path: &Path) -> Result<String> {
        key(root, path).ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidInput,
                format!("{} is outside the save folder", path.display()),
            )
        })
    }

    pub(crate) fn create_dir_all(&self, path: &Path) -> Result<()> {
        match self {
            Self::Folder => std::fs::create_dir_all(path),
            // Folders in memory are only the names of the files in them.
            Self::Memory { .. } => Ok(()),
        }
    }

    pub(crate) fn read(&self, path: &Path) -> Result<Vec<u8>> {
        match self {
            Self::Folder => std::fs::read(path),
            Self::Memory { root, files } => files
                .get(&Self::mem_key(root, path)?)
                .ok_or_else(|| not_found(path)),
        }
    }

    /// The first `max` bytes of a file (a header).
    pub(crate) fn read_head(&self, path: &Path, max: usize) -> Result<Vec<u8>> {
        match self {
            Self::Folder => {
                use std::io::Read;
                let mut buf = Vec::new();
                std::fs::File::open(path)?
                    .take(max as u64)
                    .read_to_end(&mut buf)?;
                Ok(buf)
            }
            Self::Memory { .. } => {
                let mut all = self.read(path)?;
                all.truncate(max);
                Ok(all)
            }
        }
    }

    /// Writes a whole file and flushes it to the device.
    pub(crate) fn write_synced(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        match self {
            Self::Folder => {
                use std::io::Write;
                let mut f = std::fs::File::create(path)?;
                f.write_all(bytes)?;
                f.sync_all()
            }
            Self::Memory { root, files } => {
                files.put(Self::mem_key(root, path)?, bytes.to_vec());
                Ok(())
            }
        }
    }

    pub(crate) fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        match self {
            Self::Folder => std::fs::rename(from, to),
            Self::Memory { root, files } => {
                if files.rename(&Self::mem_key(root, from)?, &Self::mem_key(root, to)?) {
                    Ok(())
                } else {
                    Err(not_found(from))
                }
            }
        }
    }

    pub(crate) fn remove_file(&self, path: &Path) -> Result<()> {
        match self {
            Self::Folder => std::fs::remove_file(path),
            Self::Memory { root, files } => {
                if files.remove(&Self::mem_key(root, path)?) {
                    Ok(())
                } else {
                    Err(not_found(path))
                }
            }
        }
    }

    pub(crate) fn remove_dir_all(&self, path: &Path) -> Result<()> {
        match self {
            Self::Folder => std::fs::remove_dir_all(path),
            Self::Memory { root, files } => {
                let inside = format!("{}/", Self::mem_key(root, path)?);
                let names: Vec<String> = files
                    .names()
                    .into_iter()
                    .filter(|n| n.starts_with(&inside))
                    .collect();
                if names.is_empty() {
                    return Err(not_found(path));
                }
                for n in &names {
                    files.remove(n);
                }
                Ok(())
            }
        }
    }

    pub(crate) fn exists(&self, path: &Path) -> bool {
        match self {
            Self::Folder => path.exists(),
            Self::Memory { root, files } => {
                key(root, path).is_some_and(|k| files.get(&k).is_some()) || self.is_dir(path)
            }
        }
    }

    pub(crate) fn is_dir(&self, path: &Path) -> bool {
        match self {
            Self::Folder => path.is_dir(),
            Self::Memory { root, files } => {
                let inside = prefix(root, path);
                files.names().iter().any(|n| n.starts_with(&inside))
            }
        }
    }

    pub(crate) fn len(&self, path: &Path) -> Result<u64> {
        match self {
            Self::Folder => std::fs::metadata(path).map(|m| m.len()),
            Self::Memory { .. } => self.read(path).map(|b| b.len() as u64),
        }
    }

    /// The entries directly in folder `path`, unsorted.
    pub(crate) fn entries(&self, path: &Path) -> Result<Vec<Entry>> {
        match self {
            Self::Folder => {
                let mut out = Vec::new();
                for e in std::fs::read_dir(path)?.flatten() {
                    let meta = e.metadata();
                    out.push(Entry {
                        name: e.file_name().to_string_lossy().into_owned(),
                        len: meta.as_ref().map_or(0, std::fs::Metadata::len),
                        is_dir: meta.is_ok_and(|m| m.is_dir()),
                    });
                }
                Ok(out)
            }
            Self::Memory { root, files } => {
                let inside = prefix(root, path);
                let mut dirs = BTreeSet::new();
                let mut out = Vec::new();
                let t = files.lock();
                for (name, bytes) in t.files.range(inside.clone()..) {
                    let Some(rest) = name.strip_prefix(&inside) else {
                        break;
                    };
                    match rest.split_once('/') {
                        Some((dir, _)) => {
                            dirs.insert(dir.to_string());
                        }
                        None => out.push(Entry {
                            name: rest.to_string(),
                            len: bytes.len() as u64,
                            is_dir: false,
                        }),
                    }
                }
                out.extend(dirs.into_iter().map(|name| Entry {
                    name,
                    len: 0,
                    is_dir: true,
                }));
                Ok(out)
            }
        }
    }

    /// Flushes a folder's entries (renames) to the device.
    pub(crate) fn sync_dir(&self, path: &Path) {
        if let Self::Folder = self {
            engine_host::sync_dir(path);
        }
    }

    /// The number that tells this process's temporary files from another's.
    pub(crate) fn tmp_tag(&self) -> u32 {
        match self {
            Self::Folder => std::process::id(),
            // One page writes its own memory folder (and a page has no process id).
            Self::Memory { .. } => 0,
        }
    }

    /// Removes temporary files (`.<name>.tmp`) older than `age` in one folder; returns how
    /// many. In memory every one is left over (nothing else writes there), whatever `age`.
    pub(crate) fn sweep(&self, dir: &Path, age: Duration) -> usize {
        let Ok(entries) = self.entries(dir) else {
            return 0;
        };
        // Only a folder on disk has times (a page's clock is not `SystemTime`).
        let now = if matches!(self, Self::Folder) {
            Some(SystemTime::now())
        } else {
            None
        };
        let mut removed = 0;
        for e in entries {
            if e.is_dir || !(e.name.starts_with('.') && e.name.ends_with(".tmp")) {
                continue;
            }
            let path = dir.join(&e.name);
            let old = match self {
                Self::Memory { .. } => true,
                Self::Folder => std::fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| now?.duration_since(t).ok())
                    .is_none_or(|d| d >= age),
            };
            if old && self.remove_file(&path).is_ok() {
                removed += 1;
            }
        }
        removed
    }
}
