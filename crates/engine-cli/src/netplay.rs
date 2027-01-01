//! `sproutyard netplay host|join`: one peer of a co-op lockstep session per process, over
//! real UDP sockets, with a bad network put in front of each socket (decision 0565).
//!
//! This is the step between the one-process proof (`net_simulate`, virtual time) and two
//! machines: separate operating-system processes, real sockets, the real clock. Every peer
//! makes seeded random input on the scene's actions, so a run is a soak test; each prints
//! one report with its state hash at the last tick, and equal hashes mean every copy stayed
//! in step.
//!
//! With `--relay` the peers meet in a room on a relay, by join code, instead of at an address
//! (decision 0818, [`crate::netlink`]).
//!
//! Ownership: each process owns one `Sim` and one `Endpoint<Wire>` (the socket, the reliability layer's buffers and the held datagrams all live in it). The
//! session objects (`Host`, `Client`) borrow the endpoint for each call (`&mut dyn
//! Transport`), the way a C library takes a context pointer per call. Nothing is shared
//! between threads. The clock is read here only: `engine-net` takes `now` as an argument.
//!
//! Output is bounded: one JSON report on stdout, at most [`MAX_EVENTS`] events in it, and
//! nothing on stderr except a refusal and, for `netplay host --relay`, each join code.

use crate::netlink::{self, Wire};
use engine_agent::Agent;
use engine_core::{Diagnostic, Errors, Sim};
use engine_core::{Registry, StateCapture};
use engine_net::desync::{self, DesyncRecorder};
use engine_net::sim::pack_snapshot;
use engine_net::stream::{StreamSpec, test_stream_values, test_streams};
use engine_net::{
    Client, Endpoint, Host, HostPace, LinkConditions, LockstepConfig, Micros, PeerId, RosterEvent,
    SessionEvent, Transport, apply_frame, restore_snapshot, udp,
};
use engine_save::{Pending, SaveInfo, SaveStore, SaveWriter, WriteResult};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Events kept for the report; later ones are counted, not listed (bounded output).
pub const MAX_EVENTS: usize = 64;

const CODE: &str = "cli.netplay";
/// The host refused this player (another mod set, decision 0620).
const REFUSED: &str = "cli.netplay_refused";

fn err(message: impl Into<String>) -> Errors {
    Diagnostic::error(CODE, message).into()
}

/// Settings every peer of a session shares (they must match, except the link and `bind`).
#[derive(clap::Args, Clone, Debug)]
pub struct SessionFlags {
    /// Ticks the session runs, counted from the scene's first tick.
    #[arg(long, default_value_t = 600)]
    pub ticks: u64,
    /// Seed of the sims and of the random input.
    #[arg(long, default_value_t = 1)]
    pub seed: u64,
    /// Real microseconds per tick on the host (16667 is 60 a second; smaller plays faster
    /// than real time, for tests).
    #[arg(long, default_value_t = 16_667)]
    pub tick_us: u64,
    /// Compare state hashes every this many ticks (0 = never).
    #[arg(long, default_value_t = 60)]
    pub hash_interval: u64,
    /// Chance per tick per action that this peer's random input changes.
    #[arg(long, default_value_t = 0.05)]
    pub input_change: f64,
    /// Actions that travel, comma separated, the same on every peer. Default: the scene's
    /// action map, else move_x, move_y, jump.
    #[arg(long, value_delimiter = ',')]
    pub actions: Vec<String>,
    /// Seconds of silence after which a peer has left.
    #[arg(long, default_value_t = 3.0)]
    pub timeout_s: f64,
    /// Delay added to every datagram this peer sends, in milliseconds.
    #[arg(long, default_value_t = 0.0)]
    pub latency_ms: f64,
    /// Extra random delay, 0 to this many milliseconds (reorders datagrams).
    #[arg(long, default_value_t = 0.0)]
    pub jitter_ms: f64,
    /// Chance that a sent datagram is lost, 0 to 1.
    #[arg(long, default_value_t = 0.0)]
    pub loss: f64,
    /// Chance that a sent datagram arrives twice, 0 to 1.
    #[arg(long, default_value_t = 0.0)]
    pub duplicate: f64,
    /// Keep desync reports (decision 0575): checkpoints at every hash tick, and on a desync a
    /// bundle in this folder (one folder per desync, the newest 8 kept). Compare the host's
    /// and a client's bundle with the `desync_compare` operation.
    #[arg(long)]
    pub desync_dir: Option<String>,
    /// This player's settings file (decision 0611): the mods its `mods` key enables are laid
    /// over the game, and the host refuses a peer whose set differs (decision 0620).
    #[arg(long)]
    pub settings: Option<String>,
    /// Every player also streams two moving hand poses and two grips (decision 0812), as
    /// `net_simulate` does with `streams`: a test input. Every peer passes it, or none.
    #[arg(long)]
    pub streams: bool,
    /// With a relay: never use a direct path, as if every home router refused one (a test
    /// input).
    #[arg(long)]
    pub relay_only: bool,
}

impl SessionFlags {
    /// Lays this player's mods over the scene's game for the session; their content id goes
    /// in the session settings.
    fn mods(&self, agent: &Agent, scene: &str) -> Result<Option<engine_agent::mods::RunMods>, Errors> {
        match &self.settings {
            Some(f) => engine_agent::mods::lay_for_scene(agent, scene, &agent.resolve(f)?).map(Some),
            None => Ok(None),
        }
    }

    fn recorder(&self) -> Option<DesyncRecorder> {
        self.desync_dir
            .as_ref()
            .map(|_| DesyncRecorder::new(desync::DEFAULT_KEEP))
    }

    /// Makes and writes this peer's bundle for a desync at `tick`; the outcome goes in the
    /// report's events (a failure to write never stops the session).
    fn write_desync(
        &self,
        rec: Option<&DesyncRecorder>,
        sim: &mut Sim,
        cfg: &LockstepConfig,
        slot: u8,
        tick: u64,
    ) -> Value {
        let (Some(rec), Some(dir)) = (rec, self.desync_dir.as_deref()) else {
            return Value::Null;
        };
        let written = rec.bundle(sim, cfg, slot, tick).and_then(|b| {
            engine_agent::netplay::write_bundles(Path::new(dir), &[b], engine_agent::netplay::KEEP_DESYNCS)
                .map_err(|e| e.to_string())
        });
        match written {
            Ok(files) => {
                json!({"tick": tick, "bundle": files.iter().map(|f| f.display().to_string()).collect::<Vec<_>>()})
            }
            Err(e) => json!({"tick": tick, "bundle_error": e}),
        }
    }

    fn link(&self) -> Result<LinkConditions, Errors> {
        let unit = |v: f64| (0.0..=1.0).contains(&v);
        if !unit(self.loss) || !unit(self.duplicate) || self.latency_ms < 0.0 || self.jitter_ms < 0.0 {
            return Err(err(
                "loss and duplicate are 0 to 1; latency and jitter are not negative",
            ));
        }
        Ok(LinkConditions {
            latency_ms: self.latency_ms,
            jitter_ms: self.jitter_ms,
            loss: self.loss,
            duplicate: self.duplicate,
        })
    }

    fn config(&self, sim: &Sim) -> Result<LockstepConfig, Errors> {
        if self.tick_us == 0 || self.timeout_s.is_nan() || self.timeout_s <= 0.0 {
            return Err(err("--tick-us and --timeout-s must be above 0"));
        }
        let actions = if self.actions.is_empty() {
            sim.world
                .get_resource::<engine_input::ActionMap>()
                .map(|m| m.actions.keys().cloned().collect::<Vec<_>>())
                .filter(|a| !a.is_empty())
                .unwrap_or_else(|| vec!["jump".into(), "move_x".into(), "move_y".into()])
        } else {
            // Copied once into the session settings, which own their list.
            self.actions.clone()
        };
        Ok(LockstepConfig {
            actions,
            hash_interval: self.hash_interval,
            timeout_us: (self.timeout_s * 1e6) as Micros,
            max_players: 8,
            late_join: true,
            // A packaged variant's name: peers of another variant are refused (decision 0618).
            build: sim
                .world
                .get_resource::<engine_core::variant::BuildVariant>()
                .map(|v| v.name.clone())
                .unwrap_or_default(),
            streams: if self.streams { test_streams() } else { Vec::new() },
            // Three quarters of a second and thirty seconds of real time (decision 0819),
            // also in a session asked to run faster than real time.
            behind_ticks: 750_000u64.div_ceil(self.tick_us),
            max_lag_ticks: 30_000_000u64.div_ceil(self.tick_us),
            ..LockstepConfig::default()
        })
    }
}

/// Packs join snapshots on a thread of its own (decision 0815): the host loop hands it a copy
/// of the state taken on the tick and later takes the finished bytes. The loop owns the
/// packer; the thread owns the registry (shared through an `Arc`, a reference count) and each
/// capture it is given, and sends the bytes back by value.
struct Packer {
    to: Option<std::sync::mpsc::Sender<(u64, StateCapture)>>,
    from: Option<std::sync::mpsc::Receiver<(u64, Vec<u8>)>>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// For packing on the loop's thread when no thread could start.
    registry: Arc<Registry>,
}

impl Packer {
    fn start(registry: Arc<Registry>) -> Self {
        let (to, work) = std::sync::mpsc::channel::<(u64, StateCapture)>();
        let (done, from) = std::sync::mpsc::channel();
        let shared = Arc::clone(&registry);
        let thread = std::thread::Builder::new()
            .name("snapshot-packer".into())
            .spawn(move || {
                // Ends when the loop drops its sender.
                while let Ok((tick, capture)) = work.recv() {
                    if done.send((tick, pack_snapshot(capture, &shared))).is_err() {
                        break;
                    }
                }
            })
            .ok();
        let ok = thread.is_some();
        Self {
            to: ok.then_some(to),
            from: ok.then_some(from),
            thread,
            registry,
        }
    }

    /// Queues a capture; packs it at once and returns the bytes when there is no thread.
    fn submit(&mut self, tick: u64, capture: StateCapture) -> Option<Vec<u8>> {
        let capture = match self.to.as_ref() {
            Some(to) => match to.send((tick, capture)) {
                Ok(()) => return None,
                // The thread is gone: the capture comes back in the error.
                Err(std::sync::mpsc::SendError((_, c))) => c,
            },
            None => capture,
        };
        Some(pack_snapshot(capture, &self.registry))
    }

    /// Snapshots finished since the last call.
    fn take(&mut self) -> Vec<(u64, Vec<u8>)> {
        self.from
            .as_ref()
            .map_or_else(Vec::new, |f| f.try_iter().collect())
    }
}

impl Drop for Packer {
    fn drop(&mut self) {
        self.to = None; // the thread's `recv` ends
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// SplitMix64 for the random input (the same numbers on every platform).
struct Mix(u64);

impl Mix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// One tick of input: each action changes to -1, 0 or 1 with chance `p`.
    fn input(&mut self, actions: &[String], p: f64, values: &mut BTreeMap<String, f32>) {
        for a in actions {
            if ((self.next() >> 11) as f64 / (1u64 << 53) as f64) < p {
                let v = [-1.0, 0.0, 1.0][(self.next() % 3) as usize];
                // The map owns its keys; an action name is copied the first time it changes.
                match values.get_mut(a) {
                    Some(old) => *old = v,
                    None => {
                        values.insert(a.clone(), v);
                    }
                }
            }
        }
    }
}

/// The socket stack of one peer: UDP or a room on a relay, the bad network, then reliability.
type Net = Endpoint<Wire>;

/// Microseconds since `start`; the one clock read of a peer.
fn micros(start: Instant) -> Micros {
    start.elapsed().as_micros() as Micros
}

fn pause() {
    std::thread::sleep(Duration::from_millis(1));
}

/// A bounded list of events for the report.
#[derive(Default)]
struct Events {
    kept: Vec<Value>,
    more: u64,
}

impl Events {
    fn push(&mut self, e: Value) {
        if self.kept.len() < MAX_EVENTS {
            self.kept.push(e);
        } else {
            self.more += 1;
        }
    }
}

fn traffic(t: &Net) -> Value {
    let s = t.stats();
    json!({
        "bytes_sent": s.bytes_sent,
        "bytes_received": s.bytes_received,
        "resends": s.resends,
        "lost_on_purpose": t.socket().lost(),
    })
}

pub struct HostRun<'a> {
    pub scene: &'a str,
    pub bind: &'a str,
    /// Players (besides the host) to gather before the first tick.
    pub wait_for: u8,
    pub wait_s: f64,
    /// File that gets this host's address once the socket is open.
    pub addr_file: Option<&'a str>,
    pub flags: &'a SessionFlags,
    /// Run as a dedicated server (`sproutyard serve`, decision 0572); `None` is the soak host.
    pub serve: Option<ServeRun<'a>>,
    /// The host holds a slot and plays (`netplay host`); false for a dedicated server, whose
    /// slots all go to clients (decision 0811).
    pub plays: bool,
    /// Start from this save instead of the scene's start (decision 0814).
    pub load: Option<&'a SaveSpot>,
    /// A relay to open a room on: players join by its code instead of an address (0818).
    pub relay: Option<&'a str>,
    /// File that gets each join code.
    pub code_file: Option<&'a str>,
}

/// Says each new join code once: a line of its own from a server, on stderr from a host.
/// A relay that restarts opens a room with another code (decision 0818).
#[derive(Default)]
struct CodeTeller {
    said: Option<String>,
    rooms: u32,
}

impl CodeTeller {
    fn look(&mut self, wire: &Wire, serve: &mut Option<ServeRun>, file: Option<&str>) -> Result<(), Errors> {
        let Some(code) = wire.code() else {
            return Ok(());
        };
        if self.said.as_deref() == Some(code.as_str()) {
            return Ok(());
        }
        if let Some(file) = file {
            engine_host::write_replacing(Path::new(file), code.as_bytes(), None)
                .map_err(|e| err(format!("--code-file {file}: {e}")))?;
        }
        match serve.as_mut() {
            Some(s) => (s.log)(json!({"status": "room", "code": code})),
            None => eprintln!("join code: {code}"),
        }
        self.rooms += 1;
        self.said = Some(code);
        Ok(())
    }
}

/// A save slot in a folder: where a session starts from, or where a server keeps its world.
pub struct SaveSpot {
    pub dir: std::path::PathBuf,
    pub slot: String,
}

/// How a dedicated server keeps its world (decision 0814): a save every `every_us` while it
/// runs and one more when it stops, written on the save writer's thread.
pub struct ServeSaves {
    pub to: SaveSpot,
    /// Microseconds between saves (0: only the one on stopping).
    pub every_us: Micros,
}

/// What a dedicated server adds to the host loop: it has no player of its own (no random
/// input), waits for its first players without a time-out, runs until told to stop, and
/// prints a status line now and then.
pub struct ServeRun<'a> {
    /// Set from a signal handler (like a `volatile sig_atomic_t`); read once per wake-up.
    pub stop: &'a std::sync::atomic::AtomicBool,
    /// Ticks to run before leaving by itself (`None`: until stopped).
    pub max_ticks: Option<u64>,
    /// Microseconds between status lines (0: none).
    pub status_every_us: Micros,
    /// Receives each status line; the caller prints it, so nothing piles up here.
    pub log: &'a mut dyn FnMut(Value),
    /// The session's streams (decision 0812), from `server.json`.
    pub streams: Vec<StreamSpec>,
    /// Where the world is kept, if it is (`save_dir` in `server.json`).
    pub saves: Option<ServeSaves>,
}

/// Runs the host until the last tick, then until every client left (or the time-out plus
/// ten seconds passed), and reports.
pub fn host(agent: &Agent, run: HostRun) -> Result<Value, Errors> {
    let flags = run.flags;
    let mut serve = run.serve;
    let mut mods = flags.mods(agent, run.scene)?;
    let mut sim = agent.load_sim(run.scene, flags.seed)?;
    let loaded = match run.load {
        Some(spot) => Some(load_world(&mut sim, spot)?),
        None => None,
    };
    let mut cfg = flags.config(&sim)?;
    cfg.host_plays = run.plays;
    if let Some(s) = serve.as_mut()
        && !s.streams.is_empty()
    {
        cfg.streams = std::mem::take(&mut s.streams);
    }
    if let Some(m) = mods.as_mut() {
        cfg.content = std::mem::take(&mut m.content);
    }
    let (wire, local) = netlink::open(&netlink::Open {
        bind: run.bind,
        link: flags.link()?,
        seed: flags.seed ^ 0x686f_7374,
        relay: run.relay,
        code: None,
        relay_only: flags.relay_only,
    })?;
    let mut t: Net = Endpoint::new(wire);
    let mut codes = CodeTeller::default();
    codes.look(t.socket(), &mut serve, run.code_file)?;
    if let Some(file) = run.addr_file {
        // Written whole and renamed, so a reader never sees half an address.
        engine_host::write_replacing(std::path::Path::new(file), local.to_string().as_bytes(), None)
            .map_err(|e| err(format!("--addr-file {file}: {e}")))?;
    }
    let start = sim.tick();
    let end = match &serve {
        Some(s) => s.max_ticks.map_or(u64::MAX, |m| start + m),
        None => start + flags.ticks,
    };
    let stopped = |serve: &Option<ServeRun>| {
        serve
            .as_ref()
            .is_some_and(|s| s.stop.load(std::sync::atomic::Ordering::Relaxed))
    };
    let mut host = Host::new(cfg.clone(), t.local(), start, &[]);
    // One registry for the packer and the save writer: each thread holds a reference count.
    let registry = Arc::new(engine_core::module::registry_with(sim.modules()));
    let mut packer = Packer::start(Arc::clone(&registry));
    let (mut capture_ms, mut largest_snapshot) = (0.0f64, 0usize);
    let mut keeper = match serve.as_mut().and_then(|s| s.saves.take()) {
        Some(s) => Some(Keeper::start(s, Arc::clone(&registry))?),
        None => None,
    };
    let host_peer = t.local();
    let clock = Instant::now();

    // Gather: answer hellos (they queue as joins) until enough players are waiting.
    let wait_us = if serve.is_some() {
        Micros::MAX // a server waits for its players until it is told to stop
    } else {
        (run.wait_s.max(0.0) * 1e6) as Micros
    };
    while host.pending_joins() < usize::from(run.wait_for) && !stopped(&serve) {
        let now = micros(clock);
        if now > wait_us {
            return Err(err(format!(
                "{} of {} players arrived within {} s",
                host.pending_joins(),
                run.wait_for,
                run.wait_s
            )));
        }
        host.poll(&mut t, now);
        host.flush(&mut t);
        codes.look(t.socket(), &mut serve, run.code_file)?;
        pause();
    }
    let gathered_us = micros(clock);

    let mut rng = Mix(flags.seed ^ 0x1000);
    let mut values = BTreeMap::new();
    let mut events = Events::default();
    let mut joined = 0u32;
    let mut gone = 0u32;
    let mut snapshots = 0u32;
    let mut slow_wakes = 0u64;
    // Ticks follow the speed the game asks (decision 0819); clients run what arrives.
    let mut pace = HostPace::new(flags.tick_us, micros(clock));
    // Since the host finished: when the slowest client last got further.
    let mut progress_at: Option<Micros> = None;
    let mut next_flush: Micros = 0;
    let grace = cfg.timeout_us + 10_000_000;
    let mut last_slowest: Option<u64> = None;
    let mut next_status: Micros = serve.as_ref().map_or(0, |s| s.status_every_us);
    let mut desync_count = 0u64;
    let mut stop_reason = "ticks";
    let mut recorder = flags.recorder();
    if let Some(r) = recorder.as_mut() {
        r.start(&mut sim);
    }
    // Desync ticks already written (one bundle serves every slot that differed there); at
    // most the folder's bound, later ones are only counted.
    let mut bundled: Vec<u64> = Vec::new();
    loop {
        let now = micros(clock);
        if stopped(&serve) {
            stop_reason = "signal";
            break;
        }
        host.poll(&mut t, now);
        codes.look(t.socket(), &mut serve, run.code_file)?;
        let mut stepped = 0;
        pace.turn(now);
        while host.next_tick() < end && pace.due(micros(clock), &sim.world) {
            if serve.is_none() {
                rng.input(&cfg.actions, flags.input_change, &mut values);
                if flags.streams {
                    test_stream_values(&mut rng.0, now, &mut values);
                }
            }
            host.set_local(&values);
            let frame = host.next_frame();
            for r in &frame.roster {
                match *r {
                    RosterEvent::Join { slot, peer } if peer != host_peer => {
                        joined += 1;
                        events.push(json!({"tick": frame.tick, "join": slot}));
                    }
                    RosterEvent::Leave { slot } => {
                        events.push(json!({"tick": frame.tick, "leave": slot}));
                    }
                    _ => {}
                }
            }
            apply_frame(&mut sim, &cfg, &frame).map_err(|e| err(e.to_string()))?;
            // A match runs for hours, and a player who joins gets the world as a save.
            engine_input::keep_recording(&mut sim.world, false);
            sim.step();
            if let Some(r) = recorder.as_mut() {
                r.frame(frame);
            }
            if host.should_hash(sim.tick()) {
                let h = sim.state_hash();
                host.record_hash(sim.tick(), h.as_bytes());
                if let Some(r) = recorder.as_mut() {
                    r.checkpoint(&mut sim, &h);
                }
            }
            // Off the tick (decision 0815): the tick pays for the copy only; the packer
            // thread makes the scene text and compresses it.
            if let Some(tick) = host.begin_snapshot() {
                let at = Instant::now();
                let capture = sim.capture_state();
                capture_ms = capture_ms.max(at.elapsed().as_secs_f64() * 1000.0);
                if let Some(bytes) = packer.submit(tick, capture) {
                    // No thread: made here, as before.
                    largest_snapshot = largest_snapshot.max(bytes.len());
                    host.finish_snapshot(tick, &bytes);
                }
                snapshots += 1;
            }
            pace.stepped(&sim.world);
            stepped += 1;
        }
        if pace.cut_short() {
            slow_wakes += 1;
        }
        for (tick, bytes) in packer.take() {
            largest_snapshot = largest_snapshot.max(bytes.len());
            host.finish_snapshot(tick, &bytes);
        }
        if let Some(k) = keeper.as_mut() {
            k.tick(&mut sim, now);
        }
        // Frames go out after new ticks, and at least once a tick while idle (resends and
        // keep-alives); flushing on every 1 ms wake-up would send each frame many times.
        if stepped > 0 || now >= next_flush {
            host.flush(&mut t);
            next_flush = now + flags.tick_us;
        }
        while let Some(e) = host.event() {
            match e {
                SessionEvent::Desync { slot, tick } => {
                    desync_count += 1;
                    events.push(json!({"tick": tick, "desync": slot}));
                    if recorder.is_some()
                        && !bundled.contains(&tick)
                        && bundled.len() < engine_agent::netplay::KEEP_DESYNCS
                    {
                        bundled.push(tick);
                        events.push(flags.write_desync(recorder.as_ref(), &mut sim, &cfg, 0, tick));
                    }
                }
                SessionEvent::Refused { theirs, reason, .. } => {
                    // Another variant of the game (decision 0618) or another mod set
                    // (decision 0620) asked to join.
                    let why = if reason.is_empty() { theirs } else { reason };
                    events.push(json!({"tick": host.next_tick(), "refused": why}));
                }
                SessionEvent::PeerLost { slot, .. } => {
                    // A goodbye and a time-out look the same here; the roster's leave follows.
                    gone += 1;
                    events.push(json!({"tick": host.next_tick(), "gone": slot}));
                }
                SessionEvent::Behind { slot, ticks } => {
                    events.push(json!({"tick": host.next_tick(), "behind": slot, "ticks": ticks}));
                }
                SessionEvent::Caught { slot } => {
                    events.push(json!({"tick": host.next_tick(), "caught": slot}));
                }
                _ => {}
            }
        }
        if let Some(s) = serve.as_mut()
            && s.status_every_us > 0
            && now >= next_status
        {
            next_status = now + s.status_every_us;
            (s.log)(json!({
                "status": "serving",
                "addr": local.to_string(),
                "room": t.socket().report(),
                "tick": host.next_tick(),
                "players": host.remote_players(),
                "players_joined": joined,
                "players_gone": gone,
                "snapshots_sent": snapshots,
                "desyncs": desync_count,
                "uptime_s": now / 1_000_000,
                "live_bytes": engine_host::alloc::stats().live_bytes,
                "bytes_sent": t.stats().bytes_sent,
                "bytes_received": t.stats().bytes_received,
                "last_save": keeper.as_ref().and_then(Keeper::last),
            }));
        }
        if host.next_tick() >= end {
            if serve.is_some() {
                stop_reason = "max_ticks";
            }
            // The grace counts from the last time the slowest client got further, not from
            // the host's last tick: a client on a slower machine than the host may still be
            // well behind it, playing, when the host finishes. One that stops getting further
            // is given up on after the grace.
            let slowest = host.slowest_needed();
            if progress_at.is_none() || slowest != last_slowest {
                progress_at = Some(now);
                last_slowest = slowest;
            }
            let at = progress_at.unwrap_or(now);
            if host.remote_players() == 0 || now.saturating_sub(at) > grace {
                break;
            }
        }
        pause();
    }
    let room = t.socket().report(); // before leaving: a room that closed has no players
    t.socket_mut().leave();
    let saved = keeper.map(|k| k.stop(&mut sim));
    let desyncs = events.kept.iter().filter(|e| e.get("desync").is_some()).count();
    Ok(json!({
        "role": if serve.is_some() { "server" } else { "host" },
        "loaded": loaded,
        "saves": saved,
        "stopped_by": stop_reason,
        "addr": local.to_string(),
        "room": room,
        "rooms_opened": codes.rooms,
        "final_tick": sim.tick(),
        "final_hash": sim.state_hash(),
        "players_joined": joined,
        "players_gone": gone,
        "players_left_at_end": host.remote_players(),
        "snapshots_sent": snapshots,
        "largest_snapshot_bytes": largest_snapshot,
        "longest_capture_ms": capture_ms,
        "desyncs": desyncs,
        "events": events.kept,
        "events_not_listed": events.more,
        "slow_wakes": slow_wakes,
        "gather_seconds": gathered_us as f64 / 1e6,
        "seconds": micros(clock) as f64 / 1e6,
        "traffic": traffic(&t),
    }))
}

/// Loads `spot` into `sim` and empties it of players (decision 0814): what the report says
/// was loaded, with the state hash a single-player load of the same file also gives.
fn load_world(sim: &mut Sim, spot: &SaveSpot) -> Result<Value, Errors> {
    let store = SaveStore::open(&spot.dir)?;
    let loaded = engine_save::load(sim, &store, &spot.slot)?;
    engine_net::sim::forget_players(&mut sim.world);
    Ok(json!({
        "slot": spot.slot,
        "tick": loaded.tick,
        "exact": loaded.exact,
        "recovered": loaded.recovered,
        "hash": sim.state_hash(),
    }))
}

/// A dedicated server's saves (decision 0814). The tick pays for the state copy
/// (`Pending::capture`, measured); the save writer's thread makes the file and writes it
/// with a backup, so a kill mid-write leaves the last good save. Owns the writer; results
/// come back through it and only the newest is kept.
struct Keeper {
    writer: SaveWriter,
    slot: String,
    every_us: Micros,
    next: Micros,
    saves: u32,
    longest_capture_ms: f64,
    last: Option<WriteResult>,
    error: Option<String>,
}

impl Keeper {
    fn start(s: ServeSaves, registry: Arc<Registry>) -> Result<Self, Errors> {
        let writer = SaveWriter::new(SaveStore::open(&s.to.dir)?, registry)?;
        Ok(Self {
            writer,
            slot: s.to.slot,
            every_us: s.every_us,
            next: s.every_us,
            saves: 0,
            longest_capture_ms: 0.0,
            last: None,
            error: None,
        })
    }

    /// Once per wake-up: takes finished writes and saves when one is due.
    fn tick(&mut self, sim: &mut Sim, now: Micros) {
        self.collect();
        if self.every_us > 0 && now >= self.next {
            self.next = now + self.every_us;
            self.save(sim);
        }
    }

    fn save(&mut self, sim: &mut Sim) {
        let at = Instant::now();
        let pending = Pending::capture(
            sim,
            SaveInfo {
                label: "server".into(),
                meta: json!({}),
            },
        );
        self.longest_capture_ms = self.longest_capture_ms.max(at.elapsed().as_secs_f64() * 1000.0);
        match self.writer.submit(&self.slot, pending) {
            Ok(()) => self.saves += 1,
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn collect(&mut self) {
        for r in self.writer.take_results() {
            if let Some(e) = &r.error {
                self.error = Some(e.clone()); // kept for the report; the result is dropped
            }
            self.last = Some(r);
        }
    }

    /// The newest finished write, for the status line.
    fn last(&self) -> Option<Value> {
        self.last.as_ref().and_then(|r| serde_json::to_value(r).ok())
    }

    /// Saves once more, waits for the writer and reports.
    fn stop(mut self, sim: &mut Sim) -> Value {
        self.save(sim);
        self.writer.flush();
        self.collect();
        json!({
            "slot": self.slot,
            "saves": self.saves,
            "longest_capture_ms": self.longest_capture_ms,
            "last": self.last(),
            "error": self.error,
        })
    }
}

pub struct JoinRun<'a> {
    pub scene: &'a str,
    /// The host's address, or the code of its room on `relay`.
    pub host: &'a str,
    /// `host` is a join code for this relay (decision 0818).
    pub relay: Option<&'a str>,
    pub bind: &'a str,
    /// Leave without a word at this tick (as if the game crashed): the host frees the slot
    /// after its time-out.
    pub vanish_at: Option<u64>,
    /// Seconds to wait for the host's welcome.
    pub wait_s: f64,
    pub flags: &'a SessionFlags,
}

/// Runs a client until the last tick (or `vanish_at`), says goodbye, and reports.
pub fn join(agent: &Agent, run: JoinRun) -> Result<Value, Errors> {
    let flags = run.flags;
    // The host of a room is its first member.
    let host_id: PeerId = match run.relay {
        Some(_) => PeerId(1),
        None => {
            let addr: SocketAddr = run
                .host
                .parse()
                .map_err(|e| err(format!("--host `{}`: {e}", run.host)))?;
            udp::peer_of(addr)
        }
    };
    // Two clients with the same flags must not lose the same datagrams: the process id
    // tells them apart.
    let (wire, local) = netlink::open(&netlink::Open {
        bind: run.bind,
        link: flags.link()?,
        seed: flags.seed ^ u64::from(std::process::id()),
        relay: run.relay,
        code: run.relay.map(|_| run.host),
        relay_only: flags.relay_only,
    })?;
    let mut t: Net = Endpoint::new(wire);
    // The scene is loaded once up front for the action list and the start tick; the welcome
    // decides whether it is used as is or replaced by the host's snapshot.
    let mut mods = flags.mods(agent, run.scene)?;
    let mut sim = agent.load_sim(run.scene, flags.seed)?;
    let mut cfg = flags.config(&sim)?;
    if let Some(m) = mods.as_mut() {
        cfg.content = std::mem::take(&mut m.content);
    }
    let end = sim.tick() + flags.ticks;
    let mut client = Client::new(cfg.clone(), host_id);
    let clock = Instant::now();
    let wait_us = (run.wait_s.max(0.0) * 1e6) as Micros;
    let mut p = Progress::default();
    let mut rng = Mix(0);
    let mut values = BTreeMap::new();
    let mut done_at: Option<Micros> = None;
    let mut next_flush: Micros = 0;
    let mut recorder = flags.recorder();
    loop {
        let now = micros(clock);
        client.poll(&mut t, now);
        if done_at.is_none() {
            t.socket().check()?;
        }
        while let Some(e) = client.event() {
            match e {
                SessionEvent::Welcomed {
                    slot,
                    start_tick,
                    snapshot,
                } => {
                    if p.welcomed.is_some() {
                        return Err(err("welcomed twice (a resync is not part of this run)"));
                    }
                    if let Some(s) = &snapshot
                        && !restore_snapshot(&mut sim, s)
                    {
                        return Err(err("the host's snapshot could not be restored"));
                    }
                    if sim.tick() != start_tick {
                        return Err(err(format!(
                            "welcome for tick {start_tick} but the sim is at {}",
                            sim.tick()
                        )));
                    }
                    rng = Mix(flags.seed ^ (0x1000 + u64::from(slot)));
                    p.welcomed = Some((slot, start_tick, snapshot.is_some()));
                    if let Some(r) = recorder.as_mut() {
                        r.start(&mut sim);
                    }
                }
                SessionEvent::Desynced { tick } if p.desync.is_null() => {
                    let slot = p.welcomed.map_or(0, |w| w.0);
                    p.desync = flags.write_desync(recorder.as_ref(), &mut sim, &cfg, slot, tick);
                    if p.desync.is_null() {
                        p.desync = json!({"tick": tick});
                    }
                }
                SessionEvent::Refused { theirs, reason, .. } => {
                    if reason.is_empty() {
                        return Err(err(format!(
                            "the host plays the `{theirs}` build of the game and this is `{}`: \
                             both need the same variant",
                            cfg.build
                        )));
                    }
                    let d = Diagnostic::error(REFUSED, format!("the host refused this player: {reason}"));
                    return Err(if reason == engine_net::lockstep::OTHER_CONTENT {
                        d.fix("enable the same mods, in the same order, as the host (settings key `mods`)")
                    } else {
                        d
                    }
                    .into());
                }
                SessionEvent::HostLost if done_at.is_none() => {
                    return Err(err(format!("the host stopped answering at tick {}", sim.tick())));
                }
                _ => {}
            }
        }
        if p.welcomed.is_none() && now > wait_us {
            return Err(err(format!(
                "no welcome from {} within {} s",
                run.host, run.wait_s
            )));
        }
        let mut ran = 0;
        if p.welcomed.is_some() && done_at.is_none() {
            for _ in 0..client.frames_due() {
                let Some(f) = client.next_frame() else { break };
                rng.input(&cfg.actions, flags.input_change, &mut values);
                if flags.streams {
                    test_stream_values(&mut rng.0, now, &mut values);
                }
                client.set_local(&values);
                apply_frame(&mut sim, &cfg, &f).map_err(|e| err(e.to_string()))?;
                engine_input::keep_recording(&mut sim.world, false);
                let at = Instant::now();
                sim.step();
                client.note_tick(at.elapsed().as_micros() as Micros);
                if let Some(r) = recorder.as_mut() {
                    r.frame(f);
                }
                ran += 1;
                if client.should_hash(sim.tick()) {
                    let h = sim.state_hash();
                    client.record_hash(sim.tick(), h.as_bytes());
                    if let Some(r) = recorder.as_mut() {
                        r.checkpoint(&mut sim, &h);
                    }
                    p.hashes += 1;
                }
                if run.vanish_at == Some(sim.tick()) {
                    // No goodbye and no last flush: the process just stops talking.
                    return Ok(report(&mut sim, local, &p, &t, "vanished", now));
                }
                if sim.tick() >= end {
                    client.leave();
                    done_at = Some(now);
                    break;
                }
            }
        }
        // As on the host: after new frames, else once a tick.
        if ran > 0 || now >= next_flush {
            client.flush(&mut t);
            next_flush = now + flags.tick_us;
        }
        if let Some(at) = done_at {
            // Stay until the host has every reliable message (the goodbye, the last hashes),
            // at most two seconds.
            if t.pending_reliable(host_id) == 0 || now.saturating_sub(at) > 2_000_000 {
                let r = report(&mut sim, local, &p, &t, "finished", now);
                t.socket_mut().leave();
                return Ok(r);
            }
        }
        pause();
    }
}

/// What a client counted on the way, for its report.
#[derive(Default)]
struct Progress {
    /// (slot, start tick, joined by snapshot) once the host welcomed us.
    welcomed: Option<(u8, u64, bool)>,
    hashes: u64,
    /// The first desync the host told us about, and its bundle (null: none).
    desync: Value,
}

fn report(sim: &mut Sim, local: SocketAddr, p: &Progress, t: &Net, end: &str, now: Micros) -> Value {
    let (slot, start_tick, snapshot) = p.welcomed.unwrap_or((0, 0, false));
    json!({
        "role": "client",
        "end": end,
        "addr": local.to_string(),
        "room": t.socket().report(),
        "slot": slot,
        "start_tick": start_tick,
        "joined_by_snapshot": snapshot,
        "final_tick": sim.tick(),
        "final_hash": sim.state_hash(),
        "hashes_sent": p.hashes,
        "desync": p.desync,
        "seconds": now as f64 / 1e6,
        "traffic": traffic(t),
    })
}
