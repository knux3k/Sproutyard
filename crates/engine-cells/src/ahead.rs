//! Cell files read and parsed ahead, off the frame (decision 0373, the pending part of WLD-11).
//!
//! After each run of the hook, cells one cell side beyond an anchor's `radius` that are not
//! loaded start a background read ([`Jobs::later`], decision 0716): the file is read through
//! the [`CellReader`] and parsed to a [`Scene`] on a background thread. When the tick later
//! asks for the cell, it takes that result instead of touching the disk, and waits for it if
//! it is not there yet. What a cell brings is fixed by the file at the asking tick either
//! way, so the state never depends on when a read finished; a file whose size or time
//! changed since its read is read again in the tick.
//!
//! Only while [`engine_jobs::background_work`] is on (the windowed and headset runs): headless
//! runs, tests and agents read in the asking tick as before, and never read a cell that is
//! not asked for.
//!
//! Ownership in C terms: [`Ahead`] lives in `CellCache` (a resource the world owns) and owns a
//! map from cell to an in-flight [`Later`], a handle to a heap slot the background thread
//! writes once. Dropping the handle drops the result when it comes. Nothing here is borrowed
//! across ticks; the background work owns its path and reader (a plain function pointer).

use crate::CellReader;
use crate::stream::ReadResult;
use engine_core::scene::{self, Scene};
use engine_jobs::{Jobs, Later};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Most reads started in one tick, so a jump of an anchor does not queue hundreds at once.
pub(crate) const STARTS_PER_TICK: usize = 32;
/// Most reads held at once (in flight or done and not yet asked for). One anchor's ring
/// one cell wide is far less; this bounds a world with many anchors.
pub(crate) const MAX_HELD: usize = 1024;

/// Size and modification time of a file when it was read; `None` when there was no file.
type Stamp = Option<(u64, SystemTime)>;

/// What a background read gives: the reader's answer, and for a file that was there, its
/// parse (errors as the text the event log carries).
pub(crate) struct Read {
    stamp: Stamp,
    pub(crate) result: ReadResult,
    pub(crate) parsed: Option<std::result::Result<Scene, String>>,
}

/// Background reads by cell, ordered by (x, z).
#[derive(Default)]
pub(crate) struct Ahead {
    reads: BTreeMap<(i32, i32), (PathBuf, Later<Read>)>,
}

/// Of the file that is read, which a mod may have laid over the game's. `None` for one in a
/// pack: a pack does not change while the game runs.
fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(engine_host::files::which(path).path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

fn read(path: &Path, reader: CellReader) -> Read {
    // Stamped before reading: a change after the stamp makes the tick read again, never use a
    // newer text under an older stamp unnoticed.
    let stamp = stamp(path);
    let result = (reader.0)(path);
    let parsed = match &result {
        ReadResult::Ready(text) => Some(scene::parse(text).map_err(|e| crate::stream::first_problem(&e))),
        _ => None,
    };
    Read {
        stamp,
        result,
        parsed,
    }
}

/// What [`Ahead::take`] found for a cell.
pub(crate) enum Taken {
    /// No read was started for it.
    None,
    /// A read whose file has not changed since; `waited` when the tick had to wait for it.
    Read { read: Read, waited: bool },
    /// The file changed after it was read: read it in the tick.
    Stale,
}

impl Ahead {
    /// Starts reads for the cells of `ring`, in `order` (nearest an anchor first, so the cells
    /// asked for soonest are read first), except those `skip` says need none; drops reads of
    /// cells no longer in `ring` (their results are thrown away when they come). Returns the
    /// number started.
    pub(crate) fn follow(
        &mut self,
        ring: &BTreeSet<(i32, i32)>,
        order: &[(i32, i32)],
        skip: impl Fn((i32, i32)) -> bool,
        path_of: impl Fn((i32, i32)) -> PathBuf,
        reader: CellReader,
    ) -> u64 {
        self.reads.retain(|c, _| ring.contains(c));
        let mut started = 0;
        for c in order {
            if started == STARTS_PER_TICK || self.reads.len() >= MAX_HELD {
                break;
            }
            if self.reads.contains_key(c) || skip(*c) {
                continue;
            }
            let path = path_of(*c);
            // The background work owns its own copy of the path (it outlives this call).
            let owned = path.clone();
            let later = Jobs::shared().later(move || read(&owned, reader));
            self.reads.insert(*c, (path, later));
            started += 1;
        }
        started as u64
    }

    /// The read of cell `c` at `path`, taken out: waits for it if it is still running.
    pub(crate) fn take(&mut self, c: (i32, i32), path: &Path) -> Taken {
        let Some((at, mut later)) = self.reads.remove(&c) else {
            return Taken::None;
        };
        if at != path {
            return Taken::None;
        }
        let waited = !later.is_done();
        let Some(read) = later.wait() else {
            return Taken::None;
        };
        if read.stamp != stamp(path) {
            return Taken::Stale;
        }
        Taken::Read { read, waited }
    }

    /// Reads held now.
    pub(crate) fn held(&self) -> usize {
        self.reads.len()
    }
}
