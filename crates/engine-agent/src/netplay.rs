//! Co-op networking and platform operations (decisions 0210 to 0213).
//!
//! `net_simulate` runs a whole lockstep session in one process over a simulated network and
//! says whether every peer stayed in the host's state: the check that a scene is safe to
//! network, with no second machine, no Steam and no real network.
//! `achievements_check` validates a game's achievements and stats definitions file.
//! `desync_compare` reads two desync bundles of one desync (decision 0575, package NET-8) and
//! names the first tick, the types, entity, component and field that differ.

use crate::{Agent, Op, codes, op};
use engine_core::{Diagnostic, Errors};
use engine_net::desync::{self, DesyncBundle, DesyncReport, MAX_BUNDLE};
use engine_net::{LinkConditions, SimulateOptions, SimulateReport};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "net_simulate",
            "Run a networked session in one process: `players` peers, each with its own copy of \
             `scene`, over a simulated `link` (latency_ms, jitter_ms, loss, duplicate), seeded \
             random input. Lockstep: `late_join_at`, `drop_slot`/`drop_at`, `watchers`, \
             `host_drop_at`, `rejoin_at`; `desync_reports`/`desync_dir` name the first differing \
             field. `mode: \"rollback\"` (0566): `input_delay`, `max_rollback`; reports rollback \
             rate, depth, re-run ticks and lost script state. Reports `all_equal`, desyncs, \
             stalls, lag and bytes.",
            false,
            simulate,
        ),
        op(
            "desync_compare",
            "Compare two peers' bundles of one desync (from `desync_dir` or `netplay --desync-dir`): \
             the first tick and types that differ, their module, and the entity, component and \
             field differences at the failed tick.",
            false,
            compare,
        ),
        op(
            "achievements_check",
            "Validate an achievements and stats definitions file (format \
             marionette.achievements): ids are store-safe and unique, stat-driven achievements \
             name a defined stat. Returns the counts and ids.",
            false,
            check,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SimulateInput {
    /// Scene file, relative to the project root.
    pub scene: String,
    /// Players at the start, including the host when it plays (1 to 8). Default 2.
    pub players: Option<u8>,
    /// False: the host only runs the session, like a dedicated server, and every player is
    /// a client (decision 0811). Lockstep only. Default true.
    pub host_plays: Option<bool>,
    /// Ticks the host runs. Default 600.
    pub ticks: Option<u64>,
    /// Seed of the sims, the inputs and the network. Default 1.
    pub seed: Option<u64>,
    /// Simulated link, each direction. Default 40 ms, 10 ms jitter, 2% loss.
    pub link: Option<LinkConditions>,
    /// Compare state hashes every this many ticks (0 = never). Default 60.
    pub hash_interval: Option<u64>,
    /// Actions that travel. Default: the scene's action map.
    pub actions: Option<Vec<String>>,
    /// Chance per tick per action that a player changes it. Default 0.05.
    pub input_change: Option<f64>,
    /// A player who joins at this host tick (gets a snapshot).
    pub late_join_at: Option<u64>,
    /// A client slot whose game vanishes at `drop_at`.
    pub drop_slot: Option<u8>,
    pub drop_at: Option<u64>,
    /// Watching peers (1 to 32): no slot, no input; each gets a snapshot when it joins and must
    /// end in the host's state. They appear in `peers` with slot 255.
    pub watchers: Option<u8>,
    /// Host tick at which the watchers join. Default 0.
    pub watch_join_at: Option<u64>,
    /// Report each peer's first desync (decision 0575).
    pub desync_reports: Option<bool>,
    /// Also write the bundles here (newest 8 desyncs kept).
    pub desync_dir: Option<String>,
    /// The host's game vanishes at this host tick; the lowest slot left takes over.
    pub host_drop_at: Option<u64>,
    /// The `drop_slot` player comes back at this host tick from a new address.
    pub rejoin_at: Option<u64>,
    /// How long a dropped slot is kept (ms). Default 0, or 30000 with `rejoin_at`.
    pub rejoin_grace_ms: Option<u64>,
    /// `lockstep` (default) or `rollback`.
    pub mode: Option<engine_net::NetMode>,
    /// Rollback: ticks local input waits before it runs (0 to 15). Default 0.
    pub input_delay: Option<u8>,
    /// Rollback: ticks a player may run past the last confirmed one (1 to 60). Default 12.
    pub max_rollback: Option<u16>,
    /// Every player also streams two moving hand poses and two grips (decision 0812); the
    /// report then says how old a stream value was when stamped (`stream_age_ms`). Lockstep
    /// only. Default false.
    pub streams: Option<bool>,
    /// Each peer's link in kbit/s each way, host included (0815).
    pub rate_kbit: Option<f64>,
    /// Snapshot bytes a second per joiner (0815).
    pub snapshot_rate: Option<u32>,
    /// This client runs only `slow_speed` (default 0.5) of normal speed; it is reported
    /// `behind`, and dropped `max_lag_ticks` (default 1800) behind (0819).
    pub slow_slot: Option<u8>,
    pub slow_speed: Option<f64>,
    pub max_lag_ticks: Option<u64>,
    /// At this host tick the session goes back to tick `go_back_to` (default 0) (0819).
    pub go_back_at: Option<u64>,
    pub go_back_to: Option<u64>,
}

/// Desync folders kept in a `desync_dir`.
pub const KEEP_DESYNCS: usize = 8;

fn simulate(agent: &mut Agent, input: SimulateInput) -> Result<SimulateReport, Errors> {
    let path = agent.resolve(&input.scene)?;
    let d = SimulateOptions::default();
    let options = SimulateOptions {
        players: input.players.unwrap_or(d.players),
        host_plays: input.host_plays.unwrap_or(d.host_plays),
        ticks: input.ticks.unwrap_or(d.ticks),
        seed: input.seed.unwrap_or(d.seed),
        link: input.link.unwrap_or(d.link),
        hash_interval: input.hash_interval.unwrap_or(d.hash_interval),
        actions: input.actions.unwrap_or_default(),
        input_change: input.input_change.unwrap_or(d.input_change),
        late_join_at: input.late_join_at,
        drop_slot: input.drop_slot,
        drop_at: input.drop_at,
        watchers: input.watchers.unwrap_or(d.watchers),
        watch_join_at: input.watch_join_at,
        desync_reports: input.desync_reports.unwrap_or(false) || input.desync_dir.is_some(),
        host_drop_at: input.host_drop_at,
        rejoin_at: input.rejoin_at,
        rejoin_grace_ms: input.rejoin_grace_ms.unwrap_or(0),
        mode: input.mode.unwrap_or(d.mode),
        input_delay: input.input_delay.unwrap_or(d.input_delay),
        max_rollback: input.max_rollback.unwrap_or(d.max_rollback),
        streams: input.streams.unwrap_or(false),
        rate_kbit: input.rate_kbit.unwrap_or(0.0),
        snapshot_rate: input.snapshot_rate.unwrap_or(d.snapshot_rate),
        slow_slot: input.slow_slot,
        slow_speed: input.slow_speed.unwrap_or(d.slow_speed),
        max_lag_ticks: input.max_lag_ticks.unwrap_or(d.max_lag_ticks),
        go_back_at: input.go_back_at,
        go_back_to: input.go_back_to.unwrap_or(d.go_back_to),
    };
    if agent.read_only && input.desync_dir.is_some() {
        // The operation is read-only except for this folder: refuse the write, not the run.
        return Err(
            Diagnostic::error(codes::READ_ONLY, "cannot write `desync_dir`: read-only")
                .fix("use `desync_reports` for the comparison without files, or restart without --read-only")
                .into(),
        );
    }
    let dir = input
        .desync_dir
        .as_deref()
        .map(|d| agent.resolve(d))
        .transpose()?;
    let engine = agent.engine().clone();
    let shown = input.scene.as_str();
    let make = |seed: u64, _peer: usize| engine.load_file(&path, shown, seed).map_err(|e| e.to_string());
    let (mut report, bundles) = engine_net::simulate_each(&options, &make)
        .map_err(|m| Errors::from(Diagnostic::error(codes::BAD_INPUT, m).file(&input.scene)))?;
    if let (Some(dir), Some(shown_dir)) = (dir, input.desync_dir.as_deref()) {
        let written = write_bundles(&dir, &bundles, KEEP_DESYNCS).map_err(|e| {
            Errors::from(
                Diagnostic::error(
                    engine_core::error::codes::IO_WRITE,
                    format!("cannot write desync bundles: {e}"),
                )
                .file(shown_dir),
            )
        })?;
        report.bundles = written
            .iter()
            .filter_map(|p| p.strip_prefix(&dir).ok())
            .map(|p| format!("{shown_dir}/{}", p.display()).replace('\\', "/"))
            .collect();
    }
    Ok(report)
}

/// The file name of a bundle inside its desync folder.
pub fn bundle_name(b: &DesyncBundle) -> String {
    format!("slot-{}.desync", b.slot)
}

/// Writes `bundles` into `dir`, one folder per desync tick named `desync-<n>-t<tick>` (`n`
/// counts up from the highest folder already there, so names sort by age), and keeps the
/// newest `keep` folders. Returns the files written.
pub fn write_bundles(dir: &Path, bundles: &[DesyncBundle], keep: usize) -> std::io::Result<Vec<PathBuf>> {
    if bundles.is_empty() {
        return Ok(Vec::new());
    }
    std::fs::create_dir_all(dir)?;
    let mut next = std::fs::read_dir(dir)?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter_map(|n| n.strip_prefix("desync-")?.split('-').next()?.parse::<u64>().ok())
        .max()
        .map_or(0, |n| n + 1);
    let mut by_tick: BTreeMap<u64, Vec<&DesyncBundle>> = BTreeMap::new();
    for b in bundles {
        by_tick.entry(b.tick).or_default().push(b);
    }
    let mut written = Vec::new();
    for (tick, group) in by_tick {
        let folder = dir.join(format!("desync-{next:06}-t{tick}"));
        next += 1;
        std::fs::create_dir_all(&folder)?;
        for b in group {
            let file = folder.join(bundle_name(b));
            engine_host::write_replacing(&file, &b.encode(), None)?;
            written.push(file);
        }
    }
    engine_host::keep_newest(dir, "desync-", keep);
    written.retain(|f| f.exists());
    Ok(written)
}

/// Reads one bundle file through the file layer, refusing one over the size limit before
/// reading it.
pub fn read_bundle(path: &Path, shown: &str) -> Result<DesyncBundle, Errors> {
    let bad = |m: String| Errors::from(Diagnostic::error(codes::BAD_INPUT, m).file(shown));
    let size = engine_host::files::size(path).map_err(|e| bad(format!("cannot read {shown}: {e}")))?;
    if size > MAX_BUNDLE as u64 {
        return Err(bad(format!(
            "{shown} is {size} bytes, over the {MAX_BUNDLE} byte limit of a bundle"
        )));
    }
    let bytes = engine_host::files::read(path).map_err(|e| bad(format!("cannot read {shown}: {e}")))?;
    DesyncBundle::decode(&bytes).map_err(|e| bad(format!("{shown}: {e}")))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompareInput {
    /// A bundle file (for example the host's `slot-0.desync`).
    pub a: String,
    /// Another peer's bundle of the same desync.
    pub b: String,
    /// Differences to list (default 8).
    pub limit: Option<usize>,
}

fn compare(agent: &mut Agent, input: CompareInput) -> Result<DesyncReport, Errors> {
    let a = read_bundle(&agent.resolve(&input.a)?, &input.a)?;
    let b = read_bundle(&agent.resolve(&input.b)?, &input.b)?;
    desync::compare(&a, &b, &agent.engine().modules(), input.limit.unwrap_or(8)).map_err(|m| {
        Errors::from(
            Diagnostic::error(codes::BAD_INPUT, m)
                .fix("give two bundles from one desync folder, one per peer"),
        )
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckInput {
    /// Definitions file, relative to the project root.
    pub file: String,
}

#[derive(Serialize, JsonSchema)]
pub struct CheckOutput {
    pub achievements: Vec<String>,
    pub stats: Vec<String>,
    /// Achievements unlocked by a stat threshold.
    pub stat_driven: usize,
}

fn check(agent: &mut Agent, input: CheckInput) -> Result<CheckOutput, Errors> {
    let path = agent.resolve(&input.file)?;
    let text = std::fs::read_to_string(&path).map_err(|e| {
        Errors::from(
            Diagnostic::error(codes::BAD_INPUT, format!("cannot read {}: {e}", input.file)).file(&input.file),
        )
    })?;
    let defs = engine_platform::parse_definitions(&text)
        .map_err(|e| Errors::from(Diagnostic::error(e.code, e.message).file(&input.file)))?;
    Ok(CheckOutput {
        stat_driven: defs.achievements.iter().filter(|a| a.stat.is_some()).count(),
        achievements: defs.achievements.into_iter().map(|a| a.id).collect(),
        stats: defs.stats.into_iter().map(|s| s.id).collect(),
    })
}
