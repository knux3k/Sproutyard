//! Runs a whole networked session in one process: a host and clients, each with its own
//! copy of the sim, over a [`LoopbackNet`] with chosen latency, jitter, loss and
//! duplication, on virtual time. Every peer makes seeded random input. The result says
//! whether every copy ended in the same state, plus stalls, lag and traffic. This is the
//! `net_simulate` operation and the CI proof that a scene is safe to network.

use crate::desync::{self, DesyncBundle, DesyncRecorder, DesyncReport};
use crate::lockstep::{Client, Host, LockstepConfig, SessionEvent, WATCHER_SLOT};
use crate::loopback::{LinkConditions, LoopbackNet, LoopbackSocket, Mix};
use crate::reliable::Endpoint;
use crate::sim::{apply_frame, encode_snapshot, restore_snapshot};
use crate::transport::{Micros, Transport};
use engine_core::Sim;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const STEP: Micros = 16_667;

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct SimulateOptions {
    /// Players at the start, including the host (1..=8).
    pub players: u8,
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
}

impl Default for SimulateOptions {
    fn default() -> Self {
        Self {
            players: 2,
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
        }
    }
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
    if opts.host_drop_at.is_some() && opts.players < 2 {
        return Err("host_drop_at needs 2 players or more".into());
    }
    if opts.rejoin_at.is_some() && (opts.drop_slot.is_none() || opts.drop_at.is_none()) {
        return Err("rejoin_at needs drop_slot and drop_at".into());
    }
    if usize::from(opts.watchers) > crate::lockstep::MAX_WATCHERS {
        return Err(format!("watchers must be 0 to {}", crate::lockstep::MAX_WATCHERS));
    }
    let mut host_sim = make_sim(opts.seed, 0)?;
    let actions = if opts.actions.is_empty() {
        host_sim
            .world
            .get_resource::<engine_input::ActionMap>()
            .map(|m| m.actions.keys().cloned().collect::<Vec<_>>())
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| vec!["jump".into(), "move_x".into(), "move_y".into()])
    } else {
        opts.actions.clone()
    };
    let cfg = LockstepConfig {
        actions: actions.clone(),
        hash_interval: opts.hash_interval,
        timeout_us: 3_000_000,
        max_players: 8,
        late_join: true,
        host_migration: opts.host_drop_at.is_some(),
        rejoin_grace_us: match (opts.rejoin_grace_ms, opts.rejoin_at) {
            (0, Some(_)) => 30_000_000,
            (ms, _) => ms.saturating_mul(1000),
        },
        build: String::new(),
        content: String::new(),
    };
    let net = LoopbackNet::new(opts.seed ^ 0x6e65_7473_696d, opts.link);
    let mut host_t = Endpoint::new(net.endpoint());
    let mut host_id = host_t.local();
    let mut peers: Vec<Peer> = Vec::new();
    let recorder = || {
        opts.desync_reports
            .then(|| DesyncRecorder::new(desync::DEFAULT_KEEP))
    };
    // `client` is made for the peer's transport by `make_client` (it needs the host's id).
    let new_peer = |net: &LoopbackNet, index: usize, slot_hint: u8, client: Client| {
        let t = Endpoint::new(net.endpoint());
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
        }
    };
    for i in 1..opts.players {
        peers.push(new_peer(
            &net,
            usize::from(i),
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
    let mut host_slot = 0u8;
    let mut migrations: Vec<(u8, u64)> = Vec::new();
    let mut former_hosts: Vec<PeerReport> = Vec::new();
    let mut iterations = 0u64;
    let limit = opts.ticks + 20_000;
    loop {
        iterations += 1;
        if iterations > limit {
            return Err(format!(
                "clients did not catch up within {} extra steps (network too lossy?)",
                limit - opts.ticks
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
        if host_alive && host.next_tick() < end {
            let tick = host.next_tick();
            if !late_joined && opts.late_join_at == Some(tick - start) {
                late_joined = true;
                let index = peers.len() + 1;
                peers.push(new_peer(
                    &net,
                    index,
                    100 + peers.len() as u8,
                    Client::new(cfg.clone(), host_id),
                ));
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
            host.set_local(&host_values);
            let frame = host.next_frame();
            apply_frame(&mut host_sim, &cfg, &frame).map_err(|e| e.to_string())?;
            host_sim.step();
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
            if host.needs_snapshot() {
                let s = encode_snapshot(&mut host_sim);
                host.provide_snapshot(&s);
            }
        }
        if host_alive {
            host.flush(&mut host_t);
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
                    p.sim = Some(sim);
                } else if let SessionEvent::Desynced { tick } = e {
                    p.desynced.push(tick);
                } else if let SessionEvent::Promoted { .. } = e {
                    promoted = Some(i);
                }
            }
            take_desyncs(p, &cfg, &mut bundles, &mut desync_errors);
            if let Some(sim) = p.sim.as_mut() {
                if !p.client.is_watching() {
                    random_values(&mut p.rng, &actions, opts.input_change, &mut p.values);
                    p.client.set_local(&p.values);
                }
                let due = p.client.frames_due();
                if due == 0 && p.client.next_tick() < host_tick {
                    p.stalls += 1;
                }
                for _ in 0..due {
                    let Some(f) = p.client.next_frame() else { break };
                    apply_frame(sim, &cfg, &f).map_err(|e| e.to_string())?;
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
            if p.sim.as_ref().map(|s| s.tick()) != Some(end) {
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
            if let Some(r) = rejoin_index.as_mut()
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
    };
    Ok((report, bundles))
}
