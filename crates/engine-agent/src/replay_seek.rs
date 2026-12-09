//! Snapshots beside a replay, and seeking in it (decision 0578, package NET-10).
//!
//! `replay_record` with `snapshot_every` keeps the world as a save file every that many ticks
//! in a folder beside the replay (`lap.replay.json` gets `lap.replay.snapshots/`): one
//! `t<tick>.msave` per snapshot and `index.json`. The count and the bytes are bounded; past
//! either, the oldest are thinned first ([`thin_pick`]). `replay_seek` restores the newest
//! snapshot at or before a tick, checks its hash, and steps the rest of the way.
//!
//! Ownership: a [`Snapshotter`] owns its folder path and the list of entries (one `Vec`); each
//! snapshot is built and written on the caller's thread and then dropped, so memory stays one
//! snapshot whatever the run's length. [`seek`] borrows the agent and returns plain data.

use crate::replay::{self, ReplayFile};
use crate::{Agent, Op, codes, op, write_atomic};
use engine_core::Registry;
use engine_core::{Diagnostic, Errors, Sim};
use engine_save::{Pending, SaveFile, SaveInfo};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Format tag of `index.json`.
pub const FORMAT: &str = "sproutyard.replay_snapshots";
/// The index file in a snapshot folder.
pub const INDEX: &str = "index.json";
/// Snapshots kept by default.
pub const DEFAULT_MAX: usize = 64;
/// Most snapshots a folder may hold.
pub const MAX_COUNT: usize = 1024;
/// Bytes kept by default, all snapshots together.
pub const DEFAULT_BYTES: u64 = 64 * 1024 * 1024;
/// Most bytes a folder may hold.
pub const MAX_BYTES: u64 = 1024 * 1024 * 1024;
/// Largest index read.
const INDEX_MAX: u64 = 1024 * 1024;

/// One snapshot of the index.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub tick: u64,
    /// File name in the folder, `t<tick, 12 digits>.msave`.
    pub file: String,
    pub bytes: u64,
    /// `state_hash` of the world at `tick`: a restore must give it back.
    pub state_hash: String,
}

/// `index.json` of a snapshot folder.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Index {
    pub format: String,
    pub version: u32,
    /// The replay's final hash: snapshots of another recording are not used.
    pub replay_hash: String,
    /// Ticks between snapshots as recorded (thinning widens the gaps).
    pub every: u64,
    /// Oldest first.
    pub entries: Vec<Entry>,
}

/// The snapshot folder of the replay at `path`: `x.replay.json` -> `x.replay.snapshots`.
pub fn folder_of(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = name.strip_suffix(".json").unwrap_or(&name);
    path.with_file_name(format!("{stem}.snapshots"))
}

fn file_name(tick: u64) -> String {
    format!("t{tick:012}.{}", engine_save::store::EXT)
}

/// A name this module writes: nothing else in a folder is read or removed.
fn is_ours(name: &str) -> bool {
    name.strip_prefix('t')
        .and_then(|r| r.strip_suffix(".msave"))
        .is_some_and(|d| d.len() == 12 && d.bytes().all(|b| b.is_ascii_digit()))
}

/// Which entry to drop when over a bound. Gaps (an entry's tick minus the one before it, tick
/// 0 before the first) are kept like a binary counter: the oldest entry whose gap equals the
/// next one and whose older gap is at least twice as wide goes, so two equal gaps become one
/// twice as wide. The gaps then never shrink towards the start: old snapshots are thinned
/// first and the end of the run stays dense. With no such entry the oldest goes. Never the
/// newest.
pub fn thin_pick(ticks: &[u64]) -> Option<usize> {
    if ticks.len() < 2 {
        return None;
    }
    let gap = |i: usize| ticks[i] - if i == 0 { 0 } else { ticks[i - 1] };
    let merge = (0..ticks.len() - 1).find(|&i| gap(i) == gap(i + 1) && (i == 0 || gap(i - 1) >= 2 * gap(i)));
    Some(merge.unwrap_or(0))
}

/// Bounds of a snapshot folder.
#[derive(Debug, Clone, Copy)]
pub struct Bounds {
    pub every: u64,
    pub max_count: usize,
    pub max_bytes: u64,
}

/// Writes snapshots while a run records. Call [`Snapshotter::after_step`] after every tick and
/// [`Snapshotter::finish`] at the end.
pub struct Snapshotter {
    dir: PathBuf,
    shown: String,
    bounds: Bounds,
    registry: Registry,
    entries: Vec<Entry>,
    bytes: u64,
}

impl Snapshotter {
    /// Starts a folder at `dir` (`shown` is its name in messages), removing the snapshots and
    /// index a previous recording left there.
    pub fn new(engine: &crate::Engine, dir: PathBuf, shown: String, bounds: Bounds) -> Result<Self, Errors> {
        let io = |e: std::io::Error| io_error(&shown, e);
        std::fs::create_dir_all(&dir).map_err(io)?;
        for entry in std::fs::read_dir(&dir).map_err(io)?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == INDEX || is_ours(&name) {
                std::fs::remove_file(entry.path()).map_err(io)?;
            }
        }
        Ok(Self {
            dir,
            shown,
            bounds,
            registry: engine_core::module::registry_with(&engine.modules()),
            entries: Vec::new(),
            bytes: 0,
        })
    }

    /// Takes a snapshot when the tick just finished is a multiple of `every`.
    pub fn after_step(&mut self, sim: &mut Sim) -> Result<(), Errors> {
        let tick = sim.tick();
        if tick == 0 || !tick.is_multiple_of(self.bounds.every) {
            return Ok(());
        }
        let info = SaveInfo {
            label: "replay snapshot".into(),
            meta: serde_json::Value::Null,
        };
        // A fixed save time keeps the same run's files byte for byte equal.
        let file = Pending::capture(sim, info).into_file(&self.registry, 0)?;
        let bytes = file.to_bytes()?;
        let name = file_name(tick);
        let shown = format!("{}/{name}", self.shown);
        write_atomic(&self.dir.join(&name), &shown, &bytes)?;
        let len = bytes.len() as u64;
        self.bytes += len;
        self.entries.push(Entry {
            tick,
            file: name,
            bytes: len,
            state_hash: sim.state_hash(),
        });
        self.thin()
    }

    fn thin(&mut self) -> Result<(), Errors> {
        while self.entries.len() > self.bounds.max_count || self.bytes > self.bounds.max_bytes {
            let ticks: Vec<u64> = self.entries.iter().map(|e| e.tick).collect();
            let Some(i) = thin_pick(&ticks) else {
                break; // one snapshot larger than the byte bound stays: it is the newest
            };
            let gone = self.entries.remove(i);
            self.bytes -= gone.bytes;
            std::fs::remove_file(self.dir.join(&gone.file)).map_err(|e| io_error(&self.shown, e))?;
        }
        Ok(())
    }

    /// Writes the index; `replay_hash` is the replay's final hash.
    pub fn finish(self, replay_hash: &str) -> Result<Index, Errors> {
        let index = Index {
            format: FORMAT.into(),
            version: 1,
            replay_hash: replay_hash.into(),
            every: self.bounds.every,
            entries: self.entries,
        };
        let text = serde_json::to_string_pretty(&index).unwrap_or_default() + "\n";
        let shown = format!("{}/{INDEX}", self.shown);
        write_atomic(&self.dir.join(INDEX), &shown, text.as_bytes())?;
        Ok(index)
    }
}

fn io_error(shown: &str, e: std::io::Error) -> Errors {
    Diagnostic::error(
        engine_core::error::codes::IO_WRITE,
        format!("cannot write the snapshots in {shown}: {e}"),
    )
    .file(shown)
    .into()
}

/// Checks the `snapshot_*` inputs of `replay_record`.
pub fn bounds(
    every: u64,
    max_count: Option<usize>,
    max_bytes: Option<u64>,
    shown: &str,
) -> Result<Bounds, Errors> {
    let bad = |m: String, fix: &str| -> Errors {
        Diagnostic::error(codes::BAD_INPUT, m).file(shown).fix(fix).into()
    };
    let max_count = max_count.unwrap_or(DEFAULT_MAX);
    let max_bytes = max_bytes.unwrap_or(DEFAULT_BYTES);
    if every == 0 {
        return Err(bad(
            "snapshot_every is 0".into(),
            "give the ticks between snapshots, e.g. 3600",
        ));
    }
    if !(1..=MAX_COUNT).contains(&max_count) {
        return Err(bad(
            format!("snapshot_max is {max_count}; give 1 to {MAX_COUNT}"),
            "keep fewer snapshots",
        ));
    }
    if !(1..=MAX_BYTES).contains(&max_bytes) {
        return Err(bad(
            format!("snapshot_bytes is {max_bytes}; give 1 to {MAX_BYTES}"),
            "keep fewer bytes",
        ));
    }
    Ok(Bounds {
        every,
        max_count,
        max_bytes,
    })
}

/// Reads `index.json` of `dir`. Never panics on any content.
pub fn read_index(dir: &Path, shown: &str) -> Result<Index, String> {
    let path = dir.join(INDEX);
    let size = std::fs::metadata(&path)
        .map_err(|e| format!("{shown}: {e}"))?
        .len();
    if size > INDEX_MAX {
        return Err(format!("{shown}/{INDEX} is over {INDEX_MAX} bytes"));
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{shown}/{INDEX}: {e}"))?;
    let index: Index = serde_json::from_str(&text).map_err(|e| format!("{shown}/{INDEX}: {e}"))?;
    if index.format != FORMAT || index.version != 1 {
        return Err(format!("{shown}/{INDEX} is not a version 1 {FORMAT} file"));
    }
    if index.entries.len() > MAX_COUNT || index.entries.iter().any(|e| !is_ours(&e.file)) {
        return Err(format!(
            "{shown}/{INDEX} lists more than {MAX_COUNT} snapshots or a foreign file"
        ));
    }
    Ok(index)
}

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "replay_seek",
        "Reach a tick of a replay file fast: restore the newest snapshot `replay_record` kept at or before it (checked by hash), then step the rest. Returns the state hash at the tick, the snapshot used and the time taken; with `keep`, the world stays as a live session. Stepping back is seeking to an earlier tick.",
        true,
        seek_op,
    )]
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SeekInput {
    /// The replay file, relative to the project root.
    pub path: String,
    /// The tick to reach (0 to the replay's length).
    pub tick: u64,
    /// Keep the world as a live session (its id is in the answer).
    #[serde(default)]
    pub keep: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct SeekOutput {
    pub tick: u64,
    pub state_hash: String,
    /// Tick of the snapshot the seek started from (0: the scene itself).
    pub from_tick: u64,
    /// Ticks stepped after the restore.
    pub stepped: u64,
    /// Snapshots the folder holds.
    pub snapshots: usize,
    /// Wall time of the whole seek, in milliseconds.
    pub ms: f64,
    pub session: Option<String>,
    /// Why a snapshot was passed over.
    pub notes: Vec<String>,
}

/// A loaded world at `from`, from the snapshot `entry` (checked by hash) or the scene.
fn start_at(agent: &Agent, file: &ReplayFile, dir: &Path, entry: Option<&Entry>) -> Result<Sim, String> {
    let mut sim = agent
        .load_sim(&file.scene, file.seed)
        .map_err(|e| e.to_string())?;
    let Some(entry) = entry else {
        if !file.inputs.is_empty() {
            engine_input::feed(&mut sim.world, &file.inputs).map_err(|e| e.to_string())?;
        }
        return Ok(sim);
    };
    let bytes = std::fs::read(dir.join(&entry.file)).map_err(|e| format!("{}: {e}", entry.file))?;
    let save = SaveFile::from_bytes(&bytes).map_err(|e| format!("{}: {e}", entry.file))?;
    let loaded = engine_save::restore(&mut sim, save).map_err(|e| format!("{}: {e}", entry.file))?;
    if !loaded.exact {
        return Err(format!(
            "{}: module state was not restored, so the run would not continue exactly",
            entry.file
        ));
    }
    if sim.state_hash() != entry.state_hash {
        return Err(format!(
            "{}: the restored world's hash is not the recorded one",
            entry.file
        ));
    }
    Ok(sim)
}

fn seek_op(agent: &mut Agent, input: SeekInput) -> Result<SeekOutput, Errors> {
    let started = Instant::now();
    let path = agent.resolve(&input.path)?;
    let file = ReplayFile::read(&path, &input.path)?;
    if input.tick > file.ticks {
        return Err(Diagnostic::error(
            codes::BAD_INPUT,
            format!("tick {} is past the replay's end ({})", input.tick, file.ticks),
        )
        .file(&input.path)
        .fix(format!("give 0 to {}", file.ticks))
        .into());
    }
    let dir = folder_of(&path);
    let shown = folder_of(Path::new(&input.path))
        .to_string_lossy()
        .replace('\\', "/");
    let mut notes = Vec::new();
    let entries = if dir.is_dir() {
        match read_index(&dir, &shown) {
            Ok(i) if i.replay_hash == file.state_hash => i.entries,
            Ok(_) => {
                notes.push(format!("{shown} belongs to another recording: not used"));
                Vec::new()
            }
            Err(e) => {
                notes.push(e);
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };
    // Newest usable snapshot first, then the scene itself.
    let mut candidates: Vec<Option<&Entry>> = entries
        .iter()
        .rev()
        .filter(|e| e.tick <= input.tick)
        .map(Some)
        .collect();
    candidates.push(None);
    let mut sim = None;
    for c in candidates {
        match start_at(agent, &file, &dir, c) {
            Ok(s) => {
                sim = Some(s);
                break;
            }
            Err(e) if c.is_some() => notes.push(e),
            Err(e) => {
                return Err(Diagnostic::error(replay::errors::FILE, e)
                    .file(&input.path)
                    .into());
            }
        }
    }
    let Some(mut sim) = sim else {
        return Err(Errors::default());
    };
    let from_tick = sim.tick();
    while sim.tick() < input.tick {
        sim.step();
    }
    let state_hash = sim.state_hash();
    let session = input.keep.then(|| {
        crate::session::insert(
            agent,
            &file.scene,
            file.seed,
            sim,
            format!("seeked {} to tick {}", input.path, input.tick),
        )
    });
    notes.truncate(8);
    Ok(SeekOutput {
        tick: input.tick,
        state_hash,
        from_tick,
        stepped: input.tick - from_tick,
        snapshots: entries.len(),
        ms: started.elapsed().as_secs_f64() * 1000.0,
        session,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thinning_takes_old_snapshots_first_and_keeps_the_newest() {
        let mut ticks: Vec<u64> = (1..=8).map(|i| i * 100).collect();
        // Bound of 5: three thinned.
        while ticks.len() > 5 {
            let i = thin_pick(&ticks).unwrap();
            ticks.remove(i);
        }
        assert_eq!(ticks, vec![400, 500, 600, 700, 800]);
        assert_eq!(thin_pick(&[100]), None);
        assert_eq!(thin_pick(&[]), None);
    }

    #[test]
    fn folder_names() {
        assert_eq!(
            folder_of(Path::new("replays/lap.replay.json")),
            PathBuf::from("replays/lap.replay.snapshots")
        );
        assert!(is_ours("t000000003600.msave"));
        assert!(!is_ours("t3600.msave"));
        assert!(!is_ours("../t000000003600.msave"));
        assert!(!is_ours("index.json"));
    }
}
