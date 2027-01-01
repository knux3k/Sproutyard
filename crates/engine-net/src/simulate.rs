//! Runs a whole networked session in one process: a host and clients, each with its own
//! copy of the sim, over a [`LoopbackNet`] with chosen latency, jitter, loss and
//! duplication, on virtual time. Every peer makes seeded random input. The result says
//! whether every copy ended in the same state, plus stalls, lag and traffic. This is the
//! `net_simulate` operation and the CI proof that a scene is safe to network.

use crate::desync::{self, DesyncBundle, DesyncRecorder, DesyncReport};
use crate::lockstep::{Client, Host, LockstepConfig, SessionEvent, WATCHER_SLOT};
use crate::loopback::{LinkConditions, LoopbackNet, LoopbackSocket, Mix};
use crate::pace::HostPace;
use crate::recording::SessionRecording;
use crate::reliable::Endpoint;
use crate::rollback::{RollbackConfig, RollbackEvent, RollbackSession};
use crate::rollback_sim::RollbackSim;
use crate::sim::{apply_frame, encode_snapshot, pack_snapshot, restore_snapshot, resume_from};
use crate::stream::{StreamValue, TEST_AGE_WRAP_MS, test_stream_values, test_streams};
use crate::transport::{Micros, Transport};
use engine_core::{Registry, Sim};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const STEP: Micros = 16_667;
/// Most bytes of one peer's recording (with `go_back_at`).
const RECORDING_LIMIT: usize = 64 << 20;
/// Steps in which the host makes no tick before a run is given up.
const STUCK: u64 = 20_000;

/// How the session runs (decision 0566).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NetMode {
    /// Host-stamped lockstep: nobody guesses, everyone feels the round trip to the host.
    #[default]
    Lockstep,
    /// Rollback: every player runs its own input at once, guesses the others' and corrects
    /// by restoring a snapshot. A fixed roster: joins, drops, watchers and migration are
    /// lockstep only.
    Rollback,
}

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct SimulateOptions {
    /// Players at the start, including the host when it plays (1..=8).
    pub players: u8,
    /// The host holds slot 0 and plays (default). False: a host that only runs the session,
    /// like a dedicated server (decision 0811); `players` are then all clients.
    pub host_plays: bool,
    /// Ticks the host runs.
    pub ticks: u64,
    /// Seed of the sims, the inputs and the network.
    pub seed: u64,
    pub link: LinkConditions,
    /// Compare state hashes every this many ticks (0 = never).
    pub hash_interval: u64,
    /// Actions that travel. Empty: the scene's action map, else `move_x`, `move_y`, `jump`.
    pub actions: Vec<String>,
    /// Chance per tick per action that a player changes it (to -1, 0 or 1).
    pub input_change: f64,
    /// A player who joins at this host tick (gets a snapshot).
    pub late_join_at: Option<u64>,
    /// A client slot whose game vanishes at `drop_at` (host frees the slot after a time-out).
    pub drop_slot: Option<u8>,
    pub drop_at: Option<u64>,
    /// Watching peers (decision 0573): no slot, no input, a snapshot at the join. They count
    /// in `all_equal` and are listed in `peers` with slot 255.
    pub watchers: u8,
    /// Host tick at which the watchers join (default 0).
    pub watch_join_at: Option<u64>,
    /// Keep desync reports (decision 0575): every peer keeps checkpoints at its hash ticks;
    /// on the first desync of each peer, it and the host make bundles and the report compares
    /// them (`desync_reports`).
    pub desync_reports: bool,
    /// The host's game vanishes at this host tick. Host migration is on for the run, so the
    /// player with the lowest slot takes over (decision 0576). Needs 2 players or more.
    pub host_drop_at: Option<u64>,
    /// The player dropped by `drop_slot` and `drop_at` comes back at this host tick, from a
    /// new address with its rejoin token (decision 0577).
    pub rejoin_at: Option<u64>,
    /// How long a dropped player's slot is kept, in milliseconds. 0: none, or 30,000 when
    /// `rejoin_at` is set.
    pub rejoin_grace_ms: u64,
    /// Lockstep (default) or rollback.
    pub mode: NetMode,
    /// Rollback: local input runs this many ticks after it is read (0 to 15).
    pub input_delay: u8,
    /// Rollback: ticks a player may run past the last confirmed one (1 to 60).
    pub max_rollback: u16,
    /// Every player also streams two poses (`hand_l`, `hand_r`) and two amounts (`grip_l`,
    /// `grip_r`) that change on every tick (decision 0812). The first pose's x carries the
    /// time it was sampled, so the report can say how old a stamped value was.
    pub streams: bool,
    /// Every peer's link, host included, in kilobits a second each way (0: no limit): a
    /// datagram waits for the ones before it, and a queue over half a second drops (decision
    /// 0815).
    pub rate_kbit: f64,
    /// Bytes a second of snapshot to each joiner (decision 0815). Default 250,000.
    pub snapshot_rate: u32,
    /// This client's machine runs only `slow_speed` ticks for each of normal speed (decision
    /// 0819): the host reports it behind and drops it at `max_lag_ticks`.
    pub slow_slot: Option<u8>,
    pub slow_speed: f64,
    /// Ticks a client may fall behind before it is dropped. Default 1,800.
    pub max_lag_ticks: u64,
    /// At this host tick the session goes back to the state it had at tick `go_back_to`, once
    /// (decision 0819). Every peer then also keeps a recording, and the report says whether
    /// each one runs again to its final state (`recordings_equal`).
    pub go_back_at: Option<u64>,
    pub go_back_to: u64,
}

impl Default for SimulateOptions {
    fn default() -> Self {
        Self {
            players: 2,
            host_plays: true,
            ticks: 600,
            seed: 1,
            link: LinkConditions {
                latency_ms: 40.0,
                jitter_ms: 10.0,
                loss: 0.02,
                duplicate: 0.0,
            },
            hash_interval: 60,
            actions: Vec::new(),
            input_change: 0.05,
            late_join_at: None,
            drop_slot: None,
            drop_at: None,
            watchers: 0,
            watch_join_at: None,
            desync_reports: false,
            host_drop_at: None,
            rejoin_at: None,
            rejoin_grace_ms: 0,
            mode: NetMode::Lockstep,
            input_delay: 0,
            max_rollback: RollbackConfig::default().max_rollback,
            streams: false,
            rate_kbit: 0.0,
            snapshot_rate: crate::lockstep::SNAPSHOT_RATE,
            slow_slot: None,
            slow_speed: 0.5,
            max_lag_ticks: crate::lockstep::MAX_LAG_TICKS,
            go_back_at: None,
            go_back_to: 0,
        }
    }
}

/// What rollback cost, over all players (`mode: rollback`).
#[derive(Clone, Debug, Default, Serialize, PartialEq, schemars::JsonSchema)]
pub struct RollbackReport {
    pub input_delay: u8,
    pub max_rollback: u16,
    /// Rollbacks per second of play, per player on average.
    pub rollbacks_per_second: f64,
    /// Ticks run again per second of play, per player on average: the extra simulation cost
    /// (each costs one tick plus, per rollback, one restore).
    pub rerun_ticks_per_second: f64,
    /// Average and deepest rollback, in ticks.
    pub mean_depth: f64,
    pub max_depth: u64,
    /// Steps a player waited at `max_rollback`, over all players.
    pub stalls: u64,
    /// Steps a player skipped to let slower ones catch up, over all players.
    pub sync_waits: u64,
    /// Scripts whose module state a restore loses (`script.module_state`): a rollback can make
    /// such a game drift apart. Keep that state on entities.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, schemars::JsonSchema)]
pub struct PeerReport {
    pub slot: u8,
    /// Fixed steps where a welcomed client had no frame to run.
    pub stalls: u64,
    /// Most ticks this peer was behind the host.
    pub max_behind: u64,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    pub resends: u64,
    /// Hash at the host's final tick (absent for a dropped peer).
    pub final_hash: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, schemars::JsonSchema)]
pub struct SimulateReport {
    /// Every peer still playing ended in the host's state.
    pub all_equal: bool,
    pub final_tick: u64,
    pub host_hash: String,
    /// (slot, tick) of each hash mismatch the session itself reported.
    pub desyncs: Vec<(u8, u64)>,
    /// Hash comparisons made by the session protocol.
    pub hash_checks: u64,
    pub actions: Vec<String>,
    pub peers: Vec<PeerReport>,
    /// Host bytes sent per tick, average.
    pub host_bytes_per_tick: f64,
    /// Virtual seconds of play.
    pub seconds: f64,
    /// With `desync_reports`: per peer's first desync, the host's state against the peer's,
    /// as `desync_compare` answers.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<serde_json::Value>")]
    pub desync_reports: Vec<DesyncReport>,
    /// Bundles that could not be made.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub desync_errors: Vec<String>,
    /// Bundle files written (`desync_dir`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bundles: Vec<String>,
    /// Host migrations (`host_drop_at`): the new host's slot and the tick it took over at.
    /// `host_hash` is then the last host's, and a former host is listed in `peers` without a
    /// final hash.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub migrations: Vec<(u8, u64)>,
    /// The slot the player of `rejoin_at` was welcomed into (the dropped slot when the rejoin
    /// came within the grace time).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rejoined_slot: Option<u8>,
    /// With `mode: rollback`: rollback counts and costs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rollback: Option<RollbackReport>,
    /// The largest datagram sent by any peer, transport header included.
    pub largest_datagram: usize,
    /// With `streams`: the oldest a stream value was when the host stamped it into a frame,
    /// in milliseconds from its sample (the trip from client to host plus the wait for a
    /// tick).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_age_ms: Option<u64>,
    /// The largest snapshot sent, compressed, and its size unpacked (decision 0815).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_unpacked_bytes: Option<u64>,
    /// The `late_join_at` player: seconds from its hello to its welcome being complete, and
    /// the longest wait between two of its progress reports.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub join_seconds: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub join_progress_gap_seconds: Option<f64>,
    /// Datagrams dropped by a full link queue (`rate_kbit`).
    #[serde(skip_serializing_if = "is_zero")]
    pub queue_drops: u64,
    /// (slot, host tick) each time the host reported a player behind, and back in step
    /// (decision 0819).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub behind: Vec<(u8, u64)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub caught: Vec<(u8, u64)>,
    /// (slot, host tick) of each player the host let go: silent too long or too far behind.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lost: Vec<(u8, u64)>,
    /// With `go_back_at`: every peer's own recording ran again to that peer's final state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recordings_equal: Option<bool>,
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

struct Peer {
    /// Order of creation, 1 up (the host is 0): the argument `make_sim` gets.
    index: usize,
    t: Endpoint<LoopbackSocket>,
    client: Client,
    sim: Option<Sim>,
    slot: u8,
    rng: Mix,
    values: BTreeMap<String, f32>,
    stalls: u64,
    max_behind: u64,
    gone: bool,
    recorder: Option<DesyncRecorder>,
    /// Ticks the host said differed, not yet made into a bundle.
    desynced: Vec<u64>,
    /// This peer already made its bundle (one per peer: later checks repeat the same news).
    reported: bool,
    /// Ticks a slow machine may still run (`slow_slot`).
    credit: f64,
    recording: Option<SessionRecording>,
}

/// Copies the state for everyone waiting for a snapshot and hands it over, compressed. Off
/// the tick (decision 0815): the tick copies the state; the scene text and the compression
/// would run on a worker, here at once on virtual time. Returns the bytes sent and unpacked.
fn give_snapshot(host: &mut Host, sim: &mut Sim, registry: &Registry) -> Option<(u64, u64)> {
    let tick = host.begin_snapshot()?;
    let s = pack_snapshot(sim.capture_state(), registry);
    host.finish_snapshot(tick, &s);
    let unpacked = s
        .get(8..16)
        .and_then(|b| b.try_into().ok())
        .map_or(0, u64::from_le_bytes);
    Some((s.len() as u64, unpacked))
}

/// Makes this peer's bundle for the first tick the host named, once.
fn take_desyncs(
    p: &mut Peer,
    cfg: &LockstepConfig,
    bundles: &mut Vec<DesyncBundle>,
    errors: &mut Vec<String>,
) {
    let ticks = std::mem::take(&mut p.desynced);
    let (Some(rec), Some(sim), Some(&tick)) = (p.recorder.as_ref(), p.sim.as_mut(), ticks.first()) else {
        return;
    };
    if p.reported {
        return;
    }
    p.reported = true;
    match rec.bundle(sim, cfg, p.slot, tick) {
        Ok(b) => bundles.push(b),
        Err(e) => errors.push(format!("slot {} at tick {tick}: {e}", p.slot)),
    }
}

fn random_values(rng: &mut Mix, actions: &[String], p: f64, values: &mut BTreeMap<String, f32>) {
    for a in actions {
        if rng.unit() < p {
            let v = match rng.next() % 3 {
                0 => -1.0,
                1 => 0.0,
                _ => 1.0,
            };
            values.insert(a.clone(), v);
        }
    }
}

/// How old a stamped `hand_l` value was, in milliseconds, from the time its x carries.
fn stamped_age(s: &(u8, u8, StreamValue), now: Micros) -> Option<u64> {
    let (_, 0, StreamValue::Pose { pos, .. }) = s else {
        return None;
    };
    let sampled = u64::try_from(pos[0]).ok()?;
    let ms = (now / 1000) % TEST_AGE_WRAP_MS;
    Some((ms + TEST_AGE_WRAP_MS - sampled) % TEST_AGE_WRAP_MS)
}

/// Where host bundles go: the index of each tick's bundle (`usize::MAX` when it failed).
struct Bundles<'a> {
    made: &'a mut BTreeMap<u64, usize>,
    bundles: &'a mut Vec<DesyncBundle>,
    errors: &'a mut Vec<String>,
}

/// Makes the host's bundle for every wanted tick it has not made yet.
fn host_bundles(
    rec: &DesyncRecorder,
    sim: &mut Sim,
    cfg: &LockstepConfig,
    slot: u8,
    wanted: &[(u8, u64)],
    out: &mut Bundles,
) {
    for &(_, tick) in wanted {
        if out.made.contains_key(&tick) {
            continue;
        }
        match rec.bundle(sim, cfg, slot, tick) {
            Ok(b) => {
                out.made.insert(tick, out.bundles.len());
                out.bundles.push(b);
            }
            Err(e) => {
                out.made.insert(tick, usize::MAX);
                out.errors.push(format!("host at tick {tick}: {e}"));
            }
        }
    }
}

/// Runs the session. `make_sim` loads a fresh copy of the scene with the given seed.
pub fn simulate(
    opts: &SimulateOptions,
    make_sim: &dyn Fn(u64) -> Result<Sim, String>,
) -> Result<SimulateReport, String> {
    simulate_each(opts, &|seed, _| make_sim(seed)).map(|(report, _)| report)
}

/// [`simulate`], with `make_sim` told which peer it loads for (0 the host, then 1, 2, ... in
/// the order peers are created), and the desync bundles returned (with `desync_reports`).
/// A test plants a difference in one peer this way.
pub fn simulate_each(
    opts: &SimulateOptions,
    make_sim: &dyn Fn(u64, usize) -> Result<Sim, String>,
) -> Result<(SimulateReport, Vec<DesyncBundle>), String> {
    if !(1..=8).contains(&opts.players) {
        return Err("players must be 1 to 8".into());
    }
    if !opts.rate_kbit.is_finite() || opts.rate_kbit < 0.0 {
        return Err("rate_kbit is 0 (no limit) or more".into());
    }
    if opts.snapshot_rate == 0 {
        return Err("snapshot_rate must be above 0".into());
    }
    if opts.mode == NetMode::Rollback {
        if !opts.host_plays {
            return Err("rollback has no host: host_plays is for lockstep".into());
        }
        if opts.streams {
            return Err("streams are for lockstep: rollback sends every input".into());
        }
        return simulate_rollback(opts, make_sim).map(|r| (r, Vec::new()));
    }
    if opts.host_drop_at.is_some() && opts.players < 2 {
        return Err("host_drop_at needs 2 players or more".into());
    }
    if opts.rejoin_at.is_some() && (opts.drop_slot.is_none() || opts.drop_at.is_none()) {
        return Err("rejoin_at needs drop_slot and drop_at".into());
    }
    if usize::from(opts.watchers) > crate::lockstep::MAX_WATCHERS {
        return Err(format!("watchers must be 0 to {}", crate::lockstep::MAX_WATCHERS));
    }
    if !(opts.slow_speed.is_finite() && opts.slow_speed > 0.0) {
        return Err("slow_speed must be above 0".into());
    }
    if let Some(at) = opts.go_back_at
        && (opts.go_back_to >= at || at >= opts.ticks || opts.host_drop_at.is_some())
    {
        return Err("go_back_at must be after go_back_to, before the end, and without host_drop_at".into());
    }
    let mut host_sim = make_sim(opts.seed, 0)?;
    let actions = scene_actions(&host_sim, &opts.actions);
    let cfg = LockstepConfig {
        actions: actions.clone(),
        hash_interval: opts.hash_interval,
        timeout_us: 3_000_000,
        max_players: 8,
        host_plays: opts.host_plays,
        late_join: true,
        host_migration: opts.host_drop_at.is_some(),
        rejoin_grace_us: match (opts.rejoin_grace_ms, opts.rejoin_at) {
            (0, Some(_)) => 30_000_000,
            (ms, _) => ms.saturating_mul(1000),
        },
        build: String::new(),
        content: String::new(),
        streams: if opts.streams { test_streams() } else { Vec::new() },
        snapshot_rate: opts.snapshot_rate,
        max_lag_ticks: opts.max_lag_ticks,
        ..LockstepConfig::default()
    };
    let registry = engine_core::module::registry_with(host_sim.modules());
    let net = LoopbackNet::new(opts.seed ^ 0x6e65_7473_696d, opts.link);
    let mut host_t = Endpoint::new(net.endpoint());
    let mut host_id = host_t.local();
    net.set_rate(host_id, opts.rate_kbit);
    let mut peers: Vec<Peer> = Vec::new();
    let recorder = || {
        opts.desync_reports
            .then(|| DesyncRecorder::new(desync::DEFAULT_KEEP))
    };
    let recording = || {
        opts.go_back_at
            .is_some()
            .then(|| SessionRecording::new(RECORDING_LIMIT))
    };
    // `client` is made for the peer's transport by `make_client` (it needs the host's id).
    let new_peer = |net: &LoopbackNet, index: usize, slot_hint: u8, client: Client| {
        let t = Endpoint::new(net.endpoint());
        net.set_rate(t.local(), opts.rate_kbit);
        Peer {
            index,
            t,
            client,
            sim: None,
            slot: slot_hint,
            rng: Mix(opts.seed ^ (0x1000 + slot_hint as u64)),
            values: BTreeMap::new(),
            stalls: 0,
            max_behind: 0,
            gone: false,
            recorder: recorder(),
            desynced: Vec::new(),
            reported: false,
            credit: 0.0,
            recording: recording(),
        }
    };
    // Slot hints: what each client will be given, for its input seed before the welcome.
    let first_client = u8::from(opts.host_plays);
    for i in first_client..opts.players {
        peers.push(new_peer(
            &net,
            peers.len() + 1,
            i,
            Client::new(cfg.clone(), host_id),
        ));
    }
    let ids: Vec<_> = peers.iter().map(|p| p.t.local()).collect();
    let start = host_sim.tick();
    let end = start + opts.ticks;
    let mut host = Host::new(cfg.clone(), host_id, start, &ids);
    let mut host_rng = Mix(opts.seed ^ 0x1000);
    let mut host_values = BTreeMap::new();
    let mut desyncs = Vec::new();
    let mut hash_checks = 0u64;
    let mut host_rec = recorder();
    if let Some(r) = host_rec.as_mut() {
        r.start(&mut host_sim);
    }
    let mut host_recording = recording();
    if let Some(r) = host_recording.as_mut() {
        r.start(&mut host_sim);
    }
    // The state to go back to, kept when the host passes its tick.
    let (mut earlier, mut went_back): (Option<Vec<u8>>, bool) = (None, false);
    let (mut behind, mut caught, mut lost) = (Vec::new(), Vec::new(), Vec::new());
    let mut pace = HostPace::new(STEP, net.now() + STEP);
    let mut bundles: Vec<DesyncBundle> = Vec::new();
    let mut desync_errors: Vec<String> = Vec::new();
    // Host bundles made, by tick (one per tick serves every slot that differed there).
    let mut host_bundled: BTreeMap<u64, usize> = BTreeMap::new();
    // (slot, tick) pairs whose host bundle is wanted: the first desync of each slot.
    let mut wanted: Vec<(u8, u64)> = Vec::new();
    // Each scripted happening runs once, though a new host may pass the same ticks again.
    let (mut late_joined, mut watchers_joined, mut dropped, mut host_dropped) = (false, false, false, false);
    let mut rejoin_index: Option<usize> = None;
    let mut host_alive = true;
    let mut host_slot = host.local_slot();
    let mut migrations: Vec<(u8, u64)> = Vec::new();
    let mut former_hosts: Vec<PeerReport> = Vec::new();
    // Steps since the host last made a tick.
    let (mut stuck, mut last_tick) = (0u64, start);
    let mut stream_age: Option<u64> = None;
    let (mut snapshot_bytes, mut snapshot_unpacked): (Option<u64>, Option<u64>) = (None, None);
    // The late joiner: its index, when it said hello, when it was welcomed, its last progress
    // report and the longest wait between two.
    let mut late_index: Option<usize> = None;
    let (mut late_hello, mut late_welcomed, mut late_last, mut late_gap): (
        Micros,
        Option<Micros>,
        Micros,
        Micros,
    ) = (0, None, 0, 0);
    loop {
        stuck = if host.next_tick() == last_tick {
            stuck + 1
        } else {
            0
        };
        last_tick = host.next_tick();
        if stuck > STUCK {
            return Err(format!(
                "clients did not catch up within {STUCK} extra steps (network too lossy?)"
            ));
        }
        net.advance(STEP);
        let now = net.now();
        if host_alive {
            host.poll(&mut host_t, now);
            if !host_dropped && opts.host_drop_at.is_some_and(|at| host.next_tick() >= start + at) {
                host_dropped = true;
                host_alive = false;
                net.set_down(host_id, true);
                let s = host_t.stats();
                former_hosts.push(PeerReport {
                    slot: host_slot,
                    stalls: 0,
                    max_behind: 0,
                    bytes_sent: s.bytes_sent,
                    bytes_received: s.bytes_received,
                    resends: s.resends,
                    final_hash: None,
                });
            }
        }
        pace.turn(now);
        while host_alive && host.next_tick() < end && pace.due(now, &host_sim.world) {
            let tick = host.next_tick();
            if opts.go_back_at.is_some() && !went_back && tick - start == opts.go_back_to {
                earlier = Some(encode_snapshot(&mut host_sim));
            }
            if !went_back
                && opts.go_back_at == Some(tick - start)
                && let Some(s) = earlier.take()
            {
                went_back = true;
                if !resume_from(&mut host, &mut host_sim, &s) {
                    return Err("the host could not go back to its earlier state".into());
                }
                if let Some(r) = host_rec.as_mut() {
                    r.start(&mut host_sim);
                }
                if let Some(r) = host_recording.as_mut() {
                    r.start(&mut host_sim);
                }
                give_snapshot(&mut host, &mut host_sim, &registry);
                continue;
            }
            if !late_joined && opts.late_join_at == Some(tick - start) {
                late_joined = true;
                let index = peers.len() + 1;
                peers.push(new_peer(
                    &net,
                    index,
                    100 + peers.len() as u8,
                    Client::new(cfg.clone(), host_id),
                ));
                late_index = Some(peers.len() - 1);
                late_hello = now;
                late_last = now;
            }
            if !watchers_joined && tick - start == opts.watch_join_at.unwrap_or(0) {
                watchers_joined = true;
                for i in 0..opts.watchers {
                    let index = peers.len() + 1;
                    peers.push(new_peer(
                        &net,
                        index,
                        WATCHER_SLOT,
                        Client::watching(cfg.clone(), host_id),
                    ));
                    if let Some(p) = peers.last_mut() {
                        p.rng = Mix(opts.seed ^ (0x2000 + i as u64));
                    }
                }
            }
            if !dropped
                && opts.drop_at == Some(tick - start)
                && let Some(p) = peers.iter_mut().find(|p| Some(p.slot) == opts.drop_slot)
            {
                dropped = true;
                p.gone = true;
                net.set_down(p.t.local(), true);
            }
            if rejoin_index.is_none()
                && dropped
                && opts.rejoin_at.is_some_and(|at| tick - start >= at)
                && let Some(gone) = peers.iter().find(|p| p.gone && Some(p.slot) == opts.drop_slot)
            {
                // A new run of the game: a new address, the token of its last welcome.
                let client = Client::rejoin(cfg.clone(), host_id, gone.client.rejoin_token().unwrap_or(0));
                let (index, hint) = (peers.len() + 1, gone.slot);
                peers.push(new_peer(&net, index, hint, client));
                if let Some(p) = peers.last_mut() {
                    p.rng = Mix(opts.seed ^ 0x3000);
                }
                rejoin_index = Some(peers.len() - 1);
            }
            random_values(&mut host_rng, &actions, opts.input_change, &mut host_values);
            if opts.streams {
                test_stream_values(&mut host_rng.0, now, &mut host_values);
            }
            host.set_local(&host_values);
            let frame = host.next_frame();
            if opts.streams {
                let age = frame.streams.iter().filter_map(|s| stamped_age(s, now)).max();
                stream_age = stream_age.max(age);
            }
            apply_frame(&mut host_sim, &cfg, &frame).map_err(|e| e.to_string())?;
            if let Some(r) = host_recording.as_mut() {
                r.frame(&frame);
            }
            host_sim.step();
            pace.stepped(&host_sim.world);
            if let Some(r) = host_rec.as_mut() {
                r.frame(frame);
            }
            if host.should_hash(host_sim.tick()) {
                let h = host_sim.state_hash();
                host.record_hash(host_sim.tick(), h.as_bytes());
                if let Some(r) = host_rec.as_mut() {
                    r.checkpoint(&mut host_sim, &h);
                }
            }
            if let Some((sent, unpacked)) = give_snapshot(&mut host, &mut host_sim, &registry) {
                snapshot_bytes = snapshot_bytes.max(Some(sent));
                snapshot_unpacked = snapshot_unpacked.max(Some(unpacked));
            }
        }
        if host_alive {
            host.flush(&mut host_t);
            while let Some(e) = host.event() {
                match e {
                    SessionEvent::Desync { slot, tick } => {
                        desyncs.push((slot, tick));
                        if !wanted.iter().any(|(s, _)| *s == slot) {
                            wanted.push((slot, tick));
                        }
                    }
                    SessionEvent::Behind { slot, .. } => behind.push((slot, host.next_tick())),
                    SessionEvent::Caught { slot } => caught.push((slot, host.next_tick())),
                    SessionEvent::PeerLost { slot, .. } => lost.push((slot, host.next_tick())),
                    _ => {}
                }
            }
            if let Some(rec) = host_rec.as_ref() {
                let mut out = Bundles {
                    made: &mut host_bundled,
                    bundles: &mut bundles,
                    errors: &mut desync_errors,
                };
                host_bundles(rec, &mut host_sim, &cfg, host_slot, &wanted, &mut out);
            }
        }
        let host_tick = host.next_tick();
        let mut done = host_alive && host_tick >= end;
        let mut promoted: Option<usize> = None;
        for (i, p) in peers.iter_mut().enumerate().filter(|(_, p)| !p.gone) {
            p.client.poll(&mut p.t, now);
            while let Some(e) = p.client.event() {
                if let SessionEvent::Welcomed {
                    slot,
                    start_tick,
                    snapshot,
                } = e
                {
                    p.slot = slot;
                    if late_index == Some(i) && late_welcomed.is_none() {
                        late_welcomed = Some(now);
                        late_gap = late_gap.max(now - late_last);
                    }
                    let mut sim = make_sim(opts.seed, p.index)?;
                    if let Some(s) = snapshot
                        && !restore_snapshot(&mut sim, &s)
                    {
                        return Err("a joining peer could not restore the snapshot".into());
                    }
                    if sim.tick() != start_tick {
                        return Err(format!(
                            "welcome for tick {start_tick} but the sim is at {}",
                            sim.tick()
                        ));
                    }
                    if let Some(r) = p.recorder.as_mut() {
                        r.start(&mut sim);
                    }
                    if let Some(r) = p.recording.as_mut() {
                        r.start(&mut sim);
                    }
                    p.sim = Some(sim);
                } else if let SessionEvent::Desynced { tick } = e {
                    p.desynced.push(tick);
                } else if let SessionEvent::Promoted { .. } = e {
                    promoted = Some(i);
                } else if let SessionEvent::Refused { .. } | SessionEvent::HostLost = e
                    && opts.slow_slot == Some(p.slot)
                {
                    p.gone = true; // the host let the slow machine go
                } else if let SessionEvent::JoinProgress { .. } = e
                    && late_index == Some(i)
                {
                    late_gap = late_gap.max(now - late_last);
                    late_last = now;
                }
            }
            take_desyncs(p, &cfg, &mut bundles, &mut desync_errors);
            if let Some(sim) = p.sim.as_mut() {
                if !p.client.is_watching() {
                    random_values(&mut p.rng, &actions, opts.input_change, &mut p.values);
                    if opts.streams {
                        test_stream_values(&mut p.rng.0, now, &mut p.values);
                    }
                    p.client.set_local(&p.values);
                }
                let mut due = p.client.frames_due();
                if opts.slow_slot == Some(p.slot) {
                    p.credit = (p.credit + opts.slow_speed).min(opts.slow_speed.max(1.0));
                    due = due.min(p.credit as usize);
                    p.credit -= due as f64;
                    p.client.note_tick((STEP as f64 / opts.slow_speed) as Micros);
                }
                if due == 0 && p.client.next_tick() < host_tick {
                    p.stalls += 1;
                }
                for _ in 0..due {
                    let Some(f) = p.client.next_frame() else { break };
                    apply_frame(sim, &cfg, &f).map_err(|e| e.to_string())?;
                    if let Some(r) = p.recording.as_mut() {
                        r.frame(&f);
                    }
                    sim.step();
                    if let Some(r) = p.recorder.as_mut() {
                        r.frame(f);
                    }
                    if p.client.should_hash(sim.tick()) {
                        let h = sim.state_hash();
                        p.client.record_hash(sim.tick(), h.as_bytes());
                        if let Some(r) = p.recorder.as_mut() {
                            r.checkpoint(sim, &h);
                        }
                        hash_checks += 1;
                    }
                }
                p.max_behind = p.max_behind.max(host_tick.saturating_sub(p.client.next_tick()));
            }
            p.client.flush(&mut p.t);
            if !p.gone && p.sim.as_ref().map(|s| s.tick()) != Some(end) {
                done = false;
            }
        }
        if let Some(i) = promoted {
            // The player with the lowest slot left takes over with its own sim and transport.
            let p = peers.remove(i);
            let sim = p.sim.ok_or("a promoted peer has no sim")?;
            let h = p
                .client
                .into_host(now)
                .ok_or("a promoted peer could not become host")?;
            migrations.push((h.local_slot(), h.next_tick()));
            host_slot = h.local_slot();
            host = h;
            host_t = p.t;
            host_id = host_t.local();
            host_sim = sim;
            host_rng = p.rng;
            host_values = p.values;
            host_rec = p.recorder;
            host_alive = true;
            pace = HostPace::new(STEP, now + STEP);
            if let Some(r) = rejoin_index.as_mut()
                && *r > i
            {
                *r -= 1;
            }
            if late_index == Some(i) {
                late_index = None;
            } else if let Some(r) = late_index.as_mut()
                && *r > i
            {
                *r -= 1;
            }
            continue;
        }
        if done {
            // A few more steps so the last hashes reach the host.
            for _ in 0..60 {
                net.advance(STEP);
                let now = net.now();
                for p in peers.iter_mut().filter(|p| !p.gone) {
                    p.client.poll(&mut p.t, now);
                    while let Some(e) = p.client.event() {
                        if let SessionEvent::Desynced { tick } = e {
                            p.desynced.push(tick);
                        }
                    }
                    take_desyncs(p, &cfg, &mut bundles, &mut desync_errors);
                    p.client.flush(&mut p.t);
                }
                host.poll(&mut host_t, now);
                host.flush(&mut host_t);
            }
            while let Some(e) = host.event() {
                if let SessionEvent::Desync { slot, tick } = e {
                    desyncs.push((slot, tick));
                    if !wanted.iter().any(|(s, _)| *s == slot) {
                        wanted.push((slot, tick));
                    }
                }
            }
            if let Some(rec) = host_rec.as_ref() {
                let mut out = Bundles {
                    made: &mut host_bundled,
                    bundles: &mut bundles,
                    errors: &mut desync_errors,
                };
                host_bundles(rec, &mut host_sim, &cfg, host_slot, &wanted, &mut out);
            }
            break;
        }
    }
    let host_hash = host_sim.state_hash();
    let mut all_equal = true;
    let mut reports = Vec::new();
    for p in peers.iter_mut() {
        let final_hash = if p.gone {
            None
        } else {
            p.sim.as_mut().map(|s| s.state_hash())
        };
        if !p.gone && final_hash.as_deref() != Some(host_hash.as_str()) {
            all_equal = false;
        }
        let s = p.t.stats();
        reports.push(PeerReport {
            slot: p.slot,
            stalls: p.stalls,
            max_behind: p.max_behind,
            bytes_sent: s.bytes_sent,
            bytes_received: s.bytes_received,
            resends: s.resends,
            final_hash,
        });
    }
    let recordings_equal = match &host_recording {
        Some(r) => {
            let mut equal = true;
            let all = peers
                .iter()
                .filter(|p| !p.gone)
                .filter_map(|p| p.recording.as_ref());
            for r in std::iter::once(r).chain(all) {
                let mut sim = make_sim(opts.seed, 0)?;
                r.replay(&mut sim, &cfg)?;
                equal &= sim.tick() == end && sim.state_hash() == host_hash;
            }
            Some(equal)
        }
        None => None,
    };
    reports.extend(former_hosts);
    all_equal &= desyncs.is_empty();
    let rejoined_slot = rejoin_index
        .and_then(|i| peers.get(i))
        .and_then(|p| p.client.slot());
    // Each peer's bundle against the host's of the same tick.
    let mut desync_reports = Vec::new();
    let host_made: std::collections::BTreeSet<usize> = host_bundled.values().copied().collect();
    for (_, b) in bundles.iter().enumerate().filter(|(i, _)| !host_made.contains(i)) {
        let Some(h) = host_bundled.get(&b.tick).and_then(|i| bundles.get(*i)) else {
            desync_errors.push(format!(
                "slot {} at tick {}: the host kept no bundle",
                b.slot, b.tick
            ));
            continue;
        };
        match desync::compare(h, b, host_sim.modules(), 8) {
            Ok(r) => desync_reports.push(r),
            Err(e) => desync_errors.push(e),
        }
    }
    let report = SimulateReport {
        all_equal,
        final_tick: end,
        host_hash,
        desyncs,
        hash_checks,
        actions,
        peers: reports,
        host_bytes_per_tick: host_t.stats().bytes_sent as f64 / opts.ticks.max(1) as f64,
        seconds: net.now() as f64 / 1e6,
        desync_reports,
        desync_errors,
        bundles: Vec::new(),
        migrations,
        rejoined_slot,
        rollback: None,
        largest_datagram: net.largest_datagram(),
        stream_age_ms: stream_age,
        snapshot_bytes,
        snapshot_unpacked_bytes: snapshot_unpacked,
        join_seconds: late_welcomed.map(|w| (w - late_hello) as f64 / 1e6),
        join_progress_gap_seconds: late_welcomed.map(|_| late_gap as f64 / 1e6),
        queue_drops: net.queue_drops(),
        behind,
        caught,
        lost,
        recordings_equal,
    };
    Ok((report, bundles))
}

/// One rollback player in [`simulate_rollback`].
struct RbPeer {
    t: Endpoint<LoopbackSocket>,
    session: RollbackSession,
    driver: RollbackSim,
    sim: Sim,
    rng: Mix,
    values: BTreeMap<String, f32>,
    /// Most ticks this player ran past its confirmed tick.
    max_ahead: u64,
}

/// [`simulate`] with `mode: rollback`: every player runs its own input at once over the
/// simulated link; the run ends when every player has confirmed the last tick, and every
/// sim must then be in the same state. `desyncs` lists hash mismatches between players at
/// confirmed ticks (slot of the player that saw another differ, tick).
fn simulate_rollback(
    opts: &SimulateOptions,
    make_sim: &dyn Fn(u64, usize) -> Result<Sim, String>,
) -> Result<SimulateReport, String> {
    if opts.players < 2 {
        return Err("rollback needs 2 players or more".into());
    }
    if opts.late_join_at.is_some()
        || opts.drop_slot.is_some()
        || opts.watchers > 0
        || opts.host_drop_at.is_some()
        || opts.rejoin_at.is_some()
        || opts.desync_reports
        || opts.slow_slot.is_some()
        || opts.go_back_at.is_some()
    {
        return Err(
            "rollback has a fixed roster: late_join_at, drop_slot, watchers, host_drop_at, rejoin_at, \
             desync_reports, slow_slot and go_back_at are lockstep only"
                .into(),
        );
    }
    let mut sims = Vec::new();
    for i in 0..opts.players {
        sims.push(make_sim(opts.seed, usize::from(i))?);
    }
    let actions = match sims.first() {
        Some(s) => scene_actions(s, &opts.actions),
        None => return Err("no players".into()),
    };
    let cfg = RollbackConfig {
        actions: actions.clone(),
        input_delay: opts.input_delay,
        max_rollback: opts.max_rollback,
        hash_interval: opts.hash_interval,
        timeout_us: 3_000_000,
    };
    let net = LoopbackNet::new(opts.seed ^ 0x6e65_7473_696d, opts.link);
    let ts: Vec<Endpoint<LoopbackSocket>> =
        (0..opts.players).map(|_| Endpoint::new(net.endpoint())).collect();
    let ids: Vec<(u8, crate::transport::PeerId)> =
        ts.iter().enumerate().map(|(i, t)| (i as u8, t.local())).collect();
    let mut peers = Vec::new();
    for ((slot, t), sim) in ts.into_iter().enumerate().zip(sims) {
        let slot = slot as u8;
        let others: Vec<_> = ids.iter().copied().filter(|(s, _)| *s != slot).collect();
        let mut session = RollbackSession::new(cfg.clone(), slot, &others, sim.tick())?;
        let start = sim.tick();
        session.stop_at(start + opts.ticks);
        let driver = RollbackSim::new(&sim, &session)?;
        peers.push(RbPeer {
            t,
            session,
            driver,
            sim,
            rng: Mix(opts.seed ^ (0x1000 + u64::from(slot))),
            values: BTreeMap::new(),
            max_ahead: 0,
        });
    }
    let end = peers.first().map_or(0, |p| p.sim.tick()) + opts.ticks;
    let mut desyncs = Vec::new();
    let limit = opts.ticks + 20_000;
    let mut iterations = 0u64;
    loop {
        iterations += 1;
        if iterations > limit {
            return Err(format!(
                "players did not confirm the last tick within {} extra steps (network too lossy?)",
                limit - opts.ticks
            ));
        }
        net.advance(STEP);
        let now = net.now();
        for p in peers.iter_mut() {
            p.session.poll(&mut p.t, now);
            random_values(&mut p.rng, &actions, opts.input_change, &mut p.values);
            p.session.set_local(&p.values);
            p.driver.step(&mut p.sim, &mut p.session, &mut p.t)?;
            p.max_ahead = p.max_ahead.max(p.session.next_tick() - p.session.confirmed());
            p.session.flush(&mut p.t);
            while let Some(e) = p.session.event() {
                match e {
                    RollbackEvent::Desync { tick, .. } => desyncs.push((p.session.local_slot(), tick)),
                    RollbackEvent::PeerLost { slot, .. } => {
                        return Err(format!("player {slot} was lost (network too lossy?)"));
                    }
                    RollbackEvent::Refused { .. } => return Err("a player was refused".into()),
                }
            }
        }
        if peers
            .iter()
            .all(|p| p.session.confirmed() >= end && p.sim.tick() == end)
        {
            break;
        }
    }
    // A few more steps so the last hashes arrive.
    for _ in 0..30 {
        net.advance(STEP);
        let now = net.now();
        for p in peers.iter_mut() {
            p.session.poll(&mut p.t, now);
            p.session.flush(&mut p.t);
            while let Some(e) = p.session.event() {
                if let RollbackEvent::Desync { tick, .. } = e {
                    desyncs.push((p.session.local_slot(), tick));
                }
            }
        }
    }
    let seconds = opts.ticks as f64 / 60.0;
    let n = f64::from(opts.players);
    let mut rb = RollbackReport {
        input_delay: opts.input_delay,
        max_rollback: opts.max_rollback,
        ..RollbackReport::default()
    };
    let (mut rollbacks, mut rerun) = (0u64, 0u64);
    let mut reports = Vec::new();
    let mut hash_checks = 0;
    for p in peers.iter_mut() {
        let st = p.session.stats();
        rollbacks += st.rollbacks;
        rerun += st.rerun_ticks;
        rb.max_depth = rb.max_depth.max(st.max_depth);
        rb.stalls += st.stalls;
        rb.sync_waits += st.sync_waits;
        hash_checks += st.hash_checks;
        for w in p.driver.warnings() {
            if !rb.warnings.contains(w) {
                rb.warnings.push(w.clone());
            }
        }
        let s = p.t.stats();
        reports.push(PeerReport {
            slot: p.session.local_slot(),
            stalls: st.stalls + st.sync_waits,
            max_behind: p.max_ahead,
            bytes_sent: s.bytes_sent,
            bytes_received: s.bytes_received,
            resends: s.resends,
            final_hash: Some(p.sim.state_hash()),
        });
    }
    rb.rollbacks_per_second = rollbacks as f64 / n / seconds.max(1e-9);
    rb.rerun_ticks_per_second = rerun as f64 / n / seconds.max(1e-9);
    rb.mean_depth = if rollbacks == 0 {
        0.0
    } else {
        rerun as f64 / rollbacks as f64
    };
    let host_hash = reports
        .first()
        .and_then(|r| r.final_hash.clone())
        .unwrap_or_default();
    let all_equal = desyncs.is_empty()
        && reports
            .iter()
            .all(|r| r.final_hash.as_deref() == Some(host_hash.as_str()));
    let host_bytes = reports.first().map_or(0, |r| r.bytes_sent);
    Ok(SimulateReport {
        all_equal,
        final_tick: end,
        host_hash,
        desyncs,
        hash_checks,
        actions,
        peers: reports,
        host_bytes_per_tick: host_bytes as f64 / opts.ticks.max(1) as f64,
        seconds: net.now() as f64 / 1e6,
        desync_reports: Vec::new(),
        desync_errors: Vec::new(),
        bundles: Vec::new(),
        migrations: Vec::new(),
        rejoined_slot: None,
        rollback: Some(rb),
        largest_datagram: net.largest_datagram(),
        stream_age_ms: None,
        snapshot_bytes: None,
        snapshot_unpacked_bytes: None,
        join_seconds: None,
        join_progress_gap_seconds: None,
        queue_drops: net.queue_drops(),
        behind: Vec::new(),
        caught: Vec::new(),
        lost: Vec::new(),
        recordings_equal: None,
    })
}

/// The actions that travel: `chosen`, else the scene's action map, else `jump`, `move_x`,
/// `move_y`.
fn scene_actions(sim: &Sim, chosen: &[String]) -> Vec<String> {
    if !chosen.is_empty() {
        return chosen.to_vec();
    }
    sim.world
        .get_resource::<engine_input::ActionMap>()
        .map(|m| m.actions.keys().cloned().collect::<Vec<_>>())
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| vec!["jump".into(), "move_x".into(), "move_y".into()])
}
