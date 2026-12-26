//! One way to read a game's files (decision 0563, roadmap package AST-15).
//!
//! Every loader that reads a game's own files (scenes, prefabs, images, models, sounds,
//! scripts, shaders, graphs, fonts) reads them here instead of opening them itself. That gives
//! one place for four things:
//!
//! - **Roots laid over the game folder.** [`lay_over`] puts more folders over a game folder,
//!   last one on top. A loader still asks for `<game folder>/<name>` exactly as before; when a
//!   laid folder holds `<name>`, the topmost one is read instead. A name only a laid folder has
//!   is found too, so a laid folder can replace a file or add one.
//! - **Packs mounted on the game folder** (decision 0558, roadmap package AST-12).
//!   [`mount_pack`] puts a pack file ([`crate::pack`]) on a game folder, [`mount_memory`] a
//!   pack held in memory for a machine with no disk to read. A name a mounted pack holds is
//!   read from it; laid folders still win over packs, so mods work on a packed game. Packs
//!   also hold results prepared at build time, found with [`prepared`] (decision 0559).
//! - **Which root a file came from**: [`which`].
//! - **Reads off the calling thread**: [`read_later`] hands a read to one of two reader
//!   threads and returns at once.
//! - **A bound on open files**: at most [`MAX_OPEN`] files are open through this module at a
//!   time; one more waits for a free place, and fails after [`OPEN_WAIT`].
//! - **Images and sounds per language** (decision 0683, roadmap L10N-2): with a language set
//!   for a game folder ([`set_language`]), a read of `name.png` (or another image or sound)
//!   reads `name.<language>.png` instead when that file exists in any root.
//!
//! With nothing laid over (the default, and every game today) a read costs one relaxed atomic
//! load more than `std::fs::read`, so loading is unchanged in what it reads and how fast.
//!
//! Paths are matched by their words, not through the disk: a relative path is taken from the
//! current folder, and `.` and `..` are folded. A path that reaches a game folder through a
//! symbolic link is not seen as inside it.
//!
//! **Mods are confined** (decision 0619, roadmap package SHP-7): folders laid with [`lay_mods`]
//! instead of [`lay_over`] confine every read through this module to the game folders that
//! have mods laid over them, while they are laid. A name that leaves the game folder (`..`
//! past its top, an absolute path) fails with [`std::io::ErrorKind::PermissionDenied`], and a
//! symbolic link inside a mod folder is never followed. The host that plays a modded game
//! lays them; nothing else in the process should read another game's files meanwhile.
//! A mod shipped as one pack file is laid the same way, whole ([`lay_mod_layers`] with
//! [`Layer::Pack`], decision 0629): its files are read from the pack, never unpacked.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, RwLock};

use crate::pack::{Entry, Kind, Pack};
use std::time::Duration;

use crate::time::Instant;

/// Files open through this module at once, at most. Short reads hold one place while they
/// read; a streamed file ([`open`]) holds one as long as it is open.
pub const MAX_OPEN: usize = 64;

/// How long a read waits for a free place before it fails.
pub const OPEN_WAIT: Duration = Duration::from_secs(10);

/// Reads queued for the reader threads at most; a read asked for beyond that is done at once
/// on the caller's thread, so the queue never grows without bound.
pub const QUEUED_READS: usize = 256;

/// Reader threads behind [`read_later`].
const READERS: usize = 2;

/// One root laid over a game folder: a folder, or a pack laid whole (a mod shipped as one
/// file, decision 0629). A laid pack's files win over the game's own packs, as a laid
/// folder's do; its prepared entries are never used.
#[derive(Clone)]
pub enum Layer {
    Folder(PathBuf),
    /// Shared with reads in flight, as a mounted pack is.
    Pack(Arc<Pack>),
}

/// One game folder and the roots laid over it, folders in the form [`normalize`] gives.
struct Layers {
    base: PathBuf,
    /// Bottom first: the last one wins.
    over: Vec<Layer>,
    /// Laid with [`lay_mods`]: reads are confined to the game folders (decision 0619).
    confined: bool,
}

/// True while any game folder has a folder laid over it: the fast path skips the table.
static LAID: AtomicBool = AtomicBool::new(false);
/// True while any game folder has mods laid over it ([`lay_mods`]).
static CONFINED: AtomicBool = AtomicBool::new(false);

/// The packs mounted on one game folder, bottom first: the last one wins.
struct Mount {
    base: PathBuf,
    /// Shared with reads in flight, which hold their pack without holding the table's lock.
    packs: Vec<Arc<Pack>>,
}

/// True while any game folder has a pack mounted: the fast path skips the mount table.
static MOUNTED: AtomicBool = AtomicBool::new(false);
/// Prepared results found so far in this process ([`prepared_found`]).
static PREPARED_FOUND: AtomicUsize = AtomicUsize::new(0);

/// How many prepared results [`prepared`] has found in this process: a test or a report can
/// tell that a packed game used what its build prepared.
pub fn prepared_found() -> usize {
    PREPARED_FOUND.load(Ordering::Relaxed)
}

fn mounts() -> &'static RwLock<Vec<Mount>> {
    static MOUNTS: RwLock<Vec<Mount>> = RwLock::new(Vec::new());
    &MOUNTS
}

/// Opens the pack file `pack` (checking its header and table) and mounts it on the game
/// folder `base`, over the packs mounted there before. A damaged pack is refused with
/// [`std::io::ErrorKind::InvalidData`] and a message that starts `pack.corrupt`.
pub fn mount_pack(base: &Path, pack: &Path) -> std::io::Result<()> {
    mount(base, Pack::open(pack)?);
    Ok(())
}

/// Mounts a pack held in memory on the game folder `base` (a machine with no disk to read
/// from), checked as [`mount_pack`] checks a file. `label` names it in errors (`memory:<label>`).
pub fn mount_memory(base: &Path, label: &str, bytes: Vec<u8>) -> std::io::Result<()> {
    mount(base, Pack::from_bytes(label, bytes)?);
    Ok(())
}

fn mount(base: &Path, pack: Pack) {
    let base = normalize(base);
    let mut all = mounts().write().unwrap_or_else(|e| e.into_inner());
    match all.iter_mut().find(|m| m.base == base) {
        Some(m) => m.packs.push(Arc::new(pack)),
        None => all.push(Mount {
            base,
            packs: vec![Arc::new(pack)],
        }),
    }
    MOUNTED.store(true, Ordering::Release);
}

/// Whether any pack is mounted now: loaders look for prepared results only then.
pub fn mounted() -> bool {
    MOUNTED.load(Ordering::Acquire)
}

/// Takes every pack off the game folder `base`.
pub fn unmount(base: &Path) {
    let base = normalize(base);
    let mut all = mounts().write().unwrap_or_else(|e| e.into_inner());
    all.retain(|m| m.base != base);
    MOUNTED.store(!all.is_empty(), Ordering::Release);
}

/// A result prepared at build time (decision 0559): the bytes of the prepared entry
/// `<what>/<key>` in any mounted pack, topmost first. `None` without packs, when no pack has
/// it, or when its bytes are damaged: the caller then makes the result itself, as it does
/// in development.
pub fn prepared(what: &str, key: &str) -> Option<Vec<u8>> {
    if !MOUNTED.load(Ordering::Acquire) {
        return None;
    }
    let name = format!("{what}/{key}");
    let found = {
        let all = mounts().read().unwrap_or_else(|e| e.into_inner());
        all.iter()
            .flat_map(|m| m.packs.iter().rev())
            .find_map(|p| p.find(Kind::Prepared, &name).map(|e| (Arc::clone(p), e.clone())))
    };
    let (pack, entry) = found?;
    let bytes = pack.read(&entry).ok()?;
    PREPARED_FOUND.fetch_add(1, Ordering::Relaxed);
    Some(bytes)
}

/// The pack and entry that hold `wanted` (normalized), if a pack mounted on its game folder
/// has it.
fn in_packs(wanted: &Path) -> Option<(usize, Arc<Pack>, Entry)> {
    if !MOUNTED.load(Ordering::Acquire) {
        return None;
    }
    let all = mounts().read().unwrap_or_else(|e| e.into_inner());
    let m = all
        .iter()
        .filter(|m| wanted.starts_with(&m.base))
        .max_by_key(|m| m.base.components().count())?;
    let name = pack_name(wanted.strip_prefix(&m.base).ok()?)?;
    m.packs
        .iter()
        .enumerate()
        .rev()
        .find_map(|(i, p)| p.find(Kind::File, &name).map(|e| (i, Arc::clone(p), e.clone())))
}

/// A path below a game folder as a pack names it: its parts joined with `/`.
fn pack_name(rest: &Path) -> Option<String> {
    let mut out = String::new();
    for part in rest.components() {
        let Component::Normal(p) = part else { return None };
        if !out.is_empty() {
            out.push('/');
        }
        out.push_str(p.to_str()?);
    }
    (!out.is_empty()).then_some(out)
}

/// Packs mounted on the game folder `base` (normalized), bottom first.
fn packs_of(base: &Path) -> Vec<Arc<Pack>> {
    if !MOUNTED.load(Ordering::Acquire) {
        return Vec::new();
    }
    let all = mounts().read().unwrap_or_else(|e| e.into_inner());
    all.iter()
        .find(|m| m.base == base)
        .map(|m| m.packs.clone())
        .unwrap_or_default()
}

fn table() -> &'static RwLock<Vec<Layers>> {
    static TABLE: RwLock<Vec<Layers>> = RwLock::new(Vec::new());
    &TABLE
}

/// Lays `over` over the game folder `base`, bottom first, replacing what was laid over it
/// before; an empty list takes them all off. Each folder must exist. Other game folders keep
/// their own lists, so tests and tools that run several games in one process do not meet.
pub fn lay_over(base: &Path, over: &[PathBuf]) -> std::io::Result<()> {
    lay(base, &folders(over), false)
}

fn folders(over: &[PathBuf]) -> Vec<Layer> {
    over.iter().map(|d| Layer::Folder(d.clone())).collect()
}

/// Lays mod folders over the game folder `base` as [`lay_over`] does, and confines reads
/// while they are laid (decision 0619): every read through this module must then name a file
/// inside a game folder that has mods laid, and a symbolic link in a mod folder is not
/// followed. An empty list takes them off and ends the confinement.
pub fn lay_mods(base: &Path, over: &[PathBuf]) -> std::io::Result<()> {
    lay(base, &folders(over), true)
}

/// [`lay_mods`] with mods as folders or as packs (decision 0629), bottom first. A pack is laid
/// as it was opened: its files are read from it, each read checking its blob's CRC-32.
pub fn lay_mod_layers(base: &Path, over: &[Layer]) -> std::io::Result<()> {
    lay(base, over, true)
}

fn lay(base: &Path, over: &[Layer], confined: bool) -> std::io::Result<()> {
    let mut laid = Vec::with_capacity(over.len());
    for layer in over {
        laid.push(match layer {
            Layer::Folder(dir) => {
                if !std::fs::metadata(dir)?.is_dir() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!("{} is not a folder", dir.display()),
                    ));
                }
                Layer::Folder(normalize(dir))
            }
            Layer::Pack(p) => Layer::Pack(Arc::clone(p)),
        });
    }
    let base = normalize(base);
    let over = laid;
    // A reader that panicked holding the lock leaves a whole table; carry on with it.
    let mut all = table().write().unwrap_or_else(|e| e.into_inner());
    all.retain(|l| l.base != base);
    if !over.is_empty() {
        all.push(Layers { base, over, confined });
    }
    LAID.store(!all.is_empty(), Ordering::Release);
    CONFINED.store(all.iter().any(|l| l.confined), Ordering::Release);
    Ok(())
}

/// Whether reads are confined now: some game folder has mods laid over it ([`lay_mods`]).
pub fn confined() -> bool {
    CONFINED.load(Ordering::Acquire)
}

/// The roots of a game folder, bottom first: the folder itself, the packs mounted on it (by
/// their file, or `memory:<label>`), then the folders laid over it.
pub fn roots(base: &Path) -> Vec<PathBuf> {
    let base = normalize(base);
    let mut out = vec![base.clone()];
    out.extend(packs_of(&base).iter().map(|p| p.label().to_path_buf()));
    if LAID.load(Ordering::Acquire) {
        let all = table().read().unwrap_or_else(|e| e.into_inner());
        if let Some(l) = all.iter().find(|l| l.base == base) {
            out.extend(l.over.iter().map(|layer| match layer {
                Layer::Folder(dir) => dir.clone(),
                Layer::Pack(p) => p.label().to_path_buf(),
            }));
        }
    }
    out
}

/// Where a file is read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    /// 0 for the game folder (or a path in no game folder with anything laid over it), then
    /// the packs mounted on it and the folders laid over it, as [`roots`] lists them.
    pub root: usize,
    /// The file that is read; for a file in a pack, the pack's label joined with its name.
    pub path: PathBuf,
}

/// Where a file's bytes are.
enum Found {
    Disk(PathBuf),
    Packed(Arc<Pack>, Entry),
}

/// True while any game folder has a language set ([`set_language`]).
static LOCALIZED: AtomicBool = AtomicBool::new(false);
/// Bumped by every [`set_language`] that changes something.
static LANGUAGE_SERIAL: AtomicU64 = AtomicU64::new(0);
/// File kinds that may have a file per language: images and sounds.
const PER_LANGUAGE: [&str; 9] = ["png", "jpg", "jpeg", "webp", "ktx2", "wav", "ogg", "mp3", "flac"];

fn languages() -> &'static RwLock<Vec<(PathBuf, String)>> {
    static LANGUAGES: RwLock<Vec<(PathBuf, String)>> = RwLock::new(Vec::new());
    &LANGUAGES
}

/// Sets the player's language for the game folder `base` (decision 0683): from now on a read
/// of an image or sound `name.<ext>` there reads `name.<language>.<ext>` when it exists, else
/// `name.<primary subtag>.<ext>` (`pt` for `pt-BR`), else the file itself. An empty language,
/// or one that is not a tag of letters, digits and `-`, clears it. Loaders that cache files by
/// name compare [`language_serial`] to know when to read again.
pub fn set_language(base: &Path, language: &str) {
    let tag = language.trim();
    let valid =
        !tag.is_empty() && tag.len() <= 16 && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let base = normalize(base);
    let mut all = languages().write().unwrap_or_else(|e| e.into_inner());
    let before = all.iter().find(|(b, _)| *b == base).map(|(_, l)| l.clone());
    all.retain(|(b, _)| *b != base);
    if valid {
        all.push((base, tag.to_string()));
    }
    let after = valid.then(|| tag.to_string());
    if before != after {
        LANGUAGE_SERIAL.fetch_add(1, Ordering::AcqRel);
    }
    LOCALIZED.store(!all.is_empty(), Ordering::Release);
}

/// Changes each time a [`set_language`] changes a game folder's language.
pub fn language_serial() -> u64 {
    LANGUAGE_SERIAL.load(Ordering::Acquire)
}

/// Whether `path` is of a kind that may have a file per language (an image or a sound).
pub fn per_language_kind(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| PER_LANGUAGE.contains(&e.to_ascii_lowercase().as_str()))
}

/// The file of the player's language for an image or sound `path`, when one exists.
fn per_language(path: &Path) -> Option<(usize, Found)> {
    if !per_language_kind(path) {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    let wanted = normalize(path);
    let language = {
        let all = languages().read().unwrap_or_else(|e| e.into_inner());
        all.iter()
            .filter(|(b, _)| wanted.starts_with(b))
            .max_by_key(|(b, _)| b.components().count())
            .map(|(_, l)| l.clone())?
    };
    let primary = language.split('-').next().unwrap_or(&language).to_string();
    let mut tags = vec![language.clone()];
    if primary != language {
        tags.push(primary);
    }
    let raw_ext = path.extension()?.to_str()?;
    tags.into_iter().find_map(|tag| {
        // A file that already names this language is not looked up again.
        if stem.ends_with(&format!(".{tag}")) {
            return None;
        }
        let candidate = path.with_file_name(format!("{stem}.{tag}.{raw_ext}"));
        let (root, found) = locate_laid(&candidate);
        let here = match &found {
            Found::Disk(p) => p.is_file(),
            Found::Packed(..) => true,
        };
        here.then_some((root, found))
    })
}

/// Which root serves `path`: the file of the player's language when one is set and exists
/// (decision 0683), else the topmost laid folder that holds the same name, else the topmost
/// mounted pack that does, else the path itself. Looks at the disk only when a language is
/// set or something is laid over the path's game folder.
pub fn which(path: &Path) -> Origin {
    let (root, found) = locate(path);
    let path = match found {
        Found::Disk(p) => p,
        Found::Packed(pack, entry) => pack.label().join(entry.name),
    };
    Origin { root, path }
}

/// [`which`], keeping a packed file's pack and entry.
fn locate(path: &Path) -> (usize, Found) {
    if LOCALIZED.load(Ordering::Acquire)
        && let Some(found) = per_language(path)
    {
        return found;
    }
    locate_laid(path)
}

/// [`locate`] without the language's own files.
fn locate_laid(path: &Path) -> (usize, Found) {
    if !LAID.load(Ordering::Acquire) && !MOUNTED.load(Ordering::Acquire) {
        return (0, Found::Disk(path.to_path_buf()));
    }
    let wanted = normalize(path);
    if let Some((i, packs, laid)) = laid_file(&wanted) {
        return (1 + packs + i, laid);
    }
    match in_packs(&wanted) {
        Some((i, pack, entry)) => (1 + i, Found::Packed(pack, entry)),
        None => (0, Found::Disk(path.to_path_buf())),
    }
}

/// The topmost laid root's copy of `wanted`: (its index among the laid roots, the number of
/// packs mounted below the laid roots, where its bytes are).
fn laid_file(wanted: &Path) -> Option<(usize, usize, Found)> {
    if !LAID.load(Ordering::Acquire) {
        return None;
    }
    let all = table().read().unwrap_or_else(|e| e.into_inner());
    // The deepest game folder that holds the path decides (a game inside another's folder).
    let l = all
        .iter()
        .filter(|l| wanted.starts_with(&l.base))
        .max_by_key(|l| l.base.components().count())?;
    let rest = wanted.strip_prefix(&l.base).ok()?;
    for (i, layer) in l.over.iter().enumerate().rev() {
        let found = match layer {
            Layer::Folder(dir) => {
                let candidate = dir.join(rest);
                // A mod's file must be its own: a link is not followed (decision 0619).
                let here = if l.confined {
                    std::fs::symlink_metadata(&candidate).is_ok_and(|m| m.file_type().is_file())
                } else {
                    candidate.is_file()
                };
                here.then_some(Found::Disk(candidate))
            }
            Layer::Pack(p) => pack_name(rest)
                .and_then(|name| p.find(Kind::File, &name).cloned())
                .map(|e| Found::Packed(Arc::clone(p), e)),
        };
        if let Some(found) = found {
            return Some((i, packs_of(&l.base).len(), found));
        }
    }
    None
}

/// Why `path` may not be read: while mods are laid ([`lay_mods`]), a path outside every game
/// folder that has mods is refused.
fn allowed(path: &Path) -> std::io::Result<()> {
    if CONFINED.load(Ordering::Acquire) {
        let wanted = normalize(path);
        let all = table().read().unwrap_or_else(|e| e.into_inner());
        if !all.iter().any(|l| l.confined && wanted.starts_with(&l.base)) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!(
                    "mods.outside: {} is outside the game's files, and mods are on",
                    path.display()
                ),
            ));
        }
    }
    Ok(())
}

/// The file `path` is read from, or why it may not be read ([`allowed`]).
fn resolve(path: &Path) -> std::io::Result<Found> {
    allowed(path)?;
    Ok(locate(path).1)
}

/// The names of the files directly in a game's folder `dir`, from every root, sorted: what
/// `std::fs::read_dir` cannot say of a packed game (decision 0776). No such folder, or one that
/// may not be read while mods are laid: an empty list. Folders are not listed.
pub fn list(dir: &Path) -> Vec<String> {
    if allowed(dir).is_err() {
        return Vec::new();
    }
    let mut names = std::collections::BTreeSet::new();
    names_on_disk(dir, &mut names);
    if !LAID.load(Ordering::Acquire) && !MOUNTED.load(Ordering::Acquire) {
        return names.into_iter().collect();
    }
    let wanted = normalize(dir);
    if MOUNTED.load(Ordering::Acquire) {
        let all = mounts().read().unwrap_or_else(|e| e.into_inner());
        let deepest = all
            .iter()
            .filter(|m| wanted.starts_with(&m.base))
            .max_by_key(|m| m.base.components().count());
        if let Some(m) = deepest
            && let Ok(rest) = wanted.strip_prefix(&m.base)
        {
            for p in &m.packs {
                names_in_pack(p, rest, &mut names);
            }
        }
    }
    if LAID.load(Ordering::Acquire) {
        let all = table().read().unwrap_or_else(|e| e.into_inner());
        let deepest = all
            .iter()
            .filter(|l| wanted.starts_with(&l.base))
            .max_by_key(|l| l.base.components().count());
        if let Some(l) = deepest
            && let Ok(rest) = wanted.strip_prefix(&l.base)
        {
            for layer in &l.over {
                match layer {
                    Layer::Folder(over) => names_on_disk(&over.join(rest), &mut names),
                    Layer::Pack(p) => names_in_pack(p, rest, &mut names),
                }
            }
        }
    }
    names.into_iter().collect()
}

/// Adds the files directly in the disk folder `dir`. A link is listed too; a mod's is then
/// refused or passed over by the read.
fn names_on_disk(dir: &Path, names: &mut std::collections::BTreeSet<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    names.extend(
        entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| !t.is_dir()))
            .filter_map(|e| e.file_name().into_string().ok()),
    );
}

/// Adds the files directly in the folder `rest` of a pack (empty: its top).
fn names_in_pack(pack: &Pack, rest: &Path, names: &mut std::collections::BTreeSet<String>) {
    let folder = pack_name(rest);
    // Not the top, yet no name a pack could hold: nothing is there.
    if folder.is_none() && rest.components().next().is_some() {
        return;
    }
    names.extend(
        pack.entries()
            .iter()
            .filter(|e| e.kind == Kind::File)
            .filter_map(|e| match &folder {
                Some(f) => e.name.strip_prefix(f.as_str())?.strip_prefix('/'),
                None => Some(e.name.as_str()),
            })
            .filter(|n| !n.contains('/'))
            .map(str::to_string),
    );
}

/// Reads the game's own copy of a file: its packs, else its folder, never what is laid over
/// them. A mod is judged against this ([`own_exists`]), also while mods are laid.
pub fn own_read(path: &Path) -> std::io::Result<Vec<u8>> {
    match in_packs(&normalize(path)) {
        Some((_, pack, entry)) => pack.read(&entry),
        None => std::fs::read(path),
    }
}

/// Whether the game itself has this file, in its packs or its folder ([`own_read`]).
pub fn own_exists(path: &Path) -> bool {
    in_packs(&normalize(path)).is_some() || path.is_file()
}

/// Reads a whole game file.
pub fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    read_found(&resolve(path)?)
}

/// [`read`], or `None` when [`exists`] says the file is not there: one look at the disk for
/// both (decision 0961). Asking first opens a loose file twice on Windows, where opening is
/// most of the cost of a small file. An error is a file that is there and cannot be read.
pub fn read_if_there(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    // A name outside the game while mods are on does not exist, as `exists` answers it.
    let Ok(found) = resolve(path) else {
        return Ok(None);
    };
    match read_found(&found) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && matches!(found, Found::Disk(_)) => Ok(None),
        // Not a plain missing file: a folder of that name is no file, all else is the error.
        Err(e) => match &found {
            Found::Disk(p) if !p.is_file() => Ok(None),
            _ => Err(e),
        },
    }
}

/// The bytes of a file already located.
fn read_found(found: &Found) -> std::io::Result<Vec<u8>> {
    let path = match found {
        Found::Packed(pack, entry) => return pack.read(entry),
        Found::Disk(p) => p,
    };
    let _place = Place::take()?;
    let mut file = std::fs::File::open(path)?;
    // Sized from the file so the buffer is allocated once; a file that grows while it is read
    // still reads whole.
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut bytes = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Reads a whole game file as UTF-8 text.
pub fn read_to_string(path: &Path) -> std::io::Result<String> {
    String::from_utf8(read(path)?).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// A game file's size in bytes.
pub fn size(path: &Path) -> std::io::Result<u64> {
    match resolve(path)? {
        Found::Disk(p) => std::fs::metadata(p).map(|m| m.len()),
        Found::Packed(pack, entry) => Ok(pack.size_of(&entry)),
    }
}

/// Whether a game file exists in any root (and, while mods are laid, may be read).
pub fn exists(path: &Path) -> bool {
    match resolve(path) {
        Ok(Found::Disk(p)) => p.is_file(),
        Ok(Found::Packed(..)) => true,
        Err(_) => false,
    }
}

/// A game file held open, for streamed reads. A loose file holds one of the [`MAX_OPEN`]
/// places until it is dropped; a file in a pack is read whole (and checked) when opened.
pub struct OpenFile(Opened);

enum Opened {
    Disk { file: std::fs::File, _place: Place },
    Bytes(std::io::Cursor<Vec<u8>>),
}

impl Read for OpenFile {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match &mut self.0 {
            Opened::Disk { file, .. } => file.read(buf),
            Opened::Bytes(c) => c.read(buf),
        }
    }
}

impl Seek for OpenFile {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        match &mut self.0 {
            Opened::Disk { file, .. } => file.seek(pos),
            Opened::Bytes(c) => c.seek(pos),
        }
    }
}

impl OpenFile {
    /// The file's size in bytes.
    pub fn len(&self) -> std::io::Result<u64> {
        match &self.0 {
            Opened::Disk { file, .. } => file.metadata().map(|m| m.len()),
            Opened::Bytes(c) => Ok(c.get_ref().len() as u64),
        }
    }

    /// True for an empty file.
    pub fn is_empty(&self) -> std::io::Result<bool> {
        self.len().map(|n| n == 0)
    }
}

/// Opens a game file for streamed reading (music, long recordings).
pub fn open(path: &Path) -> std::io::Result<OpenFile> {
    let found = match resolve(path)? {
        Found::Packed(pack, entry) => {
            return Ok(OpenFile(Opened::Bytes(std::io::Cursor::new(pack.read(&entry)?))));
        }
        Found::Disk(p) => p,
    };
    let place = Place::take()?;
    let file = std::fs::File::open(found)?;
    Ok(OpenFile(Opened::Disk { file, _place: place }))
}

/// Files open through this module now.
pub fn open_count() -> usize {
    gate()
        .count
        .lock()
        .map(|c| *c)
        .unwrap_or_else(|e| *e.into_inner())
}

/// Counts open files; [`Place`] takes and gives back one.
struct Gate {
    count: Mutex<usize>,
    freed: Condvar,
}

fn gate() -> &'static Gate {
    static GATE: Gate = Gate {
        count: Mutex::new(0),
        freed: Condvar::new(),
    };
    &GATE
}

fn lock_count() -> MutexGuard<'static, usize> {
    gate().count.lock().unwrap_or_else(|e| e.into_inner())
}

/// One of the [`MAX_OPEN`] places, given back on drop.
struct Place;

impl Place {
    fn take() -> std::io::Result<Self> {
        let until = Instant::now() + OPEN_WAIT;
        let mut count = lock_count();
        while *count >= MAX_OPEN {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(std::io::Error::other(format!(
                    "more than {MAX_OPEN} game files open for {} s",
                    OPEN_WAIT.as_secs()
                )));
            }
            count = gate()
                .freed
                .wait_timeout(count, left)
                .map(|(c, _)| c)
                .unwrap_or_else(|e| e.into_inner().0);
        }
        *count += 1;
        Ok(Place)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut count = lock_count();
        *count = count.saturating_sub(1);
        drop(count);
        gate().freed.notify_one();
    }
}

/// A read asked for with [`read_later`].
pub struct PendingRead(Pending);

enum Pending {
    /// Done on the caller's thread (queue full or no reader thread); taken once.
    Done(Option<std::io::Result<Vec<u8>>>),
    Waiting(Receiver<std::io::Result<Vec<u8>>>),
}

impl PendingRead {
    /// The result once the read has finished, else `None`. Gives the result once.
    pub fn try_take(&mut self) -> Option<std::io::Result<Vec<u8>>> {
        match &mut self.0 {
            Pending::Done(result) => result.take(),
            Pending::Waiting(rx) => match rx.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(lost())),
            },
        }
    }

    /// Waits for the read to finish.
    pub fn wait(self) -> std::io::Result<Vec<u8>> {
        match self.0 {
            Pending::Done(result) => result.unwrap_or_else(|| Err(lost())),
            Pending::Waiting(rx) => rx.recv().unwrap_or_else(|_| Err(lost())),
        }
    }
}

fn lost() -> std::io::Error {
    std::io::Error::other("the read was already taken or its reader stopped")
}

struct Job {
    path: PathBuf,
    reply: SyncSender<std::io::Result<Vec<u8>>>,
}

/// The queue the reader threads take from; `None` when no reader thread could start.
fn queue() -> Option<&'static SyncSender<Job>> {
    static QUEUE: OnceLock<Option<SyncSender<Job>>> = OnceLock::new();
    static STARTED: AtomicUsize = AtomicUsize::new(0);
    QUEUE
        .get_or_init(|| {
            let (tx, rx) = sync_channel::<Job>(QUEUED_READS);
            // The readers share one receiver; the mutex is held only to take the next job.
            let rx = std::sync::Arc::new(Mutex::new(rx));
            for i in 0..READERS {
                let rx = std::sync::Arc::clone(&rx);
                let started = std::thread::Builder::new()
                    .name(format!("game-file-reader-{i}"))
                    .spawn(move || {
                        loop {
                            let job = {
                                let rx = rx.lock().unwrap_or_else(|e| e.into_inner());
                                rx.recv()
                            };
                            let Ok(job) = job else { return };
                            // The asker may have dropped its PendingRead: nothing to tell.
                            let _ = job.reply.send(read(&job.path));
                        }
                    });
                if started.is_ok() {
                    STARTED.fetch_add(1, Ordering::Relaxed);
                }
            }
            (STARTED.load(Ordering::Relaxed) > 0).then_some(tx)
        })
        .as_ref()
}

/// Reads a whole game file on a reader thread and returns at once. When the queue holds
/// [`QUEUED_READS`] reads already, or no reader thread could start, the read is done now.
pub fn read_later(path: PathBuf) -> PendingRead {
    let Some(tx) = queue() else {
        return PendingRead(Pending::Done(Some(read(&path))));
    };
    let (reply, rx) = sync_channel(1);
    match tx.try_send(Job { path, reply }) {
        Ok(()) => PendingRead(Pending::Waiting(rx)),
        Err(TrySendError::Full(job) | TrySendError::Disconnected(job)) => {
            PendingRead(Pending::Done(Some(read(&job.path))))
        }
    }
}

/// A path taken from the current folder when relative, with `.` dropped and `..` folded, so
/// two spellings of one file compare equal without asking the disk.
pub fn normalize(path: &Path) -> PathBuf {
    let joined;
    let path = if path.is_relative() {
        match std::env::current_dir() {
            Ok(dir) => {
                joined = dir.join(path);
                joined.as_path()
            }
            Err(_) => path,
        }
    } else {
        path
    };
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else {
                    out.push(part);
                }
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// `read_if_there` answers as `exists` then `read` do, for every kind of name.
    #[test]
    fn a_file_is_read_with_one_look_and_a_missing_one_is_none() {
        let dir = crate::temp_dir("files-if-there").unwrap();
        let game = dir.path().join("game");
        let over = dir.path().join("over");
        write(&game.join("a.tile"), "loose");
        write(&game.join("c.tile"), "own");
        write(&over.join("c.tile"), "laid");
        std::fs::create_dir_all(game.join("folder.tile")).unwrap();
        let mut w = crate::pack::Writer::new();
        w.file("b.tile", b"packed".to_vec()).unwrap();
        mount_memory(&game, "if-there-test", w.to_bytes(false)).unwrap();
        lay_over(&game, std::slice::from_ref(&over)).unwrap();
        for (name, want) in [
            ("a.tile", Some("loose")),
            ("b.tile", Some("packed")),
            ("c.tile", Some("laid")),
            ("none.tile", None),
            ("folder.tile", None),
            ("a.tile/inside.tile", None),
        ] {
            let path = game.join(name);
            let got = read_if_there(&path).unwrap();
            assert_eq!(got.as_deref(), want.map(str::as_bytes), "{name}");
            assert_eq!(exists(&path), want.is_some(), "{name}");
        }
        lay_over(&game, &[]).unwrap();
        unmount(&game);
    }

    #[test]
    fn a_folder_is_listed_from_every_root() {
        let dir = crate::temp_dir("files-list").unwrap();
        let game = dir.path().join("game");
        let over = dir.path().join("over");
        write(&game.join("strings/en.json"), "loose");
        write(&over.join("strings/fr.json"), "laid");
        write(&over.join("strings/deep/x.json"), "deeper");
        let mut w = crate::pack::Writer::new();
        for name in [
            "strings/de.json",
            "strings/en.json",
            "strings2/no.json",
            "top.json",
        ] {
            w.file(name, b"packed".to_vec()).unwrap();
        }
        assert_eq!(list(&game.join("strings")), ["en.json"]);
        mount_memory(&game, "list-test", w.to_bytes(false)).unwrap();
        lay_over(&game, std::slice::from_ref(&over)).unwrap();
        assert_eq!(list(&game.join("strings")), ["de.json", "en.json", "fr.json"]);
        assert_eq!(list(&game), ["top.json"]);
        assert!(list(&game.join("nothing")).is_empty());
        // The game's own copy is the pack's; what is laid over the game is not its own.
        assert_eq!(own_read(&game.join("strings/en.json")).unwrap(), b"packed");
        assert!(own_exists(&game.join("top.json")));
        assert!(exists(&game.join("strings/fr.json")) && !own_exists(&game.join("strings/fr.json")));
        lay_over(&game, &[]).unwrap();
        unmount(&game);
    }

    #[test]
    fn a_language_picks_its_own_images_and_sounds() {
        let dir = crate::temp_dir("files-language").unwrap();
        let game = dir.path().join("game");
        write(&game.join("ui/logo.png"), "logo");
        write(&game.join("ui/logo.ar.png"), "logo ar");
        write(&game.join("ui/logo.pt.png"), "logo pt");
        write(&game.join("voice/hello.ogg"), "hello");
        write(&game.join("voice/hello.ar.ogg"), "hello ar");
        write(&game.join("story.ar.json"), "not per language");
        write(&game.join("story.json"), "story");
        let serial = language_serial();
        set_language(&game, "ar");
        assert!(language_serial() > serial);
        assert_eq!(read_to_string(&game.join("ui/logo.png")).unwrap(), "logo ar");
        assert_eq!(read_to_string(&game.join("voice/hello.ogg")).unwrap(), "hello ar");
        assert_eq!(read_to_string(&game.join("story.json")).unwrap(), "story");
        assert_eq!(read_to_string(&game.join("ui/logo.ar.png")).unwrap(), "logo ar");
        // The primary subtag serves a regional tag; a language without its own file reads the file.
        set_language(&game, "pt-BR");
        assert_eq!(read_to_string(&game.join("ui/logo.png")).unwrap(), "logo pt");
        set_language(&game, "fr");
        assert_eq!(read_to_string(&game.join("ui/logo.png")).unwrap(), "logo");
        let before = language_serial();
        set_language(&game, "fr");
        assert_eq!(language_serial(), before, "the same language changes nothing");
        // Not a language tag: cleared, nothing outside the folder is reached.
        set_language(&game, "../x");
        assert_eq!(read_to_string(&game.join("ui/logo.png")).unwrap(), "logo");
        set_language(&game, "");
    }

    #[test]
    fn a_laid_folder_replaces_and_adds() {
        let dir = crate::temp_dir("files-lay-over").unwrap();
        let game = dir.path().join("game");
        let modded = dir.path().join("mod");
        let top = dir.path().join("top");
        write(&game.join("a.txt"), "game a");
        write(&game.join("sub/b.txt"), "game b");
        write(&modded.join("sub/b.txt"), "mod b");
        write(&modded.join("new.txt"), "mod new");
        write(&top.join("new.txt"), "top new");

        assert_eq!(read_to_string(&game.join("sub/b.txt")).unwrap(), "game b");
        lay_over(&game, &[modded.clone(), top.clone()]).unwrap();
        assert_eq!(roots(&game).len(), 3);
        assert_eq!(read_to_string(&game.join("a.txt")).unwrap(), "game a");
        assert_eq!(read_to_string(&game.join("sub/b.txt")).unwrap(), "mod b");
        assert_eq!(read_to_string(&game.join("sub/../new.txt")).unwrap(), "top new");
        assert_eq!(which(&game.join("a.txt")).root, 0);
        assert_eq!(which(&game.join("sub/b.txt")).root, 1);
        assert_eq!(which(&game.join("new.txt")).root, 2);
        assert!(exists(&game.join("new.txt")));
        assert_eq!(size(&game.join("sub/b.txt")).unwrap(), 5);

        lay_over(&game, &[]).unwrap();
        assert_eq!(read_to_string(&game.join("sub/b.txt")).unwrap(), "game b");
        assert!(!exists(&game.join("new.txt")));
        assert!(lay_over(&game, &[dir.path().join("missing")]).is_err());
    }

    #[test]
    fn a_mounted_pack_serves_its_files_under_laid_folders() {
        let dir = crate::temp_dir("files-pack").unwrap();
        let game = dir.path().join("game");
        let laid = dir.path().join("laid");
        write(&game.join("loose.txt"), "loose");
        write(&laid.join("sub/b.txt"), "laid b");
        let mut w = crate::pack::Writer::new();
        w.file("sub/b.txt", b"packed b".to_vec()).unwrap();
        w.file("only.txt", b"packed only".to_vec()).unwrap();
        w.prepared("files-test", "k1", b"made".to_vec()).unwrap();
        let pack = dir.path().join("game.pack");
        w.write(&pack, true).unwrap();

        assert!(!exists(&game.join("only.txt")));
        mount_pack(&game, &pack).unwrap();
        assert_eq!(read_to_string(&game.join("only.txt")).unwrap(), "packed only");
        assert_eq!(read_to_string(&game.join("sub/./b.txt")).unwrap(), "packed b");
        assert_eq!(
            read_to_string(&game.join("loose.txt")).unwrap(),
            "loose",
            "the folder is below"
        );
        assert_eq!(size(&game.join("only.txt")).unwrap(), 11);
        assert_eq!(which(&game.join("only.txt")).root, 1);
        let mut streamed = String::new();
        open(&game.join("only.txt"))
            .unwrap()
            .read_to_string(&mut streamed)
            .unwrap();
        assert_eq!(streamed, "packed only");
        assert_eq!(prepared("files-test", "k1").unwrap(), b"made");
        assert!(prepared("files-test", "k2").is_none());
        assert_eq!(read_later(game.join("only.txt")).wait().unwrap(), b"packed only");

        // A laid folder wins over the pack, and counts above it.
        lay_over(&game, std::slice::from_ref(&laid)).unwrap();
        assert_eq!(read_to_string(&game.join("sub/b.txt")).unwrap(), "laid b");
        assert_eq!(which(&game.join("sub/b.txt")).root, 2);
        assert_eq!(roots(&game).len(), 3);
        lay_over(&game, &[]).unwrap();

        // A memory pack over the file pack.
        let mut m = crate::pack::Writer::new();
        m.file("only.txt", b"memory".to_vec()).unwrap();
        mount_memory(&game, "test", m.to_bytes(false)).unwrap();
        assert_eq!(read_to_string(&game.join("only.txt")).unwrap(), "memory");
        assert_eq!(which(&game.join("only.txt")).root, 2);

        unmount(&game);
        assert!(!exists(&game.join("only.txt")));
        assert!(prepared("files-test", "k1").is_none());
        assert!(
            mount_memory(
                &game,
                "bad",
                b"not a pack at all, longer than a header .........".to_vec()
            )
            .is_err()
        );
    }

    #[test]
    fn a_laid_pack_serves_its_files_between_laid_folders() {
        let dir = crate::temp_dir("files-laid-pack").unwrap();
        let game = dir.path().join("game");
        let below = dir.path().join("below");
        let above = dir.path().join("above");
        write(&game.join("a.txt"), "game a");
        write(&game.join("b.txt"), "game b");
        write(&below.join("a.txt"), "below a");
        write(&above.join("c.txt"), "above c");
        let mut w = crate::pack::Writer::new();
        w.file("a.txt", b"pack a".to_vec()).unwrap();
        w.file("sub/new.txt", b"pack new".to_vec()).unwrap();
        w.file("c.txt", b"pack c".to_vec()).unwrap();
        let pack = Arc::new(Pack::from_bytes("mod", w.to_bytes(true)).unwrap());
        // Not confined here: confinement is process-wide and other tests read meanwhile
        // (`tests/mods_confined.rs` covers a confined pack).
        let layers = [
            Layer::Folder(below.clone()),
            Layer::Pack(Arc::clone(&pack)),
            Layer::Folder(above.clone()),
        ];
        lay(&game, &layers, false).unwrap();
        assert_eq!(read_to_string(&game.join("a.txt")).unwrap(), "pack a");
        assert_eq!(read_to_string(&game.join("b.txt")).unwrap(), "game b");
        assert_eq!(read_to_string(&game.join("c.txt")).unwrap(), "above c");
        assert_eq!(read_to_string(&game.join("sub/new.txt")).unwrap(), "pack new");
        assert_eq!(which(&game.join("a.txt")).root, 2);
        assert_eq!(which(&game.join("c.txt")).root, 3);
        assert_eq!(roots(&game)[2], Path::new("memory:mod"));
        assert_eq!(size(&game.join("sub/new.txt")).unwrap(), 8);
        lay(&game, &[], false).unwrap();
        assert!(!exists(&game.join("sub/new.txt")));
        assert_eq!(read_to_string(&game.join("a.txt")).unwrap(), "game a");
    }

    #[test]
    fn later_reads_arrive_and_places_come_back() {
        let dir = crate::temp_dir("files-later").unwrap();
        let file = dir.path().join("x.bin");
        std::fs::write(&file, [7u8; 1000]).unwrap();
        let pending: Vec<_> = (0..20).map(|_| read_later(file.clone())).collect();
        for p in pending {
            assert_eq!(p.wait().unwrap(), vec![7u8; 1000]);
        }
        let mut missing = read_later(dir.path().join("none"));
        let result = loop {
            if let Some(r) = missing.try_take() {
                break r;
            }
            std::thread::yield_now();
        };
        assert!(result.is_err());
        let held: Vec<_> = (0..3).map(|_| open(&file).unwrap()).collect();
        assert!(open_count() >= 3);
        assert_eq!(held[0].len().unwrap(), 1000);
    }

    #[test]
    fn normalize_folds_dots() {
        assert_eq!(normalize(Path::new("/x/./y/../z")), normalize(Path::new("/x/z")));
        assert!(normalize(Path::new("rel")).is_absolute());
    }
}
