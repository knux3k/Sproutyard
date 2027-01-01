//! Host-stamped lockstep (decision 0210).
//!
//! Every peer runs the same deterministic simulation. Only inputs travel. The host owns the
//! order: each tick it builds a [`Frame`] (its own input changes, the clients' input changes
//! that have arrived, roster changes) and sends it to every client; clients run frames in
//! order and never guess. So the host never waits for a slow client, a client's input
//! arrives one round trip later, and joins, leaves and resyncs are just frame contents.
//!
//! State hashes are compared every `hash_interval` ticks: clients send theirs to the host,
//! the host reports a [`SessionEvent::Desync`] with the slot and tick, and can resend a
//! snapshot ([`Host::resync`]).
//!
//! Inputs are action changes (`action index`, exact `f32` bits). Frames and inputs travel
//! unreliably and redundantly (everything not yet acknowledged, in every packet), so one
//! lost packet costs nothing; welcomes, snapshots and hashes travel reliably.
//!
//! A watcher (decision 0573) is a client that takes no slot and sends no inputs: its `HELLO`
//! carries a second byte, the host welcomes it with a snapshot, sends it every frame and
//! compares its hashes like a player's. It never appears in a roster, so the simulation
//! cannot tell it is there.
//!
//! Host migration (decision 0576, opt-in with [`LockstepConfig::host_migration`]): every
//! client keeps the roster (slot and peer of each player) and its last frames. When the host
//! falls silent, the player with the lowest slot still in the roster becomes host
//! ([`SessionEvent::Promoted`], then [`Client::into_host`]) and carries on from the last
//! frame it received from the old host; the others switch to it and say where they are
//! (`RESUME`). One that is behind gets the frames it lacks, one that is ahead (it got frames
//! the new host never did) is resynced by snapshot. A candidate that is silent too is passed
//! over after one more time-out. Held actions are sent again in full, so a change the old
//! host never stamped is not lost; a press and release it never stamped is.
//!
//! Rejoining (decision 0577, [`LockstepConfig::rejoin_grace_us`]): a player who drops keeps
//! its slot for the grace time. Saying hello again from the same address, or with the token
//! of its welcome from a new one ([`Client::rejoin`]), gives it the same slot back, resynced
//! by snapshot. The token tells slots apart; it is not a password (nothing in lockstep is
//! authenticated).
//!
//! Lag (decision 0819): every `INPUTS` says how many received ticks the client has not run
//! yet and what its last ticks cost, so the host knows who cannot keep up
//! ([`SessionEvent::Behind`], [`Host::lag`]) and lets go of a player who falls
//! [`LockstepConfig::max_lag_ticks`] further behind than it has been.
//!
//! Going back together (decision 0819, [`Host::resume_from`]): the host restores an earlier
//! state and every peer gets it as a resync. Ticks are then made a second time, so frames,
//! welcomes and `RESUME` carry a line number (how often the session went back): a client
//! never runs a frame of one line on the state of another.
//!
//! Wire messages (first byte is the kind):
//! - channel 0, unreliable: `FRAMES` host to client, `INPUTS` client to host (a welcome
//!   number at the end: the host reads a client's progress only from the welcome it last
//!   sent, so a stale packet cannot move it past a resync);
//! - channel 1, reliable: `HELLO` (a second byte of 1: a watcher; 2 and a token: a rejoin),
//!   `WELCOME` (rejoin token, welcome number and, with a snapshot, the roster at the end),
//!   `HASH`, `BYE`, `DESYNC` host to client (the tick whose hash differed, decision 0575),
//!   `NAMES` host to client (what each player is called, decision 0817),
//!   `RESUME` client to its new host (slot, next tick, token), `REFUSE` host to client (the
//!   host's build tag, decision 0618). A `HELLO` ends with the sender's build tag (length and
//!   bytes) when it has one; the host answers a different tag with `REFUSE` and no slot. A peer of an older build
//!   ignores a kind it does not know and bytes after the fields it reads, so none of this
//!   needs a version bump; an older host takes a rejoin for a plain join.
//!
//! Content (decision 0620): with [`LockstepConfig::content`] set (the active mod set's id),
//! a `HELLO` carries it after the build tag (which is then always written, empty or not, and
//! a plain join says `0` first), and a host whose own content differs answers `REFUSE` with
//! its build tag and a reason instead of a slot; the client reports
//! [`SessionEvent::Refused`]. Empty content sends the `HELLO` of before, so games without
//! mods talk exactly as they did.

use crate::stream::{MAX_STREAMS, StreamKind, StreamSpec, StreamValue};
use crate::transport::{Delivery, MAX_UNRELIABLE, Micros, PeerId, Transport};
use crate::wire::{Reader, Writer};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

const FRAMES: u8 = 1;
const INPUTS: u8 = 2;
const HELLO: u8 = 3;
const WELCOME: u8 = 4;
const HASH: u8 = 5;
const BYE: u8 = 6;
const DESYNC: u8 = 7;
const RESUME: u8 = 8;
const REFUSE: u8 = 9;
/// A piece of a snapshot too large for its welcome (decision 0815).
const SNAPSHOT_PART: u8 = 10;
/// Who sits in which slot, by the names the players gave (decision 0817).
const NAMES: u8 = 11;

const CH_FAST: u8 = 0;
const CH_CONTROL: u8 = 1;
/// Frames kept for clients that have not acknowledged them; a client further behind is
/// dropped (about 18 minutes at 60 ticks per second).
const MAX_HISTORY: u64 = 65_536;
/// The slot a watcher reports in `Welcomed` and in `Desync`: it holds no real slot.
pub const WATCHER_SLOT: u8 = u8::MAX;
/// Watchers one host serves at a time; more are ignored (each costs a snapshot and a stream).
pub const MAX_WATCHERS: usize = 32;
/// Frames a client keeps after running them, so it can serve players behind it if it becomes
/// host (about 10 seconds at 60 ticks per second). A player further behind gets a snapshot.
pub const KEEP_RAN: usize = 600;
/// Control messages a client keeps from peers other than its host while it may be about to
/// become host (`RESUME` and `HELLO` that arrive before it has taken over).
const MAX_EARLY_CONTROL: usize = 64;
/// Most action changes one batch holds; a player who changes more at once sends more batches,
/// which still run in one tick. The same bound holds for one player in one tick of rollback.
const MAX_BATCH: usize = 64;
/// How far ahead of the last read batch, and how many waiting for a tick, a host keeps from
/// one player. A player past it sends the rest again.
const MAX_WAITING: usize = 1_024;
/// Datagrams of frames one flush sends to one peer.
const MAX_FRAME_PACKETS: usize = 4;
/// Each frame goes to a client in this many flushes in a row (decision 0812): at 5% loss one
/// in 8,000 frames misses all three and waits for a resend.
const FRAME_REPEATS: usize = 3;
/// Added to 1.25 round trips before frames a client lacks go again: a tick and the jitter
/// of the link.
const RESEND_MARGIN: Micros = 40_000;
/// A snapshot up to this size goes in its welcome; a larger one in paced parts (decision
/// 0815).
const INLINE_SNAPSHOT: usize = 16 * 1024;
/// Bytes of one snapshot part: four reliable fragments, so no part is a burst of more.
const PART_BYTES: usize = 4096;
/// A part goes only while less than this much, or two round trips at the snapshot rate if
/// more, is waiting in the transport for the joiner: a link that cannot keep up slows the
/// snapshot, never the frames.
const PART_WAITING: usize = 2 * PART_BYTES;
/// Largest snapshot a client takes in parts (the reliable layer's message limit).
pub const MAX_SNAPSHOT_BYTES: usize = 64 << 20;
/// Join progress is reported each time this many more bytes have come (and at the end).
const PROGRESS_STEP: u64 = 64 * 1024;
/// The round-trip guess before a client has confirmed anything.
const SRTT_START: Micros = 200_000;
/// A client's tick cost travels in this many microseconds a step (`u16`: up to 0.65 s).
const TICK_COST_UNIT: Micros = 10;
/// Hashes kept from peers that the host has not reached yet, and the bytes of one.
const MAX_THEIR_HASHES: usize = 256;
const MAX_HASH_LEN: usize = 64;

/// Session settings. Host and clients must use the same `actions` list (same order).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LockstepConfig {
    /// Action names that travel, in a fixed order (index = position).
    pub actions: Vec<String>,
    /// Compare state hashes every this many ticks (0 = never).
    pub hash_interval: u64,
    /// A peer silent this long (microseconds) has left.
    pub timeout_us: Micros,
    /// Players including the host, when the host plays.
    pub max_players: u8,
    /// The host is a player with a slot of its own (slot 0 at the start). False: a host that
    /// only runs the session, such as a dedicated server (decision 0811). It takes no slot,
    /// sends no input and is in no roster, so all `max_players` slots go to clients; a client
    /// needs nothing new to join it. A host made by [`Client::into_host`] always plays.
    #[serde(skip_serializing_if = "is_true")]
    pub host_plays: bool,
    /// Let peers that were not in the starting list join a running session.
    pub late_join: bool,
    /// When the host falls silent, the player with the lowest slot takes over (decision
    /// 0576). Off by default: the game must then turn its [`Client`] into a [`Host`] on
    /// [`SessionEvent::Promoted`].
    pub host_migration: bool,
    /// A player who drops may take its slot back within this time (microseconds); 0 frees
    /// the slot at once (decision 0577).
    pub rejoin_grace_us: Micros,
    /// The build tag of this peer, for example a game's variant name (decision 0618). A host
    /// refuses a peer whose tag differs from its own; empty on both sides takes everyone, as
    /// before.
    pub build: String,
    /// What the game is made of beyond its own files: the active mod set's id (decision
    /// 0620). Peers whose content differs are refused. Empty: no mods.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub content: String,
    /// Streamed values (decision 0812): groups of actions whose latest value is what counts,
    /// rounded as [`crate::stream`] states and sent only as the newest value. Their actions
    /// are not in `actions`. Host and clients list the same streams in the same order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub streams: Vec<StreamSpec>,
    /// Bytes a second of snapshot sent to each joining player (decision 0815), after the
    /// frames of each flush. The default, 250,000 (2 Mbit/s), leaves room for the frames on a
    /// 5 Mbit/s link; at 60 flushes a second at most 245,760 go (one part a flush).
    #[serde(skip_serializing_if = "is_default_rate")]
    pub snapshot_rate: u32,
    /// A player this many ticks behind, not counting frames still on their way, is reported
    /// ([`SessionEvent::Behind`], decision 0819); 0 reports none. The default, 45, is three
    /// quarters of a second.
    #[serde(skip_serializing_if = "is_default_behind")]
    pub behind_ticks: u64,
    /// A client that falls this many ticks further behind than it was at its best since its
    /// welcome is dropped (decision 0819), so a joiner with much to run is not. 0: only the
    /// session's own limit, 65,536 ticks. The default, 1,800, is 30 seconds.
    #[serde(skip_serializing_if = "is_default_max_lag")]
    pub max_lag_ticks: u64,
}

/// The default [`LockstepConfig::snapshot_rate`].
pub const SNAPSHOT_RATE: u32 = 250_000;

fn is_default_rate(v: &u32) -> bool {
    *v == SNAPSHOT_RATE
}

/// The default [`LockstepConfig::behind_ticks`].
pub const BEHIND_TICKS: u64 = 45;
/// The default [`LockstepConfig::max_lag_ticks`].
pub const MAX_LAG_TICKS: u64 = 1_800;

fn is_default_behind(v: &u64) -> bool {
    *v == BEHIND_TICKS
}

fn is_default_max_lag(v: &u64) -> bool {
    *v == MAX_LAG_TICKS
}

impl Default for LockstepConfig {
    fn default() -> Self {
        Self {
            actions: Vec::new(),
            hash_interval: 60,
            timeout_us: 10_000_000,
            max_players: 8,
            host_plays: true,
            late_join: true,
            host_migration: false,
            rejoin_grace_us: 0,
            build: String::new(),
            content: String::new(),
            streams: Vec::new(),
            snapshot_rate: SNAPSHOT_RATE,
            behind_ticks: BEHIND_TICKS,
            max_lag_ticks: MAX_LAG_TICKS,
        }
    }
}

/// For `skip_serializing_if`: settings written before a field existed read back the same.
fn is_true(v: &bool) -> bool {
    *v
}

/// Who joined or left at a frame. Slot 0 is the host when it plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum RosterEvent {
    Join { slot: u8, peer: PeerId },
    Leave { slot: u8 },
}

/// Everything that happens at one tick, identical on every peer.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Frame {
    pub tick: u64,
    pub roster: Vec<RosterEvent>,
    /// (slot, action index, value), in stamping order.
    pub inputs: Vec<(u8, u16, f32)>,
    /// (slot, stream index, rounded value): a stream's new value for that player (decision
    /// 0812). A stream not listed for a player keeps the value it had.
    pub streams: Vec<(u8, u8, StreamValue)>,
}

/// Something the game should know about.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionEvent {
    /// Client: the host accepted us. With a snapshot, restore it and run frames from
    /// `start_tick`; without, the session starts from the shared scene at `start_tick`.
    Welcomed {
        slot: u8,
        start_tick: u64,
        snapshot: Option<Vec<u8>>,
    },
    /// Host: a slot's state hash differed from the host's at `tick`.
    Desync { slot: u8, tick: u64 },
    /// Client: the host says our state hash differed from its own at `tick` (decision 0575):
    /// the moment to write a desync report ([`crate::desync`]).
    Desynced { tick: u64 },
    /// Host: a peer stopped answering or said goodbye (its `Leave` is in the next frame).
    PeerLost { slot: u8, peer: PeerId },
    /// Client: the host stopped answering (with [`LockstepConfig::host_migration`]: and no
    /// player is left to take over).
    HostLost,
    /// Client: the host stopped answering and this player has the lowest slot left. Call
    /// [`Client::into_host`] and run the session as its host from here on.
    Promoted { tick: u64 },
    /// Client: the host stopped answering; the session goes on with `peer` (slot `slot`) as
    /// host. Nothing to do: a snapshot follows in a `Welcomed` if this peer was ahead of it.
    HostMigrated { slot: u8, peer: PeerId },
    /// A peer of another build (decision 0618) or with other content (another mod set,
    /// decision 0620). Host: `peer` asked to join with the build tag `theirs` and got no
    /// slot. Client: the host runs the build `theirs` and will not take us. `reason` is empty
    /// for another build and says why otherwise ([`OTHER_CONTENT`]).
    Refused {
        peer: PeerId,
        theirs: String,
        reason: String,
    },
    /// Host: a player who dropped took its slot back within the grace time (its `Join` is in
    /// the frame just made; it gets a snapshot).
    Rejoined { slot: u8, peer: PeerId },
    /// A snapshot sent in parts (decision 0815). Client: `done` bytes of `total` have come
    /// from the host `peer`; `Welcomed` follows the last. Host: `done` bytes of `total` went
    /// to the transport for the joining `peer`. Reported every 64 KiB and at the end.
    JoinProgress { peer: PeerId, done: u64, total: u64 },
    /// A player's machine does not keep up (decision 0819): `ticks` ticks it has not run.
    /// Host: of the player in `slot` (one that just joined and still runs what it missed
    /// counts too). Client: of this player itself, so its game can draw less or say so.
    Behind { slot: u8, ticks: u64 },
    /// The player in `slot`, reported [`SessionEvent::Behind`] before, is back in step.
    Caught { slot: u8 },
}

/// How far a client is behind (decision 0819, [`Host::lag`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Lag {
    /// Ticks the host has made and this client has not run, as of its last packet.
    pub ticks: u64,
    /// What its last ticks cost it, in microseconds ([`Client::note_tick`]; 0: not said).
    pub tick_us: Micros,
    /// It is reported [`SessionEvent::Behind`] now.
    pub behind: bool,
}

/// Why a peer with other content is refused.
pub const OTHER_CONTENT: &str = "another set of mods";
/// Why a peer is refused when every slot is taken (decision 0811).
pub const SESSION_FULL: &str = "the session is full";
/// Why a peer is refused when it speaks another version of this protocol (decision 0812).
pub const OTHER_VERSION: &str = "another version of the session protocol";
/// Why a player is dropped who fell too far behind (decision 0819).
pub const TOO_FAR_BEHIND: &str = "this machine fell too far behind";
/// The version of the frames, inputs and hellos below, sent at the end of every `HELLO`.
/// 2: streams in frames and inputs, frames sent newest first (decision 0812). A hello without
/// it comes from a build before that. 3: lag in inputs, line numbers, a welcome number in
/// hashes (decision 0819). 4: a player's name after the version, and the names of all
/// (decision 0817).
pub const SESSION_VERSION: u8 = 4;
/// Most bytes of a player's name in a session ([`clean_name`]).
pub const MAX_NAME: usize = 48;

/// A player's name as a session carries it: control characters gone, no spaces around it, at
/// most [`MAX_NAME`] bytes, cut between characters. Nobody checks that it is true or unique.
pub fn clean_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars().filter(|c| !c.is_control()) {
        if out.len() + c.len_utf8() > MAX_NAME {
            break;
        }
        out.push(c);
    }
    out
}

fn read_name(r: &mut Reader) -> Option<String> {
    r.bytes().map(|b| clean_name(&String::from_utf8_lossy(b)))
}

/// A `HELLO`: `second` 0 joins, 1 watches, 2 rejoins with `token`; then the build tag, the
/// content (the active mod set's id, decision 0620, may be empty), [`SESSION_VERSION`] and
/// the player's name (may be empty).
/// Every field is always written since version 2, so a host tells an older peer by the
/// missing version byte.
fn hello(second: u8, token: Option<u64>, cfg: &LockstepConfig, name: &str) -> Vec<u8> {
    let mut w = Writer::with(HELLO);
    w.u8(second);
    if let Some(t) = token {
        w.u64(t);
    }
    w.bytes(cfg.build.as_bytes())
        .bytes(cfg.content.as_bytes())
        .u8(SESSION_VERSION)
        .bytes(name.as_bytes());
    w.buf
}

/// A stream value on the wire: one byte with the stream's index (bits 0 to 4) and its kind
/// (bit 7: a pose), then the value. The kind byte makes frames readable without the session
/// settings (desync bundles keep frames).
fn encode_stream(w: &mut Writer, index: u8, v: &StreamValue) {
    let kind = if matches!(v, StreamValue::Pose { .. }) {
        0x80
    } else {
        0
    };
    w.u8(index | kind);
    v.encode(w);
}

fn decode_stream(r: &mut Reader) -> Option<(u8, StreamValue)> {
    let b = r.u8()?;
    let kind = if b & 0x80 != 0 {
        StreamKind::Pose { range_m: 1.0 } // the range does not change the bytes
    } else {
        StreamKind::Amount
    };
    if b & 0x60 != 0 {
        return None;
    }
    Some((b & 0x1f, StreamValue::decode(r, kind)?))
}

pub(crate) fn encode_frame(w: &mut Writer, f: &Frame) {
    w.u8(f.roster.len() as u8);
    for r in &f.roster {
        match *r {
            RosterEvent::Join { slot, peer } => {
                w.u8(0).u8(slot).u64(peer.0);
            }
            RosterEvent::Leave { slot } => {
                w.u8(1).u8(slot);
            }
        }
    }
    w.u16(f.inputs.len() as u16);
    for &(slot, a, v) in &f.inputs {
        w.u8(slot).u16(a).f32(v);
    }
    w.u16(f.streams.len() as u16);
    for (slot, index, v) in &f.streams {
        w.u8(*slot);
        encode_stream(w, *index, v);
    }
}

pub(crate) fn decode_frame(r: &mut Reader, tick: u64) -> Option<Frame> {
    let mut f = Frame {
        tick,
        ..Frame::default()
    };
    for _ in 0..r.u8()? {
        f.roster.push(match r.u8()? {
            0 => RosterEvent::Join {
                slot: r.u8()?,
                peer: PeerId(r.u64()?),
            },
            1 => RosterEvent::Leave { slot: r.u8()? },
            _ => return None,
        });
    }
    for _ in 0..r.u16()? {
        f.inputs.push((r.u8()?, r.u16()?, r.f32()?));
    }
    for _ in 0..r.u16()? {
        let slot = r.u8()?;
        let (index, v) = decode_stream(r)?;
        f.streams.push((slot, index, v));
    }
    Some(f)
}

/// Action changes since the last call, as (index, value), indexes ascending.
fn diff(
    cfg: &LockstepConfig,
    last: &mut BTreeMap<u16, f32>,
    values: &BTreeMap<String, f32>,
) -> Vec<(u16, f32)> {
    let mut out = Vec::new();
    for (i, name) in cfg.actions.iter().enumerate() {
        // A value that is no number would be refused by every peer's input queue.
        let v = values.get(name).copied().filter(|v| v.is_finite()).unwrap_or(0.0);
        let old = last.get(&(i as u16)).copied().unwrap_or(0.0);
        if v.to_bits() != old.to_bits() {
            last.insert(i as u16, v);
            out.push((i as u16, v));
        }
    }
    out
}

/// Every stream's rounded value from the player's action values (decision 0812).
fn round_streams(cfg: &LockstepConfig, values: &BTreeMap<String, f32>) -> Vec<Option<StreamValue>> {
    let get = |name: &str| values.get(name).copied().unwrap_or(0.0);
    // An index takes five bits on the wire: streams past the limit are not sent.
    cfg.streams
        .iter()
        .take(MAX_STREAMS)
        .map(|s| Some(s.round(&get)))
        .collect()
}

/// Adds to `out` each stream of `slot` whose value differs from the one last stamped.
fn stamp_streams(
    stamped: &mut BTreeMap<(u8, u8), StreamValue>,
    slot: u8,
    values: &[Option<StreamValue>],
    out: &mut Vec<(u8, u8, StreamValue)>,
) {
    for (i, v) in values.iter().enumerate() {
        let Some(v) = v else { continue };
        let key = (slot, i as u8);
        if stamped.get(&key) != Some(v) {
            stamped.insert(key, *v);
            out.push((slot, i as u8, *v));
        }
    }
}

/// Moves whole batches into the frame until one would change an action already changed in
/// this frame; that batch waits for the next frame, so a press and release in quick
/// succession are never merged away.
fn stamp(batches: &mut VecDeque<Vec<(u16, f32)>>, slot: u8, out: &mut Vec<(u8, u16, f32)>) {
    let mut used = BTreeSet::new();
    while let Some(b) = batches.pop_front() {
        if b.iter().any(|(a, _)| used.contains(a)) {
            batches.push_front(b);
            break;
        }
        for &(a, v) in &b {
            used.insert(a);
            out.push((slot, a, v));
        }
    }
}

/// Bytes of a `FRAMES` message before its first frame.
const FRAMES_HEADER: usize = 17;

/// The start of a `FRAMES` message: the next input batch expected, then `count` frames of
/// `line` from tick `first`.
fn frames_header(next_seq: u32, line: u16, first: u64, count: u16) -> Writer {
    let mut w = Writer::with(FRAMES);
    w.u32(next_seq).u16(line).u64(first).u16(count);
    w
}

/// Whether `line` comes after `than` (line numbers wrap).
fn later_line(line: u16, than: u16) -> bool {
    line != than && line.wrapping_sub(than) < u16::MAX / 2
}

/// As many frames from tick `first` (before `end`) as fit a datagram, and the tick after
/// them.
fn frames_packet(
    frames: &BTreeMap<u64, Vec<u8>>,
    line: u16,
    first: u64,
    end: u64,
    next_seq: u32,
) -> (Vec<u8>, u64) {
    let mut size = FRAMES_HEADER;
    let mut count = 0u16;
    for f in frames.range(first..end.max(first)).map(|(_, f)| f) {
        if size + f.len() > MAX_UNRELIABLE || count == u16::MAX {
            break;
        }
        size += f.len();
        count += 1;
    }
    let mut w = frames_header(next_seq, line, first, count);
    for f in frames.range(first..).map(|(_, f)| f).take(usize::from(count)) {
        w.raw(f);
    }
    (w.buf, first + u64::from(count))
}

/// Sends `r` frames from tick `from` up to `end` (not included), in at most `packets`
/// datagrams, and returns the datagrams sent and the first tick not sent. At least one
/// datagram goes out, with no frames in it too: it says which inputs arrived. A frame too
/// large for any datagram goes once, reliably; confirmed or not, a client keeps frames it has.
fn send_frames(
    t: &mut dyn Transport,
    peer: PeerId,
    r: &mut Remote,
    (line, frames): (u16, &BTreeMap<u64, Vec<u8>>),
    mut from: u64,
    end: u64,
    packets: usize,
) -> (usize, u64) {
    let mut sent = 0;
    while sent < packets {
        let (packet, next) = frames_packet(frames, line, from, end, r.next_seq);
        if next > from || sent == 0 {
            let _ = t.send(peer, Delivery::Unreliable, CH_FAST, &packet);
            sent += 1;
        }
        from = next;
        if from >= end {
            break;
        }
        match frames.get(&from) {
            None => break,
            Some(f) if FRAMES_HEADER + f.len() > MAX_UNRELIABLE => {
                if from >= r.large_from {
                    let mut w = frames_header(r.next_seq, line, from, 1);
                    w.raw(f);
                    let _ = t.send(peer, Delivery::Reliable, CH_FAST, &w.buf);
                    r.large_from = from + 1;
                }
                from += 1;
            }
            Some(_) => {}
        }
    }
    (sent, from)
}

/// The next parts of a snapshot on its way to `r`, after its frames (decision 0815): as many
/// as the rate allows since the last flush, one part's worth at most saved up, and none while
/// two parts still wait in the transport.
fn send_parts(
    t: &mut dyn Transport,
    peer: PeerId,
    r: &mut Remote,
    rate: u32,
    now: Micros,
    events: &mut VecDeque<SessionEvent>,
) {
    // Two round trips of bytes at the rate may be on their way unacknowledged.
    let in_flight = (u64::from(rate).saturating_mul(r.srtt) / 500_000) as usize;
    let limit = in_flight.max(PART_WAITING);
    let Some(up) = r.upload.as_mut() else {
        return;
    };
    let earned = u64::from(rate).saturating_mul(now.saturating_sub(up.since)) / 1_000_000;
    up.budget = up.budget.saturating_add(earned).min(PART_BYTES as u64);
    up.since = now;
    while up.sent < up.data.len() && up.budget >= PART_BYTES as u64 && t.waiting(peer) < limit {
        let end = (up.sent + PART_BYTES).min(up.data.len());
        let mut w = Writer::with(SNAPSHOT_PART);
        w.u32(up.epoch).u32(up.sent as u32).bytes(&up.data[up.sent..end]);
        if t.send(peer, Delivery::Reliable, CH_CONTROL, &w.buf).is_err() {
            break;
        }
        up.budget -= PART_BYTES as u64;
        up.sent = end;
        let (done, total) = (up.sent as u64, up.data.len() as u64);
        if done >= up.reported + PROGRESS_STEP || done == total {
            up.reported = done;
            events.push_back(SessionEvent::JoinProgress { peer, done, total });
        }
    }
    if up.sent >= up.data.len() {
        r.upload = None;
    }
}

/// Applies roster changes to a slot-to-peer map.
fn apply_roster(roster: &mut BTreeMap<u8, PeerId>, events: &[RosterEvent]) {
    for e in events {
        match *e {
            RosterEvent::Join { slot, peer } => {
                roster.insert(slot, peer);
            }
            RosterEvent::Leave { slot } => {
                roster.remove(&slot);
            }
        }
    }
}

/// The player who takes over from a silent host: the lowest slot whose peer has not been
/// given up on (decision 0576). Every survivor works it out from its own roster, so they
/// agree unless one has not run a roster change yet; such a one tries the next after a
/// time-out.
fn next_host(roster: &BTreeMap<u8, PeerId>, lost: &BTreeSet<PeerId>) -> Option<(u8, PeerId)> {
    roster
        .iter()
        .find(|(_, p)| !lost.contains(p))
        .map(|(s, p)| (*s, *p))
}

/// Every action marked unknown (NaN never equals a value's bits), so the next
/// [`diff`] sends all of them: after a migration the new host may lack changes the old one
/// had stamped.
fn unknown_actions(cfg: &LockstepConfig) -> BTreeMap<u16, f32> {
    (0..cfg.actions.len()).map(|i| (i as u16, f32::NAN)).collect()
}

/// SplitMix64 finaliser, for rejoin tokens.
fn mix(v: u64) -> u64 {
    let mut z = v.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

struct Remote {
    slot: u8,
    /// A watcher: no slot in `slots`, no inputs, no roster entry.
    watching: bool,
    /// Lowest tick the client has not confirmed.
    needed: u64,
    /// Next input batch number expected.
    next_seq: u32,
    early: BTreeMap<u32, Vec<(u16, f32)>>,
    ready: VecDeque<Vec<(u16, f32)>>,
    last_heard: Option<Micros>,
    /// False for a player carried over from the old host until its `RESUME` says which tick
    /// it is at: no frames go to it before (it may be ahead of this host).
    resumed: bool,
    /// Welcomes sent to it. Its `INPUTS` carry the number of the last one it got; progress
    /// from an older one is not read (it may predate a resync).
    epoch: u32,
    /// The token its welcome carried (0: none known), to rejoin from another address.
    token: u64,
    /// It said hello, or came over from the old host. A hello after that comes from a new run
    /// of its game.
    greeted: bool,
    /// The first frame not sent reliably yet, of those too large for a datagram.
    large_from: u64,
    /// Its latest value of each stream (index as in the settings), and the number of the
    /// input packet it came in: an older packet that arrives late changes nothing.
    streams: Vec<Option<StreamValue>>,
    stream_seq: Option<u32>,
    /// Smoothed time from making a frame to hearing that this client has it (microseconds).
    srtt: Micros,
    /// When `needed` last moved, and when frames from it may be sent again.
    needed_moved: Micros,
    next_resend: Micros,
    /// The first frame not sent yet (decision 0812). A flush sends what the last
    /// [`FRAME_REPEATS`] flushes sent first and anything new; frames from `needed` go again
    /// only when it has not moved for a resend time.
    next_send: u64,
    /// Where each of the last flushes started sending new frames, oldest first.
    sent_from: [u64; FRAME_REPEATS - 1],
    /// The first frame the client has after `needed` (0: none), from its `INPUTS`: the hole
    /// to fill is `needed .. gap_end`.
    gap_end: u64,
    /// The frames still to send again, from the first to the end of the hole.
    fill: Option<(u64, u64)>,
    /// Frames went again since `needed` last moved: its next move is no round-trip sample
    /// (it may answer the first sending or the second).
    resent: bool,
    /// A snapshot on its way in parts.
    upload: Option<Upload>,
    /// The next tick it has to run and what its ticks cost, as its `INPUTS` say; `None` until
    /// the first since its last welcome (decision 0819).
    ran: Option<u64>,
    tick_us: Micros,
    /// The fewest ticks it was behind since that welcome.
    best_lag: u64,
    /// It is reported behind.
    behind: bool,
}

/// A snapshot sent to one client in parts, paced by [`LockstepConfig::snapshot_rate`].
struct Upload {
    /// Shared by every joiner of the same tick: a reference count, not a copy each.
    data: Arc<[u8]>,
    sent: usize,
    /// The welcome it belongs to (parts of an older one are not read).
    epoch: u32,
    /// Bytes it may send now, and when that was last worked out.
    budget: u64,
    since: Micros,
    reported: u64,
}

impl Remote {
    fn new(slot: u8, watching: bool, needed: u64, last_heard: Option<Micros>, token: u64) -> Self {
        Self {
            slot,
            watching,
            needed,
            next_seq: 0,
            early: BTreeMap::new(),
            ready: VecDeque::new(),
            last_heard,
            resumed: true,
            epoch: 0,
            token,
            greeted: false,
            large_from: 0,
            streams: Vec::new(),
            stream_seq: None,
            srtt: SRTT_START,
            needed_moved: 0,
            next_resend: 0,
            next_send: needed,
            sent_from: [needed; FRAME_REPEATS - 1],
            gap_end: 0,
            fill: None,
            resent: false,
            upload: None,
            ran: None,
            tick_us: 0,
            best_lag: u64::MAX,
            behind: false,
        }
    }

    /// Starts sending from `tick`, whatever was sent or confirmed before.
    fn restart_at(&mut self, tick: u64) {
        self.needed = tick;
        self.next_send = tick;
        self.sent_from = [tick; FRAME_REPEATS - 1];
        self.gap_end = 0;
        self.fill = None;
        self.large_from = tick;
        self.ran = None;
        self.best_lag = u64::MAX;
    }
}

/// A slot kept for a player who dropped, until `until` (decision 0577).
struct Reserved {
    peer: PeerId,
    token: u64,
    until: Micros,
}

/// The host side. Slot 0 is the host's own player, except after a migration: then the new
/// host keeps the slot it played in.
pub struct Host {
    cfg: LockstepConfig,
    local: PeerId,
    local_slot: u8,
    next_tick: u64,
    local_last: BTreeMap<u16, f32>,
    local_batches: VecDeque<Vec<(u16, f32)>>,
    /// The host player's latest stream values (decision 0812).
    local_streams: Vec<Option<StreamValue>>,
    /// The last value stamped for each (slot, stream): a stream is stamped only when it
    /// changes.
    stamped: BTreeMap<(u8, u8), StreamValue>,
    /// How often the session went back to an earlier state (decision 0819).
    line: u16,
    remotes: BTreeMap<PeerId, Remote>,
    slots: BTreeMap<u8, PeerId>,
    frames: BTreeMap<u64, Vec<u8>>,
    /// When each frame in `frames` was made, for the round-trip guess per client.
    made: BTreeMap<u64, Micros>,
    joins: Vec<PeerId>,
    /// Watchers that said hello since the last frame.
    watch_joins: Vec<PeerId>,
    leaves: Vec<u8>,
    /// Slots kept for players who dropped (decision 0577).
    reserved: BTreeMap<u8, Reserved>,
    /// Players taking a slot back at the next frame: (peer, slot).
    rejoins: Vec<(PeerId, u8)>,
    /// Frames of the old host this host runs first, unchanged (decision 0576).
    replay: VecDeque<Frame>,
    /// Control messages that reached this peer before it took over; read at the first poll.
    early_control: Vec<(PeerId, Vec<u8>)>,
    /// After a migration: the tick of this host's first own frame. Frames before it are the
    /// old host's, so a player that ran up to it is in step; one past it ran the old host's
    /// frames where this host made its own, whatever the tick numbers say.
    own_from: Option<u64>,
    tokens_made: u64,
    awaiting_snapshot: Vec<PeerId>,
    /// Peers whose snapshot is being made off the tick, by the tick it shows
    /// ([`Host::begin_snapshot`]).
    making: Vec<(u64, Vec<PeerId>)>,
    own_hashes: BTreeMap<u64, Vec<u8>>,
    /// (tick, peer) to (slot, hash): a watcher's slot is [`WATCHER_SLOT`].
    their_hashes: BTreeMap<(u64, PeerId), (u8, Vec<u8>)>,
    events: VecDeque<SessionEvent>,
    outbox: Vec<(PeerId, Vec<u8>)>,
    now: Micros,
    pending_first: Option<Vec<RosterEvent>>,
    /// Peers dropped, for [`Host::end_streams`].
    gone: Vec<PeerId>,
    /// Names by slot (decision 0817), those of peers who said hello and have no slot yet, and
    /// whether the clients still have to hear of a change. Not part of the simulation.
    names: BTreeMap<u8, String>,
    said_names: BTreeMap<PeerId, String>,
    names_changed: bool,
    /// Hashes compared with a client's, and those that differed.
    compared: u64,
    differed: u64,
}

impl Host {
    /// A session starting at `start_tick` with `clients` (for example the lobby members),
    /// who all load the same scene and seed. They get slots 1, 2, ... in the order given, or
    /// 0, 1, ... when the host does not play ([`LockstepConfig::host_plays`]).
    pub fn new(cfg: LockstepConfig, local: PeerId, start_tick: u64, clients: &[PeerId]) -> Self {
        let plays = cfg.host_plays;
        let mut h = Self::empty(cfg, local, if plays { 0 } else { WATCHER_SLOT }, start_tick);
        let mut first = Vec::new();
        if plays {
            first.push(RosterEvent::Join { slot: 0, peer: local });
        }
        for &c in clients {
            if c == local || h.remotes.contains_key(&c) {
                continue;
            }
            let Some(slot) = h.free_slot() else { break };
            h.add_remote(c, slot, start_tick, None);
            first.push(RosterEvent::Join { slot, peer: c });
            h.send_welcome(c, None);
        }
        h.pending_first = Some(first);
        h
    }

    fn empty(cfg: LockstepConfig, local: PeerId, local_slot: u8, next_tick: u64) -> Self {
        Self {
            cfg,
            local,
            local_slot,
            next_tick,
            local_last: BTreeMap::new(),
            local_batches: VecDeque::new(),
            remotes: BTreeMap::new(),
            // A host that does not play holds no slot (its `local_slot` is WATCHER_SLOT).
            slots: if local_slot == WATCHER_SLOT {
                BTreeMap::new()
            } else {
                BTreeMap::from([(local_slot, local)])
            },
            frames: BTreeMap::new(),
            joins: Vec::new(),
            watch_joins: Vec::new(),
            leaves: Vec::new(),
            reserved: BTreeMap::new(),
            rejoins: Vec::new(),
            replay: VecDeque::new(),
            early_control: Vec::new(),
            own_from: None,
            tokens_made: 0,
            awaiting_snapshot: Vec::new(),
            making: Vec::new(),
            own_hashes: BTreeMap::new(),
            their_hashes: BTreeMap::new(),
            events: VecDeque::new(),
            outbox: Vec::new(),
            now: 0,
            pending_first: None,
            gone: Vec::new(),
            names: BTreeMap::new(),
            said_names: BTreeMap::new(),
            names_changed: false,
            compared: 0,
            differed: 0,
            local_streams: Vec::new(),
            stamped: BTreeMap::new(),
            line: 0,
            made: BTreeMap::new(),
        }
    }

    fn free_slot(&self) -> Option<u8> {
        (0..self.cfg.max_players).find(|s| !self.slots.contains_key(s) && !self.reserved.contains_key(s))
    }

    /// A fresh rejoin token (never 0). Not a secret: it tells slots apart.
    fn new_token(&mut self, slot: u8) -> u64 {
        self.tokens_made += 1;
        let t =
            mix(self.local.0
                ^ mix(self.tokens_made ^ (u64::from(slot) << 56) ^ self.next_tick.rotate_left(17)));
        t.max(1)
    }

    /// Adds a player; `token` keeps the one of a rejoining player.
    fn add_remote(&mut self, peer: PeerId, slot: u8, needed: u64, token: Option<u64>) {
        let token = match token {
            Some(t) if t != 0 => t,
            _ => self.new_token(slot),
        };
        self.slots.insert(slot, peer);
        self.remotes
            .insert(peer, Remote::new(slot, false, needed, None, token));
    }

    /// Queues a welcome for `peer` at [`Host::next_tick`] ([`Host::welcome_at`]).
    fn send_welcome(&mut self, peer: PeerId, snapshot: Option<&[u8]>) {
        let start = self.next_tick;
        // A copy only when it goes in parts; the caller keeps its bytes.
        let shared = snapshot.filter(|s| s.len() > INLINE_SNAPSHOT).map(Arc::from);
        self.welcome_at(peer, start, snapshot, shared.as_ref());
    }

    /// Queues a welcome for `peer` from tick `start`. With a snapshot it carries the roster,
    /// so a peer that joins late knows every player's address (it needs them if the host
    /// leaves). A snapshot over [`INLINE_SNAPSHOT`] goes after it in parts (`shared`, the same
    /// bytes), at the session's snapshot rate; the welcome then says its size.
    fn welcome_at(&mut self, peer: PeerId, start: u64, snapshot: Option<&[u8]>, shared: Option<&Arc<[u8]>>) {
        let now = self.now;
        let Some(r) = self.remotes.get_mut(&peer) else {
            return;
        };
        r.epoch = r.epoch.wrapping_add(1);
        r.upload = None;
        r.ran = None;
        r.best_lag = u64::MAX;
        let mut w = Writer::with(WELCOME);
        w.u8(r.slot).u64(start);
        match (snapshot, shared) {
            (Some(_), Some(data)) => {
                w.u8(2).u32(data.len() as u32);
                r.upload = Some(Upload {
                    data: Arc::clone(data),
                    sent: 0,
                    epoch: r.epoch,
                    budget: PART_BYTES as u64,
                    since: now,
                    reported: 0,
                });
            }
            (Some(s), None) => {
                w.u8(1).bytes(s);
            }
            (None, _) => {
                w.u8(0);
            }
        }
        w.u64(r.token).u32(r.epoch);
        if snapshot.is_some() {
            w.u8(self.slots.len() as u8);
            for (&slot, p) in &self.slots {
                w.u8(slot).u64(p.0);
            }
        } else {
            w.u8(0);
        }
        w.u16(self.line);
        self.outbox.push((peer, w.buf));
    }

    /// The tick the next [`Host::next_frame`] will be for.
    pub fn next_tick(&self) -> u64 {
        self.next_tick
    }

    /// The host player's own slot: 0, or the slot it played in before a migration.
    /// [`WATCHER_SLOT`] for a host that does not play.
    pub fn local_slot(&self) -> u8 {
        self.local_slot
    }

    /// Whether the host holds a slot of its own ([`LockstepConfig::host_plays`]).
    pub fn plays(&self) -> bool {
        self.local_slot != WATCHER_SLOT
    }

    /// Players in the session other than the host itself.
    pub fn remote_players(&self) -> usize {
        self.slots.values().filter(|p| **p != self.local).count()
    }

    /// Players who said hello and get a slot (with a snapshot) at the next frame. A host that
    /// gathers players before its first tick polls until this is the number it waits for.
    pub fn pending_joins(&self) -> usize {
        self.joins.len()
    }

    /// The lowest tick any client (player or watcher) has not confirmed yet: how far the
    /// slowest one has got. `None` with no clients.
    pub fn slowest_needed(&self) -> Option<u64> {
        self.remotes.values().map(|r| r.needed).min()
    }

    /// How far the player in `slot` is behind, as its last packet says (decision 0819).
    /// `None` for the host's own slot, an empty one, and a player whose join is not complete.
    pub fn lag(&self, slot: u8) -> Option<Lag> {
        let r = self.remotes.get(self.slots.get(&slot)?)?;
        Some(Lag {
            ticks: self.next_tick.saturating_sub(r.ran?),
            tick_us: r.tick_us,
            behind: r.behind,
        })
    }

    /// The name of the host's own player ([`clean_name`]); nothing for a host without a slot.
    pub fn set_name(&mut self, name: &str) {
        if self.plays() {
            self.names.insert(self.local_slot, clean_name(name));
            self.names_changed = true;
        }
    }

    /// What the players call themselves, by slot; a player who gave no name is not in it.
    pub fn names(&self) -> &BTreeMap<u8, String> {
        &self.names
    }

    /// A player who said hello takes `slot`.
    fn name_slot(&mut self, slot: u8, peer: PeerId) {
        self.names.remove(&slot);
        if let Some(n) = self.said_names.remove(&peer).filter(|n| !n.is_empty()) {
            self.names.insert(slot, n);
        }
        self.names_changed = true;
    }

    /// How many state hashes of clients were compared with this host's, and how many of them
    /// differed.
    pub fn hashes_compared(&self) -> (u64, u64) {
        (self.compared, self.differed)
    }

    /// Ends the session for this host: every client hears it at the next [`Host::flush`], and
    /// with [`LockstepConfig::host_migration`] the lowest slot left takes over at once instead
    /// of after the time-out (decision 0817). Make no more frames.
    pub fn leave(&mut self) {
        for &peer in self.remotes.keys() {
            self.outbox.push((peer, vec![BYE]));
        }
    }

    /// Sends the player in `slot` the host's state again, off the tick as for a join
    /// ([`Host::begin_snapshot`]), for example after a desync.
    pub fn resync_later(&mut self, slot: u8) {
        if let Some(peer) = self.slots.get(&slot).copied()
            && self.remotes.contains_key(&peer)
            && !self.awaiting_snapshot.contains(&peer)
            && !self.making.iter().any(|(_, peers)| peers.contains(&peer))
        {
            self.awaiting_snapshot.push(peer);
        }
    }

    /// Occupied slots and their peers.
    pub fn slots(&self) -> &BTreeMap<u8, PeerId> {
        &self.slots
    }

    /// The host player's current action values; changes go into the next frame. Does
    /// nothing for a host that does not play: it has no slot to stamp them under.
    pub fn set_local(&mut self, values: &BTreeMap<String, f32>) {
        if !self.plays() {
            return;
        }
        self.local_streams = round_streams(&self.cfg, values);
        let d = diff(&self.cfg, &mut self.local_last, values);
        self.local_batches.extend(d.chunks(MAX_BATCH).map(<[_]>::to_vec));
    }

    /// Reads the network: client inputs, hellos, hashes, goodbyes; notices silent clients.
    pub fn poll(&mut self, t: &mut dyn Transport, now: Micros) {
        self.now = now;
        self.reserved.retain(|_, r| now <= r.until);
        for (from, data) in std::mem::take(&mut self.early_control) {
            self.handle(from, CH_CONTROL, &data);
        }
        self.end_streams(t);
        t.poll(now);
        while let Some(p) = t.receive() {
            self.handle(p.from, p.channel, &p.data);
            self.end_streams(t);
        }
        let timeout = self.cfg.timeout_us;
        let silent: Vec<PeerId> = self
            .remotes
            .iter()
            .filter(|(_, r)| match r.last_heard {
                Some(h) => now.saturating_sub(h) > timeout,
                None => false,
            })
            .map(|(p, _)| *p)
            .collect();
        for p in silent {
            self.drop_peer(p);
            t.forget(p);
        }
        // Clients from the starting list that never speak are timed from the first poll.
        for r in self.remotes.values_mut() {
            r.last_heard.get_or_insert(now);
        }
    }

    /// Nothing still queued for a dropped peer may reach the next one at its address. What
    /// came from there is kept, not forgotten: it may be the next one's hello.
    fn end_streams(&mut self, t: &mut dyn Transport) {
        for peer in self.gone.drain(..) {
            t.restart(peer);
        }
    }

    fn drop_peer(&mut self, peer: PeerId) {
        if let Some(r) = self.remotes.remove(&peer) {
            self.gone.push(peer);
            self.outbox.retain(|(p, _)| *p != peer);
            self.awaiting_snapshot.retain(|p| *p != peer);
            for (_, peers) in &mut self.making {
                peers.retain(|p| *p != peer);
            }
            if r.watching {
                return; // nothing in the roster to undo
            }
            self.slots.remove(&r.slot);
            self.names.remove(&r.slot);
            self.names_changed = true;
            self.leaves.push(r.slot);
            if self.cfg.rejoin_grace_us > 0 {
                self.reserved.insert(
                    r.slot,
                    Reserved {
                        peer,
                        token: r.token,
                        until: self.now.saturating_add(self.cfg.rejoin_grace_us),
                    },
                );
            }
            self.events
                .push_back(SessionEvent::PeerLost { slot: r.slot, peer });
        }
    }

    /// The reserved slot `from` may take back: its own address, or the token it was given.
    fn reserved_for(&self, from: PeerId, token: Option<u64>) -> Option<u8> {
        self.reserved
            .iter()
            .find(|(_, r)| r.peer == from || (token.is_some_and(|t| t != 0 && t == r.token)))
            .map(|(s, _)| *s)
            .filter(|s| !self.rejoins.iter().any(|(_, taken)| taken == s))
    }

    fn handle(&mut self, from: PeerId, channel: u8, data: &[u8]) {
        let now = self.now;
        let mut r = Reader::new(data);
        let kind = r.u8();
        if let Some(rem) = self.remotes.get_mut(&from) {
            rem.last_heard = Some(now);
        }
        match (channel, kind) {
            (CH_FAST, Some(INPUTS)) => self.inputs(from, &mut r),
            (CH_CONTROL, Some(HELLO)) => {
                let second = r.u8();
                let token = if second == Some(2) { r.u64() } else { None };
                // No tag at the end: an older peer, or one without a build tag.
                let theirs = r.bytes().unwrap_or_default();
                if theirs != self.cfg.build.as_bytes() {
                    self.refuse(from, theirs, "");
                    return;
                }
                // No content after the tag: a peer without mods.
                if r.bytes().unwrap_or_default() != self.cfg.content.as_bytes() {
                    self.refuse(from, theirs, OTHER_CONTENT);
                    return;
                }
                // No version: a build from before streams; it could not read our frames. From
                // a player already in the session it is no hello of a game at all (a damaged
                // or forged packet) and changes nothing.
                if r.u8() != Some(SESSION_VERSION) {
                    if !self.remotes.contains_key(&from) {
                        self.refuse(from, theirs, OTHER_VERSION);
                    }
                    return;
                }
                let name = read_name(&mut r).unwrap_or_default();
                if let Some(rem) = self.remotes.get_mut(&from) {
                    if !rem.greeted {
                        rem.greeted = true; // it was in the starting list
                        let slot = rem.slot;
                        if slot != WATCHER_SLOT {
                            self.said_names.insert(from, name);
                            self.name_slot(slot, from);
                        }
                        return;
                    }
                    // Its game was started again at the same address, before the host noticed
                    // that the old one was gone.
                    self.drop_peer(from);
                }
                if second == Some(1) {
                    let watchers =
                        self.remotes.values().filter(|r| r.watching).count() + self.watch_joins.len();
                    if from != self.local && watchers < MAX_WATCHERS && !self.watch_joins.contains(&from) {
                        self.watch_joins.push(from);
                    }
                } else {
                    if from == self.local {
                        return;
                    }
                    self.say_name(from, name);
                    if let Some(slot) = self.reserved_for(from, token) {
                        if !self.rejoins.iter().any(|(p, _)| *p == from) {
                            self.rejoins.push((from, slot));
                        }
                    } else if self.cfg.late_join && !self.joins.contains(&from) {
                        self.joins.push(from);
                    }
                }
            }
            (CH_CONTROL, Some(HASH)) => {
                // One from before the last welcome, or while the session goes back, is of a
                // state this peer no longer has.
                let Some((slot, epoch)) = self
                    .remotes
                    .get(&from)
                    .filter(|r| r.resumed)
                    .map(|r| (r.slot, r.epoch))
                else {
                    return;
                };
                let (Some(tick), Some(h), Some(theirs)) = (r.u64(), r.bytes(), r.u32()) else {
                    return;
                };
                if h.len() > MAX_HASH_LEN || theirs != epoch {
                    return;
                }
                self.their_hashes.insert((tick, from), (slot, h.to_vec()));
                if self.their_hashes.len() > MAX_THEIR_HASHES {
                    self.their_hashes.pop_last(); // the furthest ahead of the host
                }
                self.compare_hashes();
            }
            (CH_CONTROL, Some(BYE)) => {
                self.drop_peer(from);
                self.joins.retain(|p| *p != from);
                self.watch_joins.retain(|p| *p != from);
                self.rejoins.retain(|(p, _)| *p != from);
                self.said_names.remove(&from);
            }
            (CH_CONTROL, Some(RESUME)) => {
                let (Some(slot), Some(tick), Some(token), Some(line)) = (r.u8(), r.u64(), r.u64(), r.u16())
                else {
                    return;
                };
                // A tick of another line is not one of ours: no frames lead on from it.
                let tick = (line == self.line).then_some(tick);
                if !self.remotes.contains_key(&from) {
                    let name = read_name(&mut r).unwrap_or_default();
                    self.say_name(from, name);
                }
                self.resume(from, slot, tick, token);
            }
            _ => {}
        }
    }

    /// Keeps the name of a peer who has no slot yet. Hellos that never lead to a slot do not
    /// pile up names.
    fn say_name(&mut self, from: PeerId, name: String) {
        if self.said_names.len() < usize::from(self.cfg.max_players) * 2
            || self.said_names.contains_key(&from)
        {
            self.said_names.insert(from, name);
        }
    }

    /// Tells a peer of another build tag (decision 0618) or with other content (`reason`,
    /// decision 0620) that it gets no slot. The message is the host's build tag, then the
    /// reason when there is one.
    fn refuse(&mut self, from: PeerId, theirs: &[u8], reason: &str) {
        if from == self.local {
            return;
        }
        let mut w = Writer::with(REFUSE);
        w.bytes(self.cfg.build.as_bytes());
        if !reason.is_empty() {
            w.bytes(reason.as_bytes());
            if self.remotes.contains_key(&from) {
                self.drop_peer(from);
            }
        }
        self.outbox.push((from, w.buf));
        self.events.push_back(SessionEvent::Refused {
            peer: from,
            theirs: String::from_utf8_lossy(theirs).into_owned(),
            reason: reason.into(),
        });
    }

    /// A client's input batches and progress (`INPUTS`).
    fn inputs(&mut self, from: PeerId, r: &mut Reader) {
        let next_tick = self.next_tick;
        let Some(rem) = self.remotes.get_mut(&from) else {
            return;
        };
        let (Some(needed), Some(first), Some(count)) = (r.u64(), r.u32(), r.u16()) else {
            return;
        };
        let mut batches = Vec::with_capacity(usize::from(count).min(64));
        for _ in 0..count {
            let Some(n) = r.u16() else { return };
            let mut batch = Vec::with_capacity(usize::from(n).min(64));
            for _ in 0..n {
                let (Some(a), Some(v)) = (r.u16(), r.f32()) else {
                    return;
                };
                // What no honest client sends: every peer would refuse the frame it is in.
                if usize::from(a) < self.cfg.actions.len()
                    && v.is_finite()
                    && batch.len() < MAX_BATCH
                    && batch.iter().all(|&(b, _)| b != a)
                {
                    batch.push((a, v));
                }
            }
            batches.push(batch);
        }
        // An older peer sends no welcome number: its progress is read as before.
        let epoch = r.u32();
        let gap_end = r.u64().unwrap_or(0);
        let held = u64::from(r.u16().unwrap_or(0));
        let tick_us = Micros::from(r.u16().unwrap_or(0)) * TICK_COST_UNIT;
        if rem.resumed && epoch.is_none_or(|e| e == rem.epoch) {
            // Of packets that overtook each other the furthest counts.
            let ran = needed.min(next_tick).saturating_sub(held);
            if rem.ran.is_none_or(|old| ran >= old) {
                rem.ran = Some(ran);
                rem.tick_us = tick_us;
            }
            rem.best_lag = rem.best_lag.min(next_tick - ran);
            // No client can need a frame this host has not made.
            let now_needed = rem.needed.max(needed.min(next_tick));
            if now_needed > rem.needed {
                // The frame before it reached the client: a round-trip sample from when it
                // was made (it includes the client's wait for its next send). Not after a
                // resend: the frame may have come with it, long after it was made.
                if !rem.resent
                    && let Some(&at) = self.made.get(&(now_needed - 1))
                {
                    let sample = self.now.saturating_sub(at);
                    rem.srtt = (rem.srtt * 7 + sample) / 8;
                }
                rem.needed = now_needed;
                rem.needed_moved = self.now;
                rem.resent = false;
            }
            if needed == rem.needed {
                rem.gap_end = gap_end.min(next_tick);
            }
        }
        if rem.watching {
            return; // a watcher only confirms frames; its input batches are not read
        }
        // Streams (decision 0812): the packet's number, then (index and kind, value) pairs.
        // Only a newer packet's values count; a value of another kind than the settings say
        // is no honest client's and is dropped.
        if let Some(seq) = r.u32() {
            let newer = rem
                .stream_seq
                .is_none_or(|old| seq.wrapping_sub(old).wrapping_sub(1) < u32::MAX / 2);
            let n = r.u8().unwrap_or(0);
            if newer {
                rem.stream_seq = Some(seq);
                rem.streams.resize(self.cfg.streams.len(), None);
                for _ in 0..n {
                    let Some((i, v)) = decode_stream(r) else { break };
                    if let (Some(spec), Some(slot)) = (
                        self.cfg.streams.get(usize::from(i)),
                        rem.streams.get_mut(usize::from(i)),
                    ) && v.is(spec.kind)
                    {
                        *slot = Some(v);
                    }
                }
            }
        }
        for (i, batch) in batches.into_iter().enumerate() {
            let seq = first.wrapping_add(i as u32);
            if seq.wrapping_sub(rem.next_seq) < MAX_WAITING as u32 {
                rem.early.entry(seq).or_insert(batch);
            }
        }
        while rem.ready.len() < MAX_WAITING
            && let Some(b) = rem.early.remove(&rem.next_seq)
        {
            rem.ready.push_back(b);
            rem.next_seq = rem.next_seq.wrapping_add(1);
        }
    }

    /// A player carried over from the old host says it is at `tick` (decision 0576). Behind
    /// this host's first own frame and within the frames kept: it gets those frames. Past it
    /// (it ran old host frames this host never got) or too far behind: a snapshot. Unknown to this host (dropped already,
    /// or its join never reached this host): it takes its slot back if it may.
    fn resume(&mut self, from: PeerId, slot: u8, tick: Option<u64>, token: u64) {
        let next = self.next_tick;
        let first = self.frames.keys().next().copied().unwrap_or(next);
        let last = self.own_from.map_or(next, |own| own.min(next));
        match self.remotes.get_mut(&from) {
            Some(rem) if !rem.resumed && !rem.watching => {
                if token != 0 {
                    rem.token = token;
                }
                if let Some(tick) = tick.filter(|t| (first..=last).contains(t)) {
                    rem.needed = tick;
                    rem.next_send = tick;
                    rem.resumed = true;
                } else if !self.awaiting_snapshot.contains(&from) {
                    self.awaiting_snapshot.push(from);
                }
            }
            Some(_) => {} // a repeat, or a watcher
            None => {
                if from == self.local || self.rejoins.iter().any(|(p, _)| *p == from) {
                    return;
                }
                if let Some(s) = self.reserved_for(from, Some(token)) {
                    self.rejoins.push((from, s));
                } else if slot < self.cfg.max_players
                    && !self.slots.contains_key(&slot)
                    && !self.reserved.contains_key(&slot)
                    && !self.rejoins.iter().any(|(_, s)| *s == slot)
                {
                    self.rejoins.push((from, slot));
                } else if self.cfg.late_join && !self.joins.contains(&from) {
                    self.joins.push(from);
                }
            }
        }
    }

    fn compare_hashes(&mut self) {
        let keys: Vec<(u64, PeerId)> = self.their_hashes.keys().copied().collect();
        for (tick, peer) in keys {
            if let Some(own) = self.own_hashes.get(&tick) {
                let Some((slot, theirs)) = self.their_hashes.remove(&(tick, peer)) else {
                    continue;
                };
                self.compared += 1;
                if &theirs != own {
                    self.differed += 1;
                    self.events.push_back(SessionEvent::Desync { slot, tick });
                    let mut w = Writer::with(DESYNC);
                    w.u64(tick);
                    self.outbox.push((peer, w.buf));
                }
            } else if self.own_hashes.keys().next().is_some_and(|&first| tick < first) {
                self.their_hashes.remove(&(tick, peer)); // too old to check
            }
        }
    }

    /// Whether to hash after running the frame for `tick - 1` (call with the sim's tick).
    pub fn should_hash(&self, tick: u64) -> bool {
        self.cfg.hash_interval > 0 && tick.is_multiple_of(self.cfg.hash_interval)
    }

    /// The host's own state hash at `tick` (the sim's tick after stepping).
    pub fn record_hash(&mut self, tick: u64, hash: &[u8]) {
        self.own_hashes.insert(tick, hash.to_vec());
        while self.own_hashes.len() > 64 {
            self.own_hashes.pop_first();
        }
        self.compare_hashes();
    }

    /// Builds the frame for [`Host::next_tick`]. Run it on the host's sim like any other
    /// frame, then call [`Host::flush`]. If [`Host::needs_snapshot`] is true afterwards,
    /// pass a snapshot of the sim (now at the next tick) to [`Host::provide_snapshot`].
    /// A host that took over first hands out the old host's frames it had not run yet.
    pub fn next_frame(&mut self) -> Frame {
        if let Some(f) = self.replay.pop_front() {
            // Already in `frames`: players behind get it as the old host made it.
            self.next_tick += 1;
            self.trim();
            return f;
        }
        let tick = self.next_tick;
        let mut f = Frame {
            tick,
            ..Frame::default()
        };
        if let Some(first) = self.pending_first.take() {
            f.roster.extend(first);
        }
        for slot in std::mem::take(&mut self.leaves) {
            f.roster.push(RosterEvent::Leave { slot });
            // The next player in this slot starts from no stream values (a `Leave` clears them).
            self.stamped.retain(|&(s, _), _| s != slot);
        }
        for (peer, wanted) in std::mem::take(&mut self.rejoins) {
            let slot = if self.slots.contains_key(&wanted) {
                match self.free_slot() {
                    Some(s) => s,
                    None => continue,
                }
            } else {
                wanted
            };
            let token = self.reserved.remove(&slot).map(|r| r.token);
            self.add_remote(peer, slot, tick + 1, token);
            self.name_slot(slot, peer);
            if let Some(r) = self.remotes.get_mut(&peer) {
                r.last_heard = Some(self.now);
                r.greeted = true;
            }
            f.roster.push(RosterEvent::Join { slot, peer });
            self.awaiting_snapshot.push(peer);
            self.events.push_back(SessionEvent::Rejoined { slot, peer });
        }
        for peer in std::mem::take(&mut self.joins) {
            if self.remotes.contains_key(&peer) {
                continue;
            }
            let Some(slot) = self.free_slot() else {
                // Said once: the peer's game reports it instead of waiting for a welcome.
                // A copy: `refuse` takes `&mut self`, so it cannot also borrow the settings.
                let build = self.cfg.build.clone();
                self.said_names.remove(&peer);
                self.refuse(peer, build.as_bytes(), SESSION_FULL);
                continue;
            };
            self.add_remote(peer, slot, tick + 1, None);
            self.name_slot(slot, peer);
            if let Some(r) = self.remotes.get_mut(&peer) {
                r.last_heard = Some(self.now);
                r.greeted = true;
            }
            f.roster.push(RosterEvent::Join { slot, peer });
            self.awaiting_snapshot.push(peer);
        }
        for peer in std::mem::take(&mut self.watch_joins) {
            if self.remotes.contains_key(&peer) {
                continue;
            }
            let mut r = Remote::new(WATCHER_SLOT, true, tick + 1, Some(self.now), 0);
            r.greeted = true;
            self.remotes.insert(peer, r);
            self.awaiting_snapshot.push(peer);
            self.names_changed = true; // the watcher has none yet
        }
        stamp(&mut self.local_batches, self.local_slot, &mut f.inputs);
        for r in self.remotes.values_mut().filter(|r| !r.watching) {
            stamp(&mut r.ready, r.slot, &mut f.inputs);
        }
        if self.plays() {
            stamp_streams(
                &mut self.stamped,
                self.local_slot,
                &self.local_streams,
                &mut f.streams,
            );
        }
        for r in self.remotes.values().filter(|r| !r.watching) {
            stamp_streams(&mut self.stamped, r.slot, &r.streams, &mut f.streams);
        }
        let mut w = Writer::new();
        encode_frame(&mut w, &f);
        self.frames.insert(tick, w.buf);
        self.made.insert(tick, self.now);
        self.next_tick += 1;
        self.trim();
        f
    }

    /// Who fell behind or caught up since the last frame (decision 0819). A player is behind
    /// when the frame `behind_ticks` past the next one it has to run was made longer ago than
    /// a round trip: frames on their way do not count, at any speed. Back in step at half.
    fn note_lag(&mut self) {
        let limit = self.cfg.behind_ticks;
        if limit == 0 {
            return;
        }
        for r in self.remotes.values_mut().filter(|r| !r.watching) {
            let Some(ran) = r.ran else { continue };
            let tick = ran + if r.behind { limit / 2 } else { limit };
            let wait = r.srtt + r.srtt / 4 + RESEND_MARGIN;
            // A frame no longer kept is one this client has confirmed.
            let late = tick < self.next_tick
                && self
                    .made
                    .get(&tick)
                    .is_none_or(|&at| self.now.saturating_sub(at) > wait);
            if late != r.behind {
                r.behind = late;
                self.events.push_back(if late {
                    SessionEvent::Behind {
                        slot: r.slot,
                        ticks: self.next_tick - ran,
                    }
                } else {
                    SessionEvent::Caught { slot: r.slot }
                });
            }
        }
    }

    /// Drops a client that fell too far behind and says why, as far as one message gets it
    /// there (its time-out tells it otherwise).
    fn drop_slow(&mut self, peer: PeerId) {
        self.drop_peer(peer);
        let mut w = Writer::with(REFUSE);
        w.bytes(self.cfg.build.as_bytes())
            .bytes(TOO_FAR_BEHIND.as_bytes());
        self.outbox.push((peer, w.buf));
    }

    /// Drops clients too far behind and the frames every client has confirmed.
    fn trim(&mut self) {
        self.note_lag();
        let max_lag = match self.cfg.max_lag_ticks {
            0 => MAX_HISTORY,
            n => n,
        };
        let next = self.next_tick;
        let slow: Vec<PeerId> = self
            .remotes
            .iter()
            .filter(|(_, r)| {
                r.ran
                    .is_some_and(|ran| next.saturating_sub(ran) > max_lag.saturating_add(r.best_lag))
            })
            .map(|(p, _)| *p)
            .collect();
        for p in slow {
            self.drop_slow(p);
        }
        let oldest = self
            .remotes
            .values()
            .map(|r| r.needed)
            .min()
            .unwrap_or(self.next_tick);
        let behind: Vec<PeerId> = self
            .remotes
            .iter()
            .filter(|(_, r)| self.next_tick - r.needed.min(self.next_tick) > MAX_HISTORY)
            .map(|(p, _)| *p)
            .collect();
        for p in behind {
            self.drop_peer(p);
        }
        let keep = oldest.min(self.next_tick);
        self.frames = self.frames.split_off(&keep);
        self.made = self.made.split_off(&keep);
    }

    pub fn needs_snapshot(&self) -> bool {
        !self.awaiting_snapshot.is_empty()
    }

    /// Sends `snapshot` (the sim's state at [`Host::next_tick`]) to every peer that joined
    /// in the last frame, or that a migration left ahead of this host. Made on the tick: a
    /// big world uses [`Host::begin_snapshot`] and [`Host::finish_snapshot`] instead.
    pub fn provide_snapshot(&mut self, snapshot: &[u8]) {
        if let Some(tick) = self.begin_snapshot() {
            self.finish_snapshot(tick, snapshot);
        }
    }

    /// Off the tick (decision 0815): the peers waiting for a snapshot now wait for the one
    /// of the returned tick, [`Host::next_tick`]. Copy the sim's state now (it is at that
    /// tick, for example with `Sim::capture_state`), make the bytes on another thread
    /// ([`crate::sim::pack_snapshot`]) and hand them to [`Host::finish_snapshot`]. The frames
    /// from that tick are kept for them meanwhile. `None` when nobody waits.
    pub fn begin_snapshot(&mut self) -> Option<u64> {
        if self.awaiting_snapshot.is_empty() {
            return None;
        }
        let tick = self.next_tick;
        let peers = std::mem::take(&mut self.awaiting_snapshot);
        for p in &peers {
            if let Some(r) = self.remotes.get_mut(p) {
                r.needed = tick;
            }
        }
        self.making.push((tick, peers));
        Some(tick)
    }

    /// Ticks whose snapshot [`Host::begin_snapshot`] asked for and that are not finished.
    pub fn snapshots_making(&self) -> Vec<u64> {
        self.making.iter().map(|(t, _)| *t).collect()
    }

    /// The snapshot of `tick` asked for by [`Host::begin_snapshot`] is ready: every peer
    /// waiting for it that is still here gets its welcome from that tick.
    pub fn finish_snapshot(&mut self, tick: u64, snapshot: &[u8]) {
        let Some(i) = self.making.iter().position(|(t, _)| *t == tick) else {
            return;
        };
        let (_, peers) = self.making.remove(i);
        // One copy for every joiner of this tick when it goes in parts.
        let shared: Option<Arc<[u8]>> = (snapshot.len() > INLINE_SNAPSHOT).then(|| Arc::from(snapshot));
        for peer in peers {
            let Some(r) = self.remotes.get_mut(&peer) else {
                continue;
            };
            r.restart_at(tick);
            r.resumed = true;
            self.welcome_at(peer, tick, Some(snapshot), shared.as_ref());
        }
    }

    /// Sends a client the current state again (after a desync). `snapshot` is the sim's
    /// state at [`Host::next_tick`].
    pub fn resync(&mut self, slot: u8, snapshot: &[u8]) {
        let Some(&peer) = self.slots.get(&slot) else {
            return;
        };
        let next = self.next_tick;
        if let Some(r) = self.remotes.get_mut(&peer) {
            r.restart_at(next);
            r.resumed = true;
            self.send_welcome(peer, Some(snapshot));
        }
    }

    /// Takes the whole session back to an earlier state (decision 0819): a save, a snapshot
    /// kept from before, or where a replay was sought to. Restore it on the host's sim first
    /// (`tick` is then the sim's tick, and `in_world` the slots its
    /// [`NetPlayers`](crate::sim::NetPlayers) holds); [`crate::sim::resume_from`] does both.
    ///
    /// Every player and watcher now waits for a snapshot of that state: give it with
    /// [`Host::provide_snapshot`], or off the tick with [`Host::begin_snapshot`], before the
    /// next [`Host::next_frame`]. That frame is for `tick` again. It lets go of every action
    /// of the players the state holds and brings in those who are here now, and each player
    /// sends all it holds again, so nobody is left with a key pressed from then.
    pub fn resume_from(&mut self, tick: u64, in_world: &[u8]) {
        self.line = self.line.wrapping_add(1);
        self.next_tick = tick;
        self.frames.clear();
        self.made.clear();
        self.replay.clear();
        self.own_from = None;
        self.own_hashes.clear();
        self.their_hashes.clear();
        self.stamped.clear();
        self.leaves.clear(); // the first frame's roster says who is here
        self.making.clear();
        self.local_last = unknown_actions(&self.cfg);
        self.local_batches.clear();
        let leaves = in_world.iter().map(|&slot| RosterEvent::Leave { slot });
        let joins = self
            .slots
            .iter()
            .map(|(&slot, &peer)| RosterEvent::Join { slot, peer });
        self.pending_first = Some(leaves.chain(joins).collect());
        for r in self.remotes.values_mut() {
            r.restart_at(tick);
            r.ready.clear();
            r.upload = None;
            r.resumed = false; // no frames go to it, and no hash or progress counts, until its welcome
        }
        self.awaiting_snapshot = self.remotes.keys().copied().collect();
    }

    /// Sends every client the frames it has not confirmed, plus queued control messages.
    pub fn flush(&mut self, t: &mut dyn Transport) {
        for (peer, msg) in std::mem::take(&mut self.outbox) {
            let _ = t.send(peer, Delivery::Reliable, CH_CONTROL, &msg);
        }
        if std::mem::take(&mut self.names_changed) && !self.remotes.is_empty() {
            let mut w = Writer::with(NAMES);
            w.u8(self.names.len() as u8);
            for (&slot, name) in &self.names {
                w.u8(slot).bytes(name.as_bytes());
            }
            for &peer in self.remotes.keys() {
                let _ = t.send(peer, Delivery::Reliable, CH_CONTROL, &w.buf);
            }
        }
        let (now, line) = (self.now, self.line);
        for (peer, r) in self.remotes.iter_mut().filter(|(_, r)| r.resumed) {
            r.next_send = r.next_send.max(r.needed);
            // Frames the client lacks go again only after a resend time without progress:
            // until then they are on their way, or the repeats below bring them. Only the
            // hole goes again when the client has frames after it; everything sent since
            // `needed` when it has none.
            let wait = r.srtt + r.srtt / 4 + RESEND_MARGIN;
            if r.needed < r.next_send && now.saturating_sub(r.needed_moved) > wait && now >= r.next_resend {
                let end = if r.gap_end > r.needed {
                    r.gap_end
                } else {
                    r.next_send
                };
                r.fill = Some((r.needed, end));
                r.next_resend = now.saturating_add(r.srtt);
                r.resent = true;
            }
            let mut packets = MAX_FRAME_PACKETS;
            if let Some((from, end)) = r.fill {
                let from = from.max(r.needed);
                r.fill = None;
                if from < end {
                    let (sent, next) = send_frames(t, *peer, r, (line, &self.frames), from, end, packets);
                    packets -= sent;
                    r.fill = (next < end).then_some((next, end));
                }
            }
            // What the last flushes sent first goes again, then anything new: each frame is
            // in this many flushes in a row without waiting for a round trip.
            let from = r.sent_from[0].max(r.needed).min(r.next_send);
            r.sent_from.rotate_left(1);
            r.sent_from[FRAME_REPEATS - 2] = r.next_send;
            let (_, next) = send_frames(t, *peer, r, (line, &self.frames), from, u64::MAX, packets.max(1));
            r.next_send = r.next_send.max(next);
            send_parts(t, *peer, r, self.cfg.snapshot_rate, now, &mut self.events);
        }
    }

    /// Takes the next event, if any.
    pub fn event(&mut self) -> Option<SessionEvent> {
        self.events.pop_front()
    }
}

/// A welcome as read, before it is taken.
struct Welcome {
    slot: u8,
    start: u64,
    line: u16,
    /// Token, welcome number and roster (absent from a host of an older build).
    extra: Option<(u64, u32, BTreeMap<u8, PeerId>)>,
}

/// A welcome whose snapshot is still coming in parts.
struct Incoming {
    welcome: Welcome,
    epoch: u32,
    total: usize,
    bytes: Vec<u8>,
    reported: u64,
}

/// The client side.
pub struct Client {
    cfg: LockstepConfig,
    host: PeerId,
    slot: Option<u8>,
    start: Option<u64>,
    next_tick: u64,
    frames: BTreeMap<u64, Frame>,
    last: BTreeMap<u16, f32>,
    next_seq: u32,
    unacked: BTreeMap<u32, Vec<(u16, f32)>>,
    events: VecDeque<SessionEvent>,
    outbox: Vec<Vec<u8>>,
    last_heard: Option<Micros>,
    host_lost: bool,
    /// A watcher: runs the frames, sends no inputs (decision 0573).
    watching: bool,
    /// Every player's slot and peer, as of the last frame run.
    roster: BTreeMap<u8, PeerId>,
    /// The last frames run, encoded, oldest first (with host migration only): what this
    /// client serves to players behind it if it becomes host.
    ran: VecDeque<(u64, Vec<u8>)>,
    /// Hosts given up on (decision 0576).
    lost: BTreeSet<PeerId>,
    /// This client has the lowest slot left and waits for [`Client::into_host`].
    promoted: bool,
    /// `RESUME` and `HELLO` from other peers, kept for when this client takes over.
    early_control: Vec<(PeerId, Vec<u8>)>,
    /// The number of the last welcome (sent back in `INPUTS`).
    epoch: u32,
    /// The rejoin token of the last welcome (0: none).
    token: u64,
    /// This player's latest rounded stream values, sent in every input packet with the
    /// packet's number (decision 0812).
    streams: Vec<Option<StreamValue>>,
    stream_seq: u32,
    /// A welcome waiting for the rest of its snapshot (decision 0815).
    incoming: Option<Incoming>,
    /// The line of the last welcome, and the line `frames` are of (decision 0819). They
    /// differ while the session goes back and the welcome has not come yet.
    line: u16,
    frames_line: u16,
    /// Smoothed cost of a tick on this machine, in microseconds.
    tick_us: Micros,
    /// Reported behind.
    behind: bool,
    /// This player's name, and everyone's by slot as the host last said (decision 0817).
    name: String,
    names: BTreeMap<u8, String>,
    /// The host said goodbye.
    host_left: bool,
}

impl Client {
    /// A client of `host`. It says hello at once; a host that does not know it yet treats
    /// that as a request to join.
    pub fn new(cfg: LockstepConfig, host: PeerId) -> Self {
        // The tag and the content go into the first message and stay in cfg.
        let first = hello(0, None, &cfg, "");
        Self {
            cfg,
            host,
            slot: None,
            start: None,
            next_tick: 0,
            frames: BTreeMap::new(),
            last: BTreeMap::new(),
            next_seq: 0,
            unacked: BTreeMap::new(),
            events: VecDeque::new(),
            outbox: vec![first],
            last_heard: None,
            host_lost: false,
            watching: false,
            roster: BTreeMap::new(),
            ran: VecDeque::new(),
            lost: BTreeSet::new(),
            promoted: false,
            early_control: Vec::new(),
            epoch: 0,
            token: 0,
            streams: Vec::new(),
            stream_seq: 0,
            incoming: None,
            line: 0,
            frames_line: 0,
            tick_us: 0,
            behind: false,
            name: String::new(),
            names: BTreeMap::new(),
            host_left: false,
        }
    }

    /// Gives this player a name ([`clean_name`]) that the others see in
    /// [`Client::names`] (decision 0817). Call it on a new client, before its first flush.
    pub fn named(mut self, name: &str) -> Self {
        self.name = clean_name(name);
        // The hello is the only message a new client has queued; the name goes at its end, in
        // place of the empty one.
        if let Some(first) = self.outbox.first_mut() {
            let mut w = Writer::new();
            w.bytes(self.name.as_bytes());
            first.truncate(first.len().saturating_sub(4)); // an empty text is its length alone
            first.extend_from_slice(&w.buf);
        }
        self
    }

    /// What the players call themselves, by slot; a player who gave no name is not in it.
    pub fn names(&self) -> &BTreeMap<u8, String> {
        &self.names
    }

    /// A client that only watches `host`'s session: no slot, no inputs. The host welcomes it
    /// with a snapshot, so [`SessionEvent::Welcomed`] always carries one.
    pub fn watching(cfg: LockstepConfig, host: PeerId) -> Self {
        let mut c = Self::new(cfg, host);
        c.watching = true;
        c.outbox = vec![hello(1, None, &c.cfg, "")];
        c
    }

    /// A player coming back after a drop, from a new address or a new run of the game, with
    /// the token of its last welcome ([`Client::rejoin_token`]). Within the host's grace time
    /// it gets its slot back with a snapshot (decision 0577); after it, a plain join.
    pub fn rejoin(cfg: LockstepConfig, host: PeerId, token: u64) -> Self {
        let mut c = Self::new(cfg, host);
        c.outbox = vec![hello(2, Some(token), &c.cfg, "")];
        c
    }

    /// Whether this client was made with [`Client::watching`].
    pub fn is_watching(&self) -> bool {
        self.watching
    }

    pub fn slot(&self) -> Option<u8> {
        self.slot
    }

    /// The peer this client follows (changes when the host migrates).
    pub fn host(&self) -> PeerId {
        self.host
    }

    /// Every player's slot and peer as of the last frame run.
    pub fn roster(&self) -> &BTreeMap<u8, PeerId> {
        &self.roster
    }

    /// The token to rejoin this slot with from another address ([`Client::rejoin`]); keep it
    /// with the session's address. `None` before a welcome or from a host of an older build.
    pub fn rejoin_token(&self) -> Option<u64> {
        (self.token != 0).then_some(self.token)
    }

    /// The tick the next frame will be for.
    pub fn next_tick(&self) -> u64 {
        self.next_tick
    }

    /// Frames ready to run, in a row.
    pub fn buffered(&self) -> usize {
        if self.start.is_none() || self.frames_line != self.line {
            return 0;
        }
        // No frame before `next_tick` is kept, so without a hole the last one says it.
        let held = self.frames.len() as u64;
        if let Some((&last, _)) = self.frames.last_key_value()
            && last - self.next_tick + 1 == held
        {
            return held as usize;
        }
        let mut n = 0;
        while self.frames.contains_key(&(self.next_tick + n as u64)) {
            n += 1;
        }
        n
    }

    /// How many frames to run this fixed step: none when empty, one normally, more to catch
    /// up when the buffer grew (after a stall or a join).
    pub fn frames_due(&self) -> usize {
        if self.promoted {
            return 0; // the frames left are the new host's to hand out
        }
        match self.buffered() {
            0 => 0,
            n if n > 4 => n - 2,
            _ => 1,
        }
    }

    /// What one tick just cost this machine (`took`, measured by the caller): the host hears
    /// the average (decision 0819, [`Host::lag`]).
    pub fn note_tick(&mut self, took: Micros) {
        self.tick_us = if self.tick_us == 0 {
            took
        } else {
            (self.tick_us * 7 + took) / 8
        };
    }

    /// Tells the game once when this machine holds more frames than it runs, and once when it
    /// is back in step.
    fn note_lag(&mut self) {
        let limit = self.cfg.behind_ticks;
        let (Some(slot), false) = (self.slot, limit == 0) else {
            return;
        };
        let ticks = self.buffered() as u64;
        let late = ticks > if self.behind { limit / 2 } else { limit };
        if late != self.behind {
            self.behind = late;
            self.events.push_back(if late {
                SessionEvent::Behind { slot, ticks }
            } else {
                SessionEvent::Caught { slot }
            });
        }
    }

    /// This player's current action values. Ignored until the host has welcomed us.
    pub fn set_local(&mut self, values: &BTreeMap<String, f32>) {
        if self.slot.is_none() || self.watching {
            return;
        }
        self.streams = round_streams(&self.cfg, values);
        let d = diff(&self.cfg, &mut self.last, values);
        for batch in d.chunks(MAX_BATCH) {
            self.unacked.insert(self.next_seq, batch.to_vec());
            self.next_seq = self.next_seq.wrapping_add(1);
        }
    }

    pub fn poll(&mut self, t: &mut dyn Transport, now: Micros) {
        t.poll(now);
        while let Some(p) = t.receive() {
            if p.from != self.host {
                // A survivor may reach this peer before it notices the host is gone.
                if self.cfg.host_migration
                    && p.channel == CH_CONTROL
                    && matches!(p.data.first(), Some(&RESUME | &HELLO))
                    && self.early_control.len() < MAX_EARLY_CONTROL
                {
                    self.early_control.push((p.from, p.data));
                }
                continue;
            }
            self.last_heard = Some(now);
            self.handle(p.channel, &p.data);
        }
        if self.promoted {
            return;
        }
        self.note_lag();
        let heard = *self.last_heard.get_or_insert(now);
        let left = std::mem::take(&mut self.host_left);
        if !self.host_lost && (left || now.saturating_sub(heard) > self.cfg.timeout_us) {
            if self.cfg.host_migration {
                self.migrate(t, now);
            } else {
                self.host_lost = true;
                self.events.push_back(SessionEvent::HostLost);
            }
        }
    }

    /// The host fell silent: give it up and follow the lowest slot left, or take over.
    fn migrate(&mut self, t: &mut dyn Transport, now: Micros) {
        let old = self.host;
        self.lost.insert(old);
        t.forget(old);
        match next_host(&self.roster, &self.lost) {
            Some((slot, _)) if Some(slot) == self.slot && !self.watching => {
                self.promoted = true;
                self.events
                    .push_back(SessionEvent::Promoted { tick: self.next_tick });
            }
            Some((slot, peer)) => {
                self.host = peer;
                self.last_heard = Some(now);
                // Frames of the old host not run yet may differ from the new host's.
                self.frames.clear();
                self.frames_line = self.line;
                self.incoming = None;
                self.unacked.clear();
                self.next_seq = 0;
                self.epoch = 0;
                self.last = unknown_actions(&self.cfg);
                self.outbox.clear();
                if self.watching {
                    self.start = None;
                    self.outbox.push(hello(1, None, &self.cfg, &self.name));
                } else if let Some(s) = self.slot {
                    let mut w = Writer::with(RESUME);
                    w.u8(s)
                        .u64(self.next_tick)
                        .u64(self.token)
                        .u16(self.line)
                        .bytes(self.name.as_bytes());
                    self.outbox.push(w.buf);
                } else {
                    self.outbox.push(hello(0, None, &self.cfg, &self.name));
                }
                self.events.push_back(SessionEvent::HostMigrated { slot, peer });
            }
            None => {
                self.host_lost = true;
                self.events.push_back(SessionEvent::HostLost);
            }
        }
    }

    fn handle(&mut self, channel: u8, data: &[u8]) {
        let mut r = Reader::new(data);
        match (channel, r.u8()) {
            (CH_FAST, Some(FRAMES)) => {
                let (Some(acked), Some(line), Some(first), Some(count)) =
                    (r.u32(), r.u16(), r.u64(), r.u16())
                else {
                    return;
                };
                self.unacked.retain(|&s, _| s.wrapping_sub(acked) < u32::MAX / 2);
                // A first tick near the end of u64 would overflow below; no real session
                // gets there (found by the hostile-input test, TLS-8).
                if first.checked_add(count as u64).is_none() {
                    return;
                }
                if line != self.frames_line {
                    if !later_line(line, self.frames_line) {
                        return; // on its way since before the session went back
                    }
                    // The session went back: the welcome follows, and the frames held are of
                    // ticks that will be made again.
                    self.frames.clear();
                    self.frames_line = line;
                }
                // Before its welcome nothing says where the new line starts.
                let from = if line == self.line { self.next_tick } else { 0 };
                for i in 0..count as u64 {
                    let Some(f) = decode_frame(&mut r, first + i) else {
                        return;
                    };
                    if f.tick >= from {
                        self.frames.entry(f.tick).or_insert(f);
                    }
                }
            }
            (CH_CONTROL, Some(WELCOME)) => {
                let (Some(slot), Some(start), Some(has)) = (r.u8(), r.u64(), r.u8()) else {
                    return;
                };
                // 1: the snapshot is here; 2: its size, and the bytes follow in parts.
                let (snapshot, parts) = match has {
                    1 => match r.bytes() {
                        Some(b) => (Some(b.to_vec()), None),
                        None => return,
                    },
                    2 => match r.u32().map(|n| n as usize) {
                        Some(n) if n <= MAX_SNAPSHOT_BYTES => (None, Some(n)),
                        _ => return,
                    },
                    _ => (None, None),
                };
                // Fields a host of an older build does not send.
                let mut extra = None;
                if let (Some(token), Some(epoch)) = (r.u64(), r.u32()) {
                    let mut roster = BTreeMap::new();
                    for _ in 0..r.u8().unwrap_or(0) {
                        let (Some(s), Some(p)) = (r.u8(), r.u64()) else {
                            return;
                        };
                        roster.insert(s, PeerId(p));
                    }
                    extra = Some((token, epoch, roster));
                }
                let line = r.u16().unwrap_or(0);
                let w = Welcome {
                    slot,
                    start,
                    line,
                    extra,
                };
                match parts {
                    Some(total) => {
                        let Some(epoch) = w.extra.as_ref().map(|e| e.1) else {
                            return;
                        };
                        self.incoming = Some(Incoming {
                            welcome: w,
                            epoch,
                            total,
                            // Grows with the parts; never reserved from a size the wire gave.
                            bytes: Vec::new(),
                            reported: 0,
                        });
                    }
                    None => {
                        self.incoming = None;
                        self.accept(w, snapshot);
                    }
                }
            }
            (CH_CONTROL, Some(SNAPSHOT_PART)) => {
                let (Some(epoch), Some(offset), Some(part)) = (r.u32(), r.u32(), r.bytes()) else {
                    return;
                };
                let Some(inc) = self.incoming.as_mut() else {
                    return;
                };
                // Parts come in order on the reliable channel; one of an older welcome, out of
                // place or past the size said is no honest host's.
                if epoch != inc.epoch
                    || offset as usize != inc.bytes.len()
                    || inc.bytes.len() + part.len() > inc.total
                {
                    return;
                }
                inc.bytes.extend_from_slice(part);
                let (done, total) = (inc.bytes.len() as u64, inc.total as u64);
                if done >= inc.reported + PROGRESS_STEP || done == total {
                    inc.reported = done;
                    self.events.push_back(SessionEvent::JoinProgress {
                        peer: self.host,
                        done,
                        total,
                    });
                }
                if done == total
                    && let Some(inc) = self.incoming.take()
                {
                    self.accept(inc.welcome, Some(inc.bytes));
                }
            }
            (CH_CONTROL, Some(DESYNC)) => {
                if let Some(tick) = r.u64() {
                    self.events.push_back(SessionEvent::Desynced { tick });
                }
            }
            (CH_CONTROL, Some(NAMES)) => {
                let mut names = BTreeMap::new();
                for _ in 0..r.u8().unwrap_or(0) {
                    let (Some(slot), Some(name)) = (r.u8(), read_name(&mut r)) else {
                        return;
                    };
                    names.insert(slot, name);
                }
                self.names = names;
            }
            // The host leaves (decision 0817): no time-out to wait for.
            (CH_CONTROL, Some(BYE)) => self.host_left = true,
            (CH_CONTROL, Some(REFUSE)) if !self.host_lost => {
                // The host's build tag, then the reason when it is not the tag.
                let theirs = String::from_utf8_lossy(r.bytes().unwrap_or_default()).into_owned();
                let reason = r.bytes().map(|b| String::from_utf8_lossy(b).into_owned());
                // Refused: the session is over for this client; no time-out follows.
                self.host_lost = true;
                self.start = None;
                self.frames.clear();
                self.events.push_back(SessionEvent::Refused {
                    peer: self.host,
                    theirs,
                    reason: reason.unwrap_or_default(),
                });
            }
            _ => {}
        }
    }

    /// Takes a welcome whose snapshot (if any) is complete.
    fn accept(&mut self, w: Welcome, snapshot: Option<Vec<u8>>) {
        if let Some((token, epoch, roster)) = w.extra {
            self.token = token;
            self.epoch = epoch;
            if snapshot.is_some() {
                self.roster = roster;
            }
        }
        if snapshot.is_some() {
            // Frames run before a snapshot do not lead up to it.
            self.ran.clear();
            // The state may be from before a change this player made: say all it holds again.
            if self.start.is_some() {
                self.last = unknown_actions(&self.cfg);
            }
        }
        if w.line != self.frames_line {
            self.frames.clear(); // of another line
            self.frames_line = w.line;
        }
        self.line = w.line;
        self.slot = Some(w.slot);
        self.start = Some(w.start);
        self.next_tick = w.start;
        self.frames = self.frames.split_off(&w.start);
        self.events.push_back(SessionEvent::Welcomed {
            slot: w.slot,
            start_tick: w.start,
            snapshot,
        });
    }

    /// The next frame to run, in order.
    pub fn next_frame(&mut self) -> Option<Frame> {
        self.start?;
        if self.promoted {
            return None;
        }
        if self.frames_line != self.line {
            return None; // the session goes back: these follow the welcome on its way
        }
        let f = self.frames.remove(&self.next_tick)?;
        self.next_tick += 1;
        apply_roster(&mut self.roster, &f.roster);
        if self.cfg.host_migration {
            let mut w = Writer::new();
            encode_frame(&mut w, &f);
            self.ran.push_back((f.tick, w.buf));
            if self.ran.len() > KEEP_RAN {
                self.ran.pop_front();
            }
        }
        Some(f)
    }

    /// After [`SessionEvent::Promoted`]: this player becomes the session's host, at the
    /// tick its sim is at (decision 0576). It first hands out the old host's frames it had
    /// received but not run ([`Host::next_frame`] returns them unchanged), then its own with
    /// the old host's `Leave`. The other players come back with `RESUME`; one that stays
    /// silent is dropped after the time-out like any player. `None` for a watcher or a
    /// client that was never welcomed.
    pub fn into_host(self, now: Micros) -> Option<Host> {
        let Client {
            cfg,
            slot,
            next_tick,
            mut frames,
            roster,
            ran,
            lost,
            early_control,
            watching,
            streams,
            line,
            frames_line,
            names,
            ..
        } = self;
        if frames_line != line {
            frames.clear(); // of a state this player never got
        }
        if watching {
            return None;
        }
        let slot = slot?;
        let local = *roster.get(&slot)?;
        let grace = cfg.rejoin_grace_us;
        let local_last = unknown_actions(&cfg);
        let mut cfg = cfg;
        // The player who takes over keeps its slot, so the new host plays whatever the
        // settings said for the old one (a dedicated server hands over to a player).
        cfg.host_plays = true;
        let mut h = Host::empty(cfg, local, slot, next_tick);
        h.now = now;
        h.line = line;
        h.local_last = local_last;
        h.local_streams = streams;
        h.names = names;
        h.names_changed = true;
        h.frames = ran.into_iter().collect();
        let mut roster = roster;
        let mut tick = next_tick;
        while let Some(f) = frames.remove(&tick) {
            apply_roster(&mut roster, &f.roster);
            let mut w = Writer::new();
            encode_frame(&mut w, &f);
            h.frames.insert(tick, w.buf);
            h.replay.push_back(f);
            tick += 1;
        }
        h.own_from = Some(tick);
        let first = h.frames.keys().next().copied().unwrap_or(next_tick);
        for (&s, &p) in &roster {
            if s == slot || p == local {
                continue;
            }
            if lost.contains(&p) {
                h.names.remove(&s);
                h.leaves.push(s);
                h.events.push_back(SessionEvent::PeerLost { slot: s, peer: p });
                if grace > 0 {
                    h.reserved.insert(
                        s,
                        Reserved {
                            peer: p,
                            token: 0,
                            until: now.saturating_add(grace),
                        },
                    );
                }
                continue;
            }
            h.slots.insert(s, p);
            let mut r = Remote::new(s, false, first, None, 0);
            r.resumed = false;
            r.greeted = true;
            h.remotes.insert(p, r);
        }
        h.early_control = early_control;
        Some(h)
    }

    pub fn should_hash(&self, tick: u64) -> bool {
        self.cfg.hash_interval > 0 && tick.is_multiple_of(self.cfg.hash_interval)
    }

    /// Sends this client's state hash at `tick` to the host for comparison.
    pub fn record_hash(&mut self, tick: u64, hash: &[u8]) {
        let mut w = Writer::with(HASH);
        w.u64(tick).bytes(hash).u32(self.epoch);
        self.outbox.push(w.buf);
    }

    /// Says goodbye (the host frees the slot at once instead of after the time-out).
    pub fn leave(&mut self) {
        self.outbox.push(vec![BYE]);
    }

    /// Sends unacknowledged input batches and what we have received.
    pub fn flush(&mut self, t: &mut dyn Transport) {
        if self.promoted {
            return;
        }
        for msg in std::mem::take(&mut self.outbox) {
            let _ = t.send(self.host, Delivery::Reliable, CH_CONTROL, &msg);
        }
        let needed = self.next_tick + self.buffered() as u64;
        // The stream block goes last and always fits: at most 32 streams of 14 bytes.
        let mut tail = Writer::new();
        if !self.streams.is_empty() && !self.watching {
            tail.u32(self.stream_seq)
                .u8(self.streams.iter().flatten().count() as u8);
            for (i, v) in self.streams.iter().enumerate() {
                if let Some(v) = v {
                    encode_stream(&mut tail, i as u8, v);
                }
            }
            self.stream_seq = self.stream_seq.wrapping_add(1);
        }
        let mut w = Writer::with(INPUTS);
        w.u64(needed);
        let first = self.unacked.keys().next().copied().unwrap_or(self.next_seq);
        w.u32(first);
        let count_at = w.len();
        w.u16(0);
        let mut count = 0u16;
        for b in self.unacked.values() {
            // Room stays for the welcome number, the hole's end, the lag and the streams.
            if w.len() + 2 + b.len() * 6 + 16 + tail.len() > MAX_UNRELIABLE {
                break;
            }
            w.u16(b.len() as u16);
            for &(a, v) in b {
                w.u16(a).f32(v);
            }
            count += 1;
        }
        w.buf[count_at..count_at + 2].copy_from_slice(&count.to_le_bytes());
        // The first frame it has after the one it needs: the host fills only the hole.
        let gap_end = self.frames.range(needed..).next().map_or(0, |(t, _)| *t);
        let held = self.buffered().min(usize::from(u16::MAX)) as u16;
        let cost = (self.tick_us / TICK_COST_UNIT).min(Micros::from(u16::MAX)) as u16;
        w.u32(self.epoch).u64(gap_end).u16(held).u16(cost).raw(&tail.buf);
        let _ = t.send(self.host, Delivery::Unreliable, CH_FAST, &w.buf);
    }

    pub fn event(&mut self) -> Option<SessionEvent> {
        self.events.pop_front()
    }
}
