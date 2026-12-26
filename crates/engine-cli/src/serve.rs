//! `sproutyard serve <config.json>`: a dedicated server (decision 0572). It is the lockstep
//! host of `netplay host` with no player of its own and no slot (decision 0811), so all eight
//! slots go to players, run until a signal (Ctrl-C or SIGTERM)
//! or `max_ticks`, with a status line as JSON on stdout every few seconds.
//!
//! Ownership: the config is parsed once into [`Config`]; the loop in `netplay::host` owns the
//! sim and the socket. The only thing shared with another thread is one static `AtomicBool`
//! that the signal handler sets (like a `volatile sig_atomic_t` in C), read once per wake-up.
//!
//! Bounds: one status line per `status_every_s` (at least one second), written to stdout and
//! kept nowhere; the report's event list is capped (see `netplay::MAX_EVENTS`); no log file.

use crate::netplay::{self, HostRun, SaveSpot, ServeRun, ServeSaves, SessionFlags};
use engine_agent::Agent;
use engine_core::{Diagnostic, Errors};
use engine_net::stream::StreamSpec;
use serde::Deserialize;
use serde_json::Value;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::AtomicBool;

const CODE: &str = "cli.serve";

/// Players a server takes: every slot of a session (`LockstepConfig::max_players`).
pub const MAX_PLAYERS: u8 = 8;

/// Set by the signal handler; the host loop reads it once per wake-up.
static STOP: AtomicBool = AtomicBool::new(false);

fn err(message: impl Into<String>) -> Errors {
    Diagnostic::error(CODE, message).into()
}

/// The server's config file. Unknown keys are refused, so a typo is an error, not a silent
/// default.
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Scene to host, relative to the project folder.
    pub scene: String,
    /// Address to listen on.
    #[serde(default = "default_bind")]
    pub bind: String,
    /// Players to wait for before the first tick (0 starts at once; later ones join by
    /// snapshot). At most [`MAX_PLAYERS`]: the server holds no slot (decision 0811).
    #[serde(default = "default_players")]
    pub players: u8,
    /// Ticks to run before leaving by itself; absent: until stopped.
    #[serde(default)]
    pub max_ticks: Option<u64>,
    #[serde(default = "default_seed")]
    pub seed: u64,
    /// Real microseconds per tick (16667 is 60 a second).
    #[serde(default = "default_tick_us")]
    pub tick_us: u64,
    #[serde(default = "default_hash_interval")]
    pub hash_interval: u64,
    /// Seconds of silence after which a player has left.
    #[serde(default = "default_timeout_s")]
    pub timeout_s: f64,
    /// Actions that travel (default: the scene's action map).
    #[serde(default)]
    pub actions: Vec<String>,
    /// Seconds between status lines, at least 1; 0 prints none.
    #[serde(default = "default_status_s")]
    pub status_every_s: f64,
    /// Keep desync bundles in this folder (see `netplay host --desync-dir`).
    #[serde(default)]
    pub desync_dir: Option<String>,
    /// For tests only: delay, jitter, loss and duplicates on the server's own socket, as
    /// `netplay host --latency-ms` and the rest put on a player's. Absent: a clean socket.
    #[serde(default)]
    pub simulate_link: Option<SimulatedLink>,
    /// A relay to register with. No relay exists yet (NET-4), so any value is refused.
    #[serde(default)]
    pub relay: Option<String>,
    /// Streamed values the players send (decision 0812): the same list, in the same order,
    /// as the game's session settings.
    #[serde(default)]
    pub streams: Vec<StreamSpec>,
    /// The folder the world is kept in, relative to the project (decision 0814). Absent: no
    /// saves.
    #[serde(default)]
    pub save_dir: Option<String>,
    /// The slot the server writes in `save_dir`.
    #[serde(default = "default_save_slot")]
    pub save_slot: String,
    /// Seconds between saves while it runs, besides the one on stopping (0: only that one).
    #[serde(default = "default_save_every_s")]
    pub save_every_s: f64,
    /// A slot in `save_dir` to start from instead of the scene's start (usually `save_slot`,
    /// to go on with the world the server kept). The world starts with no players.
    #[serde(default)]
    pub load: Option<String>,
}

/// [`Config::simulate_link`]: milliseconds and fractions from 0 to 1.
#[derive(Deserialize, Debug, Default)]
#[serde(deny_unknown_fields, default)]
pub struct SimulatedLink {
    pub latency_ms: f64,
    pub jitter_ms: f64,
    pub loss: f64,
    pub duplicate: f64,
}

fn default_bind() -> String {
    "0.0.0.0:27015".into()
}
fn default_players() -> u8 {
    1
}
fn default_seed() -> u64 {
    1
}
fn default_tick_us() -> u64 {
    16_667
}
fn default_hash_interval() -> u64 {
    60
}
fn default_timeout_s() -> f64 {
    5.0
}
fn default_status_s() -> f64 {
    10.0
}
fn default_save_slot() -> String {
    "world".into()
}
fn default_save_every_s() -> f64 {
    300.0
}

/// Reads and checks a config file.
pub fn read_config(path: &Path) -> Result<Config, Errors> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| err(format!("{}: {e}", path.display())).with_file(&path.display().to_string()))?;
    let c: Config = serde_json::from_str(&text)
        .map_err(|e| err(format!("{}: {e}", path.display())).with_file(&path.display().to_string()))?;
    if c.relay.is_some() {
        return Err(
            err("`relay` is not supported yet: connecting through a relay comes with NET-4")
                .with_file(&path.display().to_string()),
        );
    }
    if c.players > MAX_PLAYERS {
        return Err(err(format!("`players` is at most {MAX_PLAYERS}")));
    }
    if !c.status_every_s.is_finite() || c.status_every_s < 0.0 {
        return Err(err("`status_every_s` is 0 or more"));
    }
    StreamSpec::check_all(&c.streams).map_err(|e| err(format!("`streams`: {e}")))?;
    if !c.save_every_s.is_finite() || c.save_every_s < 0.0 {
        return Err(err("`save_every_s` is 0 or more"));
    }
    if c.save_dir.is_none() && c.load.is_some() {
        return Err(err("`load` names a slot in `save_dir`, which is missing"));
    }
    engine_save::store::check_slot(&c.save_slot).map_err(|e| err(format!("`save_slot`: {e}")))?;
    if let Some(slot) = &c.load {
        engine_save::store::check_slot(slot).map_err(|e| err(format!("`load`: {e}")))?;
    }
    Ok(c)
}

/// Runs the server until it is stopped; the returned report is printed by the caller.
pub fn run(agent: &Agent, config: &Path) -> Result<Value, Errors> {
    let mut c = read_config(config)?;
    // The handler covers SIGINT, SIGTERM and SIGHUP (and Ctrl-C on Windows).
    ctrlc::set_handler(|| STOP.store(true, std::sync::atomic::Ordering::Relaxed))
        .map_err(|e| err(format!("cannot install the signal handler: {e}")))?;
    let link = c.simulate_link.unwrap_or_default();
    let flags = SessionFlags {
        ticks: 0,
        seed: c.seed,
        tick_us: c.tick_us,
        hash_interval: c.hash_interval,
        input_change: 0.0,
        actions: c.actions.clone(), // the session settings own their list
        timeout_s: c.timeout_s,
        latency_ms: link.latency_ms,
        jitter_ms: link.jitter_ms,
        loss: link.loss,
        duplicate: link.duplicate,
        desync_dir: c.desync_dir.clone(),
        // A dedicated server plays the game as shipped; a server for a modded game is
        // later work (it would read its mod set from server.json).
        settings: None,
        streams: false,
    };
    let mut print = |v: Value| {
        let mut out = std::io::stdout().lock();
        // A closed pipe must not stop the server: the status is only a courtesy.
        let _ = writeln!(out, "{v}");
        let _ = out.flush();
    };
    let dir = match &c.save_dir {
        Some(d) => Some(agent.resolve(d)?),
        None => None,
    };
    let load = match (&dir, c.load.take()) {
        (Some(dir), Some(slot)) => Some(SaveSpot {
            dir: dir.clone(),
            slot,
        }), // the spot owns its path
        _ => None,
    };
    let saves = dir.map(|dir| ServeSaves {
        to: SaveSpot {
            dir,
            slot: std::mem::take(&mut c.save_slot),
        },
        every_us: (c.save_every_s * 1e6) as u64,
    });
    let every = if c.status_every_s == 0.0 {
        0
    } else {
        (c.status_every_s.max(1.0) * 1e6) as u64
    };
    netplay::host(
        agent,
        HostRun {
            scene: &c.scene,
            bind: &c.bind,
            wait_for: c.players,
            wait_s: 0.0,
            addr_file: None,
            flags: &flags,
            serve: Some(ServeRun {
                stop: &STOP,
                max_ticks: c.max_ticks,
                status_every_us: every,
                log: &mut print,
                streams: std::mem::take(&mut c.streams),
                saves,
            }),
            plays: false,
            load: load.as_ref(),
        },
    )
}
