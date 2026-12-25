//! Save slots in one folder, written so a crash or power loss never leaves a slot
//! unloadable.
//!
//! Writing `<slot>` (`engine_host::write_replacing`): the bytes go to `.<slot>.msave.<pid>.tmp` and are flushed to disk; the current
//! `<slot>.msave` (if any) is renamed to `<slot>.msave.bak`; the temporary file is renamed
//! to `<slot>.msave`; on Unix the folder is flushed too. A crash at any point leaves either
//! the new file, or the old file, or (between the two renames) the old file as the backup.
//! Reading falls back to the backup when the slot file is missing or fails its checksum.
//!
//! Temporary files sit next to the save, not in the engine's run folder, because a rename
//! is atomic only inside one volume; [`SaveStore::open`] removes ones left by a crash.
//!
//! A save in parts (decision 0623) is the same `<slot>.msave` file, now a manifest, plus the
//! folder `<slot>.parts/` holding one file per part, named by its content
//! ([`crate::format::PartRef::file_name`]) and never overwritten. Writing is a list of
//! steps ([`WritePlan`]): each part not on disk yet (temporary file, flush, rename), the
//! folder flush, the manifest as above, then removing the parts that neither the new
//! manifest nor its backup names. A crash before the manifest's rename leaves the old
//! manifest and all its parts; after it, the new one and all of its parts. Reading checks
//! every part a manifest names against its size and checksum, and falls back to the backup
//! (with its own parts) when one is missing or damaged.
//!
//! The folder is on disk, or in memory ([`SaveStore::in_memory`], decision 0755) where there is
//! no disk to write: the same steps then run on a [`MemoryFolder`] that a web page copies to
//! the browser's storage.

use crate::codes;
use crate::disk::{Disk, MemoryFolder};
use crate::format::{HEADER_MAX, SaveFile, SaveHeader, parse_header};
use engine_core::{Diagnostic, Errors};
use serde::Serialize;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const EXT: &str = "msave";
/// The folder name a store in memory shows in its paths.
pub const MEMORY_DIR: &str = "/saves";
/// Extension of a slot's parts folder (`<slot>.parts`).
pub const PARTS_EXT: &str = "parts";
/// Temporary files older than this are left over from a crash and are removed.
const STALE_TMP: Duration = Duration::from_secs(60);

/// A folder of save slots.
#[derive(Debug, Clone)]
pub struct SaveStore {
    dir: PathBuf,
    disk: Disk,
}

/// One slot as a menu shows it (header only, nothing else read).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SlotInfo {
    pub slot: String,
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header: Option<SaveHeader>,
    /// Set when the header cannot be read (loading tries the backup; `header` is then the
    /// backup's when that one reads).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    pub has_backup: bool,
}

fn io(what: String) -> impl FnOnce(std::io::Error) -> Errors {
    move |e| Diagnostic::error(codes::IO, format!("{what}: {e}")).into()
}

/// Slot names: 1 to 48 of `a-z 0-9 _ -`, starting with a letter or digit.
pub fn check_slot(slot: &str) -> Result<(), Errors> {
    let ok = (1..=48).contains(&slot.len())
        && slot.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && slot
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if ok {
        Ok(())
    } else {
        Err(
            Diagnostic::error(codes::BAD_SLOT, format!("bad slot name `{slot}`"))
                .fix("use 1 to 48 of a-z, 0-9, `_`, `-`, starting with a letter or digit (e.g. `slot-1`)")
                .into(),
        )
    }
}

impl SaveStore {
    /// Opens (and creates) `dir`, removing temporary files left by a crash.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self, Errors> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir).map_err(io(format!("cannot create {}", dir.display())))?;
        let store = Self {
            dir,
            disk: Disk::Folder,
        };
        store.sweep(STALE_TMP);
        Ok(store)
    }

    /// A store whose folder is `files`, in memory (decision 0755): for a machine with no disk
    /// to write, such as a web page, which keeps the files in its own storage. Paths in
    /// messages start with [`MEMORY_DIR`].
    pub fn in_memory(files: MemoryFolder) -> Self {
        let store = Self {
            dir: PathBuf::from(MEMORY_DIR),
            disk: Disk::Memory {
                root: PathBuf::from(MEMORY_DIR),
                files,
            },
        };
        store.sweep(STALE_TMP);
        store
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn path(&self, slot: &str) -> PathBuf {
        self.dir.join(format!("{slot}.{EXT}"))
    }

    pub fn backup_path(&self, slot: &str) -> PathBuf {
        self.dir.join(format!("{slot}.{EXT}.bak"))
    }

    /// The folder of a save in parts (absent for single-file saves).
    pub fn parts_path(&self, slot: &str) -> PathBuf {
        self.dir.join(format!("{slot}.{PARTS_EXT}"))
    }

    /// Removes temporary files older than `age`, in the folder and in its parts folders.
    /// Returns how many.
    pub fn sweep(&self, age: Duration) -> usize {
        let mut removed = self.disk.sweep(&self.dir, age);
        if let Ok(entries) = self.disk.entries(&self.dir) {
            for e in entries {
                if e.is_dir && e.name.ends_with(&format!(".{PARTS_EXT}")) {
                    removed += self.disk.sweep(&self.dir.join(&e.name), age);
                }
            }
        }
        removed
    }

    /// Writes `file` to `slot` crash-safely (see the module docs). Returns bytes written.
    pub fn write(&self, slot: &str, file: &SaveFile) -> Result<u64, Errors> {
        self.write_counted(slot, file).map(|w| w.bytes)
    }

    /// [`SaveStore::write`], saying how many parts it wrote.
    pub fn write_counted(&self, slot: &str, file: &SaveFile) -> Result<Written, Errors> {
        let plan = self.plan_write(slot, file)?;
        self.run_plan(&plan, plan.steps.len())?;
        Ok(plan.written)
    }

    /// The steps that write `file` to `slot`, in order, without doing any of them. Parts
    /// already on disk under their name are not written again.
    pub fn plan_write(&self, slot: &str, file: &SaveFile) -> Result<WritePlan, Errors> {
        check_slot(slot)?;
        // Each step owns its paths and bytes, so a plan can be run whole, in part (a test
        // standing for a crash) or later; the path copies are a few short strings.
        let manifest = file.to_bytes()?;
        let target = self.path(slot);
        let parts_dir = self.parts_path(slot);
        let on_disk = part_files(&self.disk, &parts_dir);
        let mut steps = Vec::new();
        let mut written = Written {
            bytes: manifest.len() as u64,
            parts: 0,
            part_bytes: 0,
        };
        let make_dir = !file.parts.is_empty() && !self.disk.is_dir(&parts_dir);
        if make_dir {
            steps.push(WriteStep::MakeDir(parts_dir.clone()));
        }
        let mut new_names = BTreeSet::new();
        for p in &file.parts {
            let name = p.info.file_name();
            let path = parts_dir.join(&name);
            let size = on_disk.get(&name).copied();
            if size != Some(p.info.bytes) && !new_names.contains(&name) {
                written.parts += 1;
                written.part_bytes += p.bytes.len() as u64;
                steps.push(WriteStep::Part {
                    tmp: tmp_beside(&path, self.disk.tmp_tag()),
                    path,
                    // The plan owns the bytes it writes; a part is copied once here, off the
                    // tick, and only when it is not on disk yet.
                    bytes: p.bytes.clone(),
                });
            }
            new_names.insert(name);
        }
        if written.parts > 0 {
            steps.push(WriteStep::SyncDir(parts_dir.clone()));
        }
        if make_dir {
            // The new folder's own entry must be on disk before a manifest names it.
            steps.push(WriteStep::SyncDir(self.dir.clone()));
        }
        let tmp = tmp_beside(&target, self.disk.tmp_tag());
        steps.push(WriteStep::ManifestTmp {
            tmp: tmp.clone(),
            bytes: manifest,
        });
        let backup = self.backup_path(slot);
        if self.disk.exists(&target) {
            steps.push(WriteStep::Rename {
                from: target.clone(),
                to: backup.clone(),
            });
        }
        steps.push(WriteStep::Rename {
            from: tmp,
            to: target.clone(),
        });
        steps.push(WriteStep::SyncDir(self.dir.clone()));
        // After the renames the backup is the current manifest (or, with none, stays the
        // backup there is). Parts neither names are no longer needed. A manifest that cannot
        // be read keeps every part, since what it names is unknown.
        let keep_old = if self.disk.exists(&target) {
            manifest_parts(&self.disk, &target)
        } else {
            manifest_parts(&self.disk, &backup)
        };
        if let Some(old) = keep_old {
            for name in on_disk.keys() {
                if !new_names.contains(name) && !old.contains(name) {
                    steps.push(WriteStep::Remove(parts_dir.join(name)));
                }
            }
        }
        Ok(WritePlan { steps, written })
    }

    /// Runs the first `count` steps of `plan` (all of them: `plan.steps.len()`). A test
    /// runs fewer to stand for a crash after that step.
    pub fn run_plan(&self, plan: &WritePlan, count: usize) -> Result<(), Errors> {
        for step in plan.steps.iter().take(count) {
            if let Err(e) = step.run(&self.disk) {
                // A failed write leaves its temporary file; take it away now, not at the next
                // sweep. Everything already done is safe to leave (see the module docs).
                if let WriteStep::Part { tmp, .. } | WriteStep::ManifestTmp { tmp, .. } = step {
                    let _ = self.disk.remove_file(tmp);
                }
                return Err(io(format!("cannot write save step {step}"))(e));
            }
        }
        Ok(())
    }

    /// Reads `slot`, falling back to its backup. The second value says why the backup was
    /// used, if it was.
    pub fn read(&self, slot: &str) -> Result<(SaveFile, Option<String>), Errors> {
        check_slot(slot)?;
        let parts = self.parts_path(slot);
        let main = read_file(&self.disk, &self.path(slot), &parts);
        let main_problem = match main {
            Ok(f) => return Ok((f, None)),
            Err(e) => e,
        };
        match read_file(&self.disk, &self.backup_path(slot), &parts) {
            Ok(f) => Ok((f, Some(main_problem.message))),
            Err(bak) if main_problem.code == codes::NOT_FOUND && bak.code == codes::NOT_FOUND => Err(
                Diagnostic::error(codes::NOT_FOUND, format!("no save in slot `{slot}`"))
                    .fix("save_list shows the slots")
                    .into(),
            ),
            Err(bak) => Err(Diagnostic::error(
                main_problem.code,
                format!(
                    "slot `{slot}` cannot be loaded: {}; backup: {}",
                    main_problem.message, bak.message
                ),
            )
            .into()),
        }
    }

    /// Every slot in the folder, sorted by name, reading only headers.
    pub fn list(&self) -> Result<Vec<SlotInfo>, Errors> {
        let entries = self
            .disk
            .entries(&self.dir)
            .map_err(io(format!("cannot list {}", self.dir.display())))?;
        let mut slots = std::collections::BTreeSet::new();
        for e in entries {
            let name = e.name;
            let slot = name
                .strip_suffix(&format!(".{EXT}"))
                .or_else(|| name.strip_suffix(&format!(".{EXT}.bak")));
            if let Some(s) = slot
                && check_slot(s).is_ok()
            {
                slots.insert(s.to_string());
            }
        }
        Ok(slots.into_iter().map(|s| self.info(&s)).collect())
    }

    /// One slot's menu entry (header only).
    pub fn info(&self, slot: &str) -> SlotInfo {
        let path = self.path(slot);
        let bytes = self.disk.len(&path).unwrap_or(0);
        // A slot whose file is unreadable but whose backup reads shows the backup's header, as
        // loading it would load the backup (decision 0881). Before, the menu showed it as
        // damaged and "continue" skipped a save that loads.
        let (header, problem) = match read_header(&self.disk, &path) {
            Ok(h) => (Some(h), None),
            Err(e) => match read_header(&self.disk, &self.backup_path(slot)) {
                Ok(h) => (Some(h), Some(format!("{}; the backup loads", e.message))),
                Err(_) => (None, Some(e.message)),
            },
        };
        SlotInfo {
            slot: slot.to_string(),
            bytes,
            header,
            problem,
            has_backup: self.disk.exists(&self.backup_path(slot)),
        }
    }

    /// Removes a slot, its backup and its parts. Returns whether anything was there.
    pub fn delete(&self, slot: &str) -> Result<bool, Errors> {
        check_slot(slot)?;
        let mut any = false;
        let parts = self.parts_path(slot);
        match self.disk.remove_dir_all(&parts) {
            Ok(()) => any = true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io(format!("cannot delete {}", parts.display()))(e)),
        }
        for p in [self.path(slot), self.backup_path(slot)] {
            match self.disk.remove_file(&p) {
                Ok(()) => any = true,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(io(format!("cannot delete {}", p.display()))(e)),
            }
        }
        Ok(any)
    }
}

struct Problem {
    code: &'static str,
    message: String,
}

/// Reads a save file and, for a manifest, every part it names from `parts_dir`.
fn read_file(disk: &Disk, path: &Path, parts_dir: &Path) -> Result<SaveFile, Problem> {
    let bytes = disk.read(path).map_err(|e| Problem {
        code: if e.kind() == std::io::ErrorKind::NotFound {
            codes::NOT_FOUND
        } else {
            codes::IO
        },
        message: format!("{}: {e}", path.display()),
    })?;
    let mut file = SaveFile::from_bytes(&bytes).map_err(|e| {
        let first = e.0.into_iter().next();
        Problem {
            code: first.as_ref().map_or(codes::CORRUPT, |d| d.code),
            message: first.map_or_else(String::new, |d| d.message),
        }
    })?;
    for part in &mut file.parts {
        let name = part.info.file_name();
        part.bytes = disk.read(&parts_dir.join(&name)).map_err(|e| Problem {
            code: codes::CORRUPT,
            message: format!("{}: part {name}: {e}", path.display()),
        })?;
        if !part.check() {
            return Err(Problem {
                code: codes::CORRUPT,
                message: format!("{}: part {name} does not match its checksum", path.display()),
            });
        }
    }
    Ok(file)
}

/// What a write put on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Written {
    /// Bytes of the save file (the manifest, for a save in parts).
    pub bytes: u64,
    /// Parts written (parts already on disk are not).
    pub parts: u32,
    pub part_bytes: u64,
}

/// One step of writing a save. Each is atomic on its own: a crash between two steps leaves
/// a slot that loads as the old save or the new one.
#[derive(Debug)]
pub enum WriteStep {
    /// Creates the slot's parts folder.
    MakeDir(PathBuf),
    /// Writes a part to a temporary file, flushes it, renames it to its name.
    Part {
        path: PathBuf,
        tmp: PathBuf,
        bytes: Vec<u8>,
    },
    /// Flushes a folder's entries (the renames) to disk.
    SyncDir(PathBuf),
    /// Writes the manifest (or single file) to a temporary file and flushes it.
    ManifestTmp {
        tmp: PathBuf,
        bytes: Vec<u8>,
    },
    Rename {
        from: PathBuf,
        to: PathBuf,
    },
    /// Removes a part no manifest names any more.
    Remove(PathBuf),
}

impl std::fmt::Display for WriteStep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = |p: &Path| {
            p.file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
        };
        match self {
            Self::MakeDir(p) => write!(f, "make folder {}", name(p)),
            Self::Part { path, .. } => write!(f, "write part {}", name(path)),
            Self::SyncDir(p) => write!(f, "flush folder {}", name(p)),
            Self::ManifestTmp { tmp, .. } => write!(f, "write {}", name(tmp)),
            Self::Rename { from, to } => write!(f, "rename {} to {}", name(from), name(to)),
            Self::Remove(p) => write!(f, "remove part {}", name(p)),
        }
    }
}

impl WriteStep {
    fn run(&self, disk: &Disk) -> std::io::Result<()> {
        match self {
            Self::MakeDir(p) => disk.create_dir_all(p),
            Self::Part { path, tmp, bytes } => {
                disk.write_synced(tmp, bytes)?;
                disk.rename(tmp, path)
            }
            Self::SyncDir(p) => {
                disk.sync_dir(p);
                Ok(())
            }
            Self::ManifestTmp { tmp, bytes } => disk.write_synced(tmp, bytes),
            Self::Rename { from, to } => disk.rename(from, to),
            Self::Remove(p) => match disk.remove_file(p) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            },
        }
    }
}

/// The steps of one write, and what they put on disk.
#[derive(Debug)]
pub struct WritePlan {
    pub steps: Vec<WriteStep>,
    pub written: Written,
}

/// `.<name>.<pid>.tmp` beside `path`, as `engine_host::write_replacing` names it.
fn tmp_beside(path: &Path, pid: u32) -> PathBuf {
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    path.with_file_name(format!(".{name}.{pid}.tmp"))
}

/// Part files in a parts folder and their sizes (none when it does not exist).
fn part_files(disk: &Disk, dir: &Path) -> std::collections::BTreeMap<String, u64> {
    let Ok(entries) = disk.entries(dir) else {
        return std::collections::BTreeMap::new();
    };
    entries
        .into_iter()
        .filter(|e| !e.is_dir && e.name.ends_with(".part") && !e.name.starts_with('.'))
        .map(|e| (e.name, e.len))
        .collect()
}

/// The part file names a manifest names: empty for a single-file save or none on disk,
/// `None` when the file is there but cannot be read.
fn manifest_parts(disk: &Disk, path: &Path) -> Option<BTreeSet<String>> {
    let bytes = match disk.read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(BTreeSet::new()),
        Err(_) => return None,
    };
    let file = SaveFile::from_bytes(&bytes).ok()?;
    Some(file.parts.iter().map(|p| p.info.file_name()).collect())
}

fn read_header(disk: &Disk, path: &Path) -> Result<SaveHeader, Problem> {
    let buf = disk.read_head(path, HEADER_MAX + 64).map_err(|e| Problem {
        code: codes::IO,
        message: e.to_string(),
    })?;
    parse_header(&buf).map(|(h, _)| h).map_err(|e| Problem {
        code: codes::CORRUPT,
        message: e.0.into_iter().next().map_or_else(String::new, |d| d.message),
    })
}
