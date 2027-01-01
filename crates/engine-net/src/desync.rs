//! Desync reports (decision 0575, package NET-8).
//!
//! A session's hash checks say *that* two peers disagree; a report says *where*. Each peer
//! that wants reports keeps a [`DesyncRecorder`]: a snapshot at each of its last few hash
//! ticks (checkpoints) and the frames since the oldest. When a hash check fails at tick `T`
//! (the host's [`SessionEvent::Desync`](crate::SessionEvent::Desync), a client's
//! [`SessionEvent::Desynced`](crate::SessionEvent::Desynced)), the peer makes a
//! [`DesyncBundle`]: the checkpoint before `T` (the last tick the peers agreed on), the frames
//! from there to `T`, its own state at `T`, and a hash per component type at every tick in
//! between. The per-tick hashes come from running those frames again from the checkpoint on
//! the peer's own sim, which is then put back where it was: the re-run uses the peer's own
//! code, so a difference in code or platform shows at the tick it first acts.
//!
//! [`compare`] reads two bundles of one desync (any two peers) and names the first tick whose
//! type hashes differ, the types that differ there, and the entity, component and field
//! differences at `T` (`state_diff`, package TLS-5), those types first.
//!
//! Memory: the recorder owns its checkpoints (one encoded snapshot each, `keep` of them) and
//! the frames since the oldest; nothing is kept when no checkpoint is. Bundles are bounded by
//! [`MAX_BUNDLE`]; the folder that holds them is the caller's (the `net_simulate` operation and
//! `sproutyard netplay` keep the newest few).

use crate::lockstep::{Frame, LockstepConfig, decode_frame, encode_frame};
use crate::sim::{apply_frame, decode_snapshot, encode_snapshot, restore_snapshot};
use crate::wire::{Reader, Writer};
use engine_core::module::Modules;
use engine_core::state_diff;
use engine_core::{Sim, SimSnapshot};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// First bytes of a bundle file.
pub const BUNDLE_MAGIC: &[u8; 8] = b"SYDESYNC";
/// Bundle format version; a reader refuses another one with a message that names both.
/// 2: frames carry stream values (decision 0812).
pub const BUNDLE_VERSION: u16 = 2;
/// Largest bundle written or read (64 MiB). Part of the format: a reader refuses more.
pub const MAX_BUNDLE: usize = 64 << 20;
/// Checkpoints a recorder keeps by default: at the default hash interval of 60 ticks, four
/// seconds for the news of a desync to come back from the host.
pub const DEFAULT_KEEP: usize = 4;
/// Most frames a recorder holds, whatever the hash interval (a session that hashes rarely
/// keeps only the newest part of its window).
const MAX_FRAMES: usize = 1 << 18;
/// Most component and resource types per tick a bundle may name.
const MAX_TYPES: usize = 1 << 16;
/// Differences gathered at the mismatch tick before ordering (the counts cover all).
const GATHER: usize = 4096;
/// Pseudo-type of a row for the tick counter and random generator.
pub const CLOCK: &str = state_diff::CLOCK;
/// Prefix of a row's pseudo-type for a module's runtime state (`module:<name>`).
pub const MODULE_PREFIX: &str = "module:";

struct Checkpoint {
    tick: u64,
    /// The live state hash at `tick`, as the session compared it.
    hash: String,
    /// [`encode_snapshot`] bytes.
    snapshot: Vec<u8>,
}

/// Keeps what a desync report needs, on one peer. Call [`DesyncRecorder::frame`] with every
/// frame the sim runs, [`DesyncRecorder::start`] once where the session starts, and
/// [`DesyncRecorder::checkpoint`] at every hash tick.
pub struct DesyncRecorder {
    keep: usize,
    checkpoints: VecDeque<Checkpoint>,
    frames: VecDeque<Frame>,
}

impl DesyncRecorder {
    /// A recorder that keeps `keep` checkpoints (at least 2: the one before the desync and
    /// the one at it).
    pub fn new(keep: usize) -> Self {
        Self {
            keep: keep.max(2),
            checkpoints: VecDeque::new(),
            frames: VecDeque::new(),
        }
    }

    /// A frame the sim has just run. Frames before the first checkpoint are not kept: no
    /// report can start before it.
    pub fn frame(&mut self, frame: Frame) {
        if self.checkpoints.is_empty() {
            return;
        }
        self.frames.push_back(frame);
        while self.frames.len() > MAX_FRAMES {
            self.frames.pop_front();
        }
    }

    /// The sim where this peer's session starts (the shared scene, or the snapshot it was
    /// welcomed with): the checkpoint a desync at the first hash tick goes back to.
    ///
    /// Again after a welcome in the middle (a resync, or the session going back, decision
    /// 0819): what was kept does not lead to this state and is let go.
    pub fn start(&mut self, sim: &mut Sim) {
        self.checkpoints.clear();
        self.frames.clear();
        let h = sim.state_hash();
        self.checkpoint(sim, &h);
    }

    /// The sim at a hash tick, after stepping, with the hash the session sent or compared.
    pub fn checkpoint(&mut self, sim: &mut Sim, hash: &str) {
        self.checkpoints.push_back(Checkpoint {
            tick: sim.tick(),
            hash: hash.to_string(),
            snapshot: encode_snapshot(sim),
        });
        while self.checkpoints.len() > self.keep {
            self.checkpoints.pop_front();
        }
        if let Some(oldest) = self.checkpoints.front().map(|c| c.tick) {
            while self.frames.front().is_some_and(|f| f.tick < oldest) {
                self.frames.pop_front();
            }
        }
    }

    /// The bundle for a desync at `tick` (a hash tick this recorder kept), as peer `slot`.
    /// Runs the kept frames again from the checkpoint before `tick` on `sim`, then restores
    /// `sim` to the state it had, checked by hash. Fails with a sentence when the window is
    /// gone (the news came too late for `keep`) or the bundle would pass [`MAX_BUNDLE`].
    pub fn bundle(
        &self,
        sim: &mut Sim,
        cfg: &LockstepConfig,
        slot: u8,
        tick: u64,
    ) -> Result<DesyncBundle, String> {
        let Some(at) = self.checkpoints.iter().find(|c| c.tick == tick) else {
            return Err(format!(
                "no checkpoint at tick {tick}: the report came after the window of {} checkpoints",
                self.keep
            ));
        };
        let Some(agreed) = self.checkpoints.iter().rev().find(|c| c.tick < tick) else {
            return Err(format!("no checkpoint before tick {tick} is kept"));
        };
        let frames: Vec<&Frame> = self
            .frames
            .iter()
            .filter(|f| f.tick >= agreed.tick && f.tick < tick)
            .collect();
        let contiguous = frames.len() as u64 == tick - agreed.tick
            && frames.iter().zip(agreed.tick..).all(|(f, t)| f.tick == t);
        if !contiguous {
            return Err(format!(
                "the frames from tick {} to {tick} are not all kept",
                agreed.tick
            ));
        }
        let now_hash = sim.state_hash();
        let now = encode_snapshot(sim);
        let replayed = replay(sim, cfg, &agreed.snapshot, &frames);
        // Put the live sim back before looking at the result: a failed replay must not leave
        // the session in the past.
        if !restore_snapshot(sim, &now) || sim.state_hash() != now_hash {
            return Err("the sim could not be put back after the replay".into());
        }
        let (types, rows, replay_hash) = replayed?;
        // The recorder keeps its checkpoints and frames for later reports (another slot may
        // report the same tick), so the bundle takes copies.
        let b = DesyncBundle {
            slot,
            agreed_tick: agreed.tick,
            tick,
            hash: at.hash.clone(),
            replayed_same: replay_hash == at.hash,
            actions: cfg.actions.clone(),
            agreed: agreed.snapshot.clone(),
            state: at.snapshot.clone(),
            frames: frames.into_iter().cloned().collect(),
            types,
            rows,
        };
        let size = b.encoded_len();
        if size > MAX_BUNDLE {
            return Err(format!(
                "the bundle would be {size} bytes, over the {MAX_BUNDLE} limit"
            ));
        }
        Ok(b)
    }
}

/// Per-tick type hashes of a replay: the type table, the rows, and the hash at the end.
type Replay = (Vec<String>, Vec<TickRow>, String);

/// Runs `frames` from `start` on `sim`, recording a hash per type after every step.
fn replay(sim: &mut Sim, cfg: &LockstepConfig, start: &[u8], frames: &[&Frame]) -> Result<Replay, String> {
    if !restore_snapshot(sim, start) {
        return Err("the agreed checkpoint could not be restored".into());
    }
    let mut table: BTreeMap<String, usize> = BTreeMap::new();
    let mut rows = Vec::with_capacity(frames.len());
    for f in frames {
        apply_frame(sim, cfg, f).map_err(|e| e.to_string())?;
        sim.step();
        let snap = sim.save_state();
        let mut row = TickRow {
            tick: sim.tick(),
            hashes: Vec::new(),
        };
        for (name, h) in row_hashes(&snap)? {
            let next = table.len();
            let i = *table.entry(name).or_insert(next);
            if i >= MAX_TYPES {
                return Err(format!("more than {MAX_TYPES} types in one state"));
            }
            if row.hashes.len() <= i {
                row.hashes.resize(i + 1, 0);
            }
            row.hashes[i] = h;
        }
        rows.push(row);
    }
    let mut types = vec![String::new(); table.len()];
    for (name, i) in table {
        types[i] = name;
    }
    Ok((types, rows, sim.state_hash()))
}

/// FNV-1a: a small stable hash for module bytes (not a security boundary; equal input,
/// equal output on every platform).
fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// A hash per type of one state, plus the clock and each module's state. A hash of 0 never
/// comes out of a real type (0 stands for "absent" in a row), so 0 is bumped to 1.
fn row_hashes(snap: &SimSnapshot) -> Result<Vec<(String, u64)>, String> {
    let nonzero = |h: u64| h.max(1);
    let mut out: Vec<(String, u64)> = state_diff::type_hashes(snap)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|t| {
            let h = u64::from_str_radix(&t.hash, 16).unwrap_or(1);
            (t.name, nonzero(h))
        })
        .collect();
    out.push((CLOCK.to_string(), nonzero(fnv(&snap.rng.to_le_bytes()))));
    for (name, bytes) in &snap.modules {
        out.push((format!("{MODULE_PREFIX}{name}"), nonzero(fnv(bytes))));
    }
    Ok(out)
}

/// One replayed tick: a hash per type, by index into [`DesyncBundle::types`] (0: absent).
#[derive(Clone, Debug, PartialEq)]
pub struct TickRow {
    /// The sim's tick after the step.
    pub tick: u64,
    pub hashes: Vec<u64>,
}

/// What one peer kept about one desync. Written as one file by [`DesyncBundle::encode`].
#[derive(Clone, Debug, PartialEq)]
pub struct DesyncBundle {
    /// The peer's slot (0 the host, [`crate::lockstep::WATCHER_SLOT`] a watcher).
    pub slot: u8,
    /// The checkpoint the replay starts from: the last hash tick before `tick`.
    pub agreed_tick: u64,
    /// The hash tick that differed.
    pub tick: u64,
    /// This peer's live state hash at `tick`.
    pub hash: String,
    /// The replay ended on `hash`: the peer reproduces itself. False points at something
    /// that is not a function of the inputs on this peer (a clock, a thread, an address).
    pub replayed_same: bool,
    /// The session's action list (frame inputs are indexes into it).
    pub actions: Vec<String>,
    /// [`encode_snapshot`] bytes at `agreed_tick`.
    pub agreed: Vec<u8>,
    /// [`encode_snapshot`] bytes at `tick`, the live state.
    pub state: Vec<u8>,
    /// Frames `agreed_tick .. tick`.
    pub frames: Vec<Frame>,
    /// Type names of the rows (components, resources, [`CLOCK`], `module:<name>`).
    pub types: Vec<String>,
    /// One row per tick `agreed_tick + 1 ..= tick`, from the replay.
    pub rows: Vec<TickRow>,
}

impl DesyncBundle {
    fn write(&self) -> Writer {
        let mut w = Writer::new();
        w.raw(BUNDLE_MAGIC).u16(BUNDLE_VERSION);
        w.u8(self.slot).u64(self.agreed_tick).u64(self.tick);
        w.bytes(self.hash.as_bytes()).u8(u8::from(self.replayed_same));
        w.u32(self.actions.len() as u32);
        for a in &self.actions {
            w.bytes(a.as_bytes());
        }
        w.bytes(&self.agreed).bytes(&self.state);
        w.u32(self.frames.len() as u32);
        for f in &self.frames {
            w.u64(f.tick);
            encode_frame(&mut w, f);
        }
        w.u32(self.types.len() as u32);
        for t in &self.types {
            w.bytes(t.as_bytes());
        }
        w.u32(self.rows.len() as u32);
        for r in &self.rows {
            w.u64(r.tick).u32(r.hashes.len() as u32);
            for h in &r.hashes {
                w.u64(*h);
            }
        }
        w
    }

    fn encoded_len(&self) -> usize {
        self.write().len()
    }

    /// The bundle as file bytes.
    pub fn encode(&self) -> Vec<u8> {
        self.write().buf
    }

    /// Reads file bytes. Hostile input never panics: a sentence says what is wrong.
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_BUNDLE {
            return Err(format!(
                "{} bytes, over the {MAX_BUNDLE} byte limit of a bundle",
                bytes.len()
            ));
        }
        let Some(rest) = bytes.strip_prefix(BUNDLE_MAGIC.as_slice()) else {
            return Err("not a desync bundle (no SYDESYNC header)".into());
        };
        let mut r = Reader::new(rest);
        let version = r.u16().ok_or("cut short after the header")?;
        if version != BUNDLE_VERSION {
            return Err(format!(
                "bundle format {version}; this engine reads format {BUNDLE_VERSION}"
            ));
        }
        read_body(&mut r).ok_or_else(|| "cut short or malformed".to_string())
    }
}

fn text(r: &mut Reader) -> Option<String> {
    String::from_utf8(r.bytes()?.to_vec()).ok()
}

fn read_body(r: &mut Reader) -> Option<DesyncBundle> {
    let slot = r.u8()?;
    let agreed_tick = r.u64()?;
    let tick = r.u64()?;
    let hash = text(r)?;
    let replayed_same = r.u8()? == 1;
    // Counts come from the file: never reserve by them, every item reads at least a byte.
    let mut actions = Vec::new();
    for _ in 0..r.u32()? {
        actions.push(text(r)?);
    }
    let agreed = r.bytes()?.to_vec();
    let state = r.bytes()?.to_vec();
    let mut frames = Vec::new();
    for _ in 0..r.u32()? {
        let t = r.u64()?;
        frames.push(decode_frame(r, t)?);
    }
    let mut types = Vec::new();
    for _ in 0..r.u32()? {
        types.push(text(r)?);
    }
    let mut rows = Vec::new();
    for _ in 0..r.u32()? {
        let t = r.u64()?;
        let n = r.u32()? as usize;
        if n > types.len() {
            return None;
        }
        let mut hashes = Vec::with_capacity(n); // bounded by the type table just read
        for _ in 0..n {
            hashes.push(r.u64()?);
        }
        rows.push(TickRow { tick: t, hashes });
    }
    if !r.is_done() || agreed_tick >= tick {
        return None;
    }
    Some(DesyncBundle {
        slot,
        agreed_tick,
        tick,
        hash,
        replayed_same,
        actions,
        agreed,
        state,
        frames,
        types,
        rows,
    })
}

/// A field that differs at the failed tick (`state_diff`'s difference, with a schema).
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct DesyncField {
    pub entity: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub component: String,
    pub field: String,
    pub a: Option<Value>,
    pub b: Option<Value>,
}

/// The answer of [`compare`] (fields explained in the `sproutyard-multiplayer` page
/// `desync.md`; the schema keeps no notes to spare the tool listing).
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct DesyncReport {
    /// Slots of bundle `a` and `b`.
    pub slots: (u8, u8),
    /// The hash tick that failed.
    pub tick: u64,
    pub last_equal_tick: Option<u64>,
    /// First tick whose type hashes differ.
    pub first_tick: u64,
    /// Types differing at `first_tick` (`<clock>`, `module:<name>` too).
    pub first_types: Vec<String>,
    /// Owning module per type.
    pub owners: BTreeMap<String, String>,
    /// At `tick`, `first_types` first.
    pub differences: Vec<DesyncField>,
    pub total: usize,
    pub per_type: BTreeMap<String, usize>,
    pub modules: Vec<String>,
    /// Each peer's replay reproduced its live hash.
    pub replayed_same: (bool, bool),
    pub same_inputs: bool,
    pub same_start: bool,
}

/// The rows of a bundle as name to hash, per tick.
fn named_rows(b: &DesyncBundle) -> BTreeMap<u64, BTreeMap<&str, u64>> {
    b.rows
        .iter()
        .map(|r| {
            let m = r
                .hashes
                .iter()
                .enumerate()
                .filter(|(_, h)| **h != 0)
                .filter_map(|(i, h)| b.types.get(i).map(|n| (n.as_str(), *h)))
                .collect();
            (r.tick, m)
        })
        .collect()
}

fn snapshot(bytes: &[u8], names: &[&'static str], which: &str) -> Result<SimSnapshot, String> {
    decode_snapshot(bytes, names).ok_or_else(|| format!("the {which} state in a bundle cannot be read"))
}

/// Compares two peers' bundles of one desync. `modules` is the engine's module list (names
/// the module state and the owner of each type). Lists at most `limit` differences.
pub fn compare(
    a: &DesyncBundle,
    b: &DesyncBundle,
    modules: &Modules,
    limit: usize,
) -> Result<DesyncReport, String> {
    if (a.agreed_tick, a.tick) != (b.agreed_tick, b.tick) {
        return Err(format!(
            "the bundles cover ticks {}..{} and {}..{}: give two bundles of the same desync",
            a.agreed_tick, a.tick, b.agreed_tick, b.tick
        ));
    }
    let names: Vec<&'static str> = modules.iter().map(|m| m.name()).collect();
    let same_start = a.agreed == b.agreed;
    let (last_equal_tick, first_tick, first_types) = if same_start {
        first_difference(a, b)
    } else {
        let d = state_diff::diff(
            &snapshot(&a.agreed, &names, "agreed")?,
            &snapshot(&b.agreed, &names, "agreed")?,
            GATHER,
        )
        .map_err(|e| e.to_string())?;
        (None, a.agreed_tick, d.per_type.keys().cloned().collect())
    };
    let d = state_diff::diff(
        &snapshot(&a.state, &names, "live")?,
        &snapshot(&b.state, &names, "live")?,
        GATHER,
    )
    .map_err(|e| e.to_string())?;
    let first: BTreeSet<&str> = first_types.iter().map(String::as_str).collect();
    let (mut differences, rest): (Vec<_>, Vec<_>) = d
        .differences
        .into_iter()
        .partition(|f| first.contains(f.component.as_str()));
    differences.extend(rest);
    differences.truncate(limit);
    let all_owners = state_diff::owners(modules);
    let owners = first_types
        .iter()
        .chain(d.per_type.keys())
        .filter_map(|t| all_owners.get(t).map(|m| (t.clone(), (*m).to_string())))
        .collect();
    Ok(DesyncReport {
        slots: (a.slot, b.slot),
        tick: a.tick,
        last_equal_tick,
        first_tick,
        first_types,
        owners,
        differences: differences
            .into_iter()
            .map(|f| DesyncField {
                entity: f.entity,
                name: f.name,
                component: f.component,
                field: f.field,
                a: f.a,
                b: f.b,
            })
            .collect(),
        total: d.total,
        per_type: d.per_type.into_iter().map(|(k, c)| (k, c.fields)).collect(),
        modules: d.modules,
        replayed_same: (a.replayed_same, b.replayed_same),
        same_inputs: a.frames == b.frames,
        same_start,
    })
}

/// (last equal tick, first different tick, types different there) from the replay rows.
fn first_difference(a: &DesyncBundle, b: &DesyncBundle) -> (Option<u64>, u64, Vec<String>) {
    let (ra, rb) = (named_rows(a), named_rows(b));
    let mut last = Some(a.agreed_tick);
    for (tick, ha) in &ra {
        let Some(hb) = rb.get(tick) else { break };
        let differ: Vec<String> = ha
            .keys()
            .chain(hb.keys())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|n| ha.get(**n) != hb.get(**n))
            .map(|n| (*n).to_string())
            .collect();
        if !differ.is_empty() {
            return (last, *tick, differ);
        }
        last = Some(*tick);
    }
    (last, a.tick, Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> DesyncBundle {
        DesyncBundle {
            slot: 1,
            agreed_tick: 60,
            tick: 62,
            hash: "ab".into(),
            replayed_same: true,
            actions: vec!["jump".into()],
            agreed: vec![1, 2, 3],
            state: vec![4, 5],
            frames: vec![
                Frame {
                    tick: 60,
                    roster: Vec::new(),
                    inputs: vec![(1, 0, 1.0)],
                    streams: Vec::new(),
                },
                Frame {
                    tick: 61,
                    ..Frame::default()
                },
            ],
            types: vec!["Transform".into(), CLOCK.into()],
            rows: vec![
                TickRow {
                    tick: 61,
                    hashes: vec![7, 9],
                },
                TickRow {
                    tick: 62,
                    hashes: vec![8, 9],
                },
            ],
        }
    }

    #[test]
    fn a_bundle_reads_back() {
        let b = sample();
        assert_eq!(DesyncBundle::decode(&b.encode()).unwrap(), b);
    }

    #[test]
    fn hostile_bytes_never_panic() {
        let good = sample().encode();
        // Every cut, and every single byte changed, is either read or refused.
        for n in 0..good.len() {
            let _ = DesyncBundle::decode(&good[..n]);
        }
        for i in 0..good.len() {
            for v in [0u8, 1, 0x7f, 0xff] {
                let mut bad = good.clone();
                bad[i] = v;
                let _ = DesyncBundle::decode(&bad);
            }
        }
        // A seeded spray of random bytes after a valid header.
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        for len in 0..400usize {
            let mut bytes = BUNDLE_MAGIC.to_vec();
            bytes.extend_from_slice(&BUNDLE_VERSION.to_le_bytes());
            for _ in 0..len {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                bytes.push(x as u8);
            }
            let _ = DesyncBundle::decode(&bytes);
        }
        assert!(
            DesyncBundle::decode(b"SYDESYNC\x03\x00")
                .unwrap_err()
                .contains("format 3")
        );
        assert!(DesyncBundle::decode(b"nope").is_err());
    }

    #[test]
    fn the_first_differing_tick_and_types() {
        let a = sample();
        let mut b = sample();
        b.slot = 0;
        b.rows[1].hashes[0] = 99;
        let (last, first, types) = first_difference(&a, &b);
        assert_eq!((last, first), (Some(61), 62));
        assert_eq!(types, vec!["Transform".to_string()]);
        // A type only one side has differs too.
        b.rows[0].hashes.push(0);
        b.types.push("Extra".into());
        b.rows[0].hashes[2] = 5;
        let (last, first, types) = first_difference(&a, &b);
        assert_eq!((last, first, types), (Some(60), 61, vec!["Extra".to_string()]));
    }
}
