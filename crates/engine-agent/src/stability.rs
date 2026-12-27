//! Stability suites (decision 0031): every game mode the engine supports is run for a long,
//! seeded, replayable stretch and must not crash, hang, lose determinism, miss its time budget
//! or grow its memory. Results are data; a failure carries everything an agent needs to
//! reproduce and fix it (mode, scene, seed, tick, message, backtrace, the input it was fed, and
//! the command that replays it).
//!
//! Suite file (`stability/suite.json`, paths relative to the project root):
//!
//! ```json
//! {
//!   "format": "marionette.stability-suite", "version": 1, "seed": 1,
//!   "modes": [
//!     { "name": "physics-3d", "kind": "sim", "scene": "examples/playground3d.scene.json",
//!       "random_input": true, "fast_ticks": 600, "long_ticks": 36000, "tick_budget_ms": 2.0 }
//!   ],
//!   "exempt": { "examples/other.scene.json": "why it has no mode of its own" }
//! }
//! ```
//!
//! Kinds: `sim` (headless ticks), `render` (one tick and one offscreen frame per step; `views`
//! 2 renders both eyes of an emulated headset), `agent` (an agent drives a live session through
//! the operation table: step with input, observe, edit, snapshot, restore).
//!
//! Wall-clock time is read here only around the simulation (as `session` stats do), never by it.

use crate::{Agent, Op, op, read_text};
use engine_core::scene::SceneId;
use engine_core::{Diagnostic, Errors, EventLog, Sim, SimSnapshot};
use engine_input::{ActionMap, InputEvent};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once, mpsc};
use std::time::{Duration, Instant};

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "stability_run",
        "Run the stability suite (default `stability/suite.json`): every game mode for `fast` or `long` \
         length with seeded random input. Checks no panic, no hang, same hash on replay and after a \
         snapshot/restore, time budgets and memory growth. Failures come back as data with seed, tick, \
         backtrace and a reproduce command.",
        false,
        run,
    )]
}

pub const SUITE_FORMAT: &str = "marionette.stability-suite";
pub const REPORT_FORMAT: &str = "marionette.stability-report";
pub const DEFAULT_SUITE: &str = "stability/suite.json";
const THREAD_PREFIX: &str = "stability-";
/// Most measured runs a mode may ask for with `timing_runs`.
pub const MAX_TIMING_RUNS: u32 = 9;

/// Stable error codes of this module.
pub mod errors {
    pub const SUITE: &str = "stability.suite";
    pub const UNKNOWN_MODE: &str = "stability.unknown_mode";
    pub const SHARD: &str = "stability.shard";
}

/// What kind of failure a mode had. Stable strings: agents branch on them.
pub mod failure {
    /// The engine panicked. `backtrace` is set.
    pub const PANIC: &str = "panic";
    /// No tick finished for `hang_ms`.
    pub const HANG: &str = "hang";
    /// A second run with the same scene, seed and input gave another state hash.
    pub const NONDETERMINISM: &str = "nondeterminism";
    /// Restoring the mid-run snapshot and running to the end gave another state hash.
    pub const SNAPSHOT: &str = "snapshot";
    /// A time budget was missed (p99 above budget x scale).
    pub const BUDGET: &str = "budget";
    /// Memory grew more than the mode allows after warm-up.
    pub const MEMORY: &str = "memory";
    /// A script threw during a tick (`script_error` events).
    pub const SCRIPT_ERROR: &str = "script_error";
    /// Loading or an operation returned an error.
    pub const ERROR: &str = "error";
    /// The runs of a mode with `timing_runs` ended at different state hashes.
    pub const TIMING_RUNS_DIFFER: &str = "timing_runs_differ";
}

// ---------------------------------------------------------------------------------------------
// Suite file

#[derive(Deserialize, Serialize, JsonSchema, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Suite {
    pub format: String,
    pub version: u32,
    /// Seed of the fast suite (long runs use `seed`, `seed + 1`, ...).
    #[serde(default = "one")]
    pub seed: u64,
    pub modes: Vec<Mode>,
    /// Scene files that deliberately have no mode, with the reason.
    #[serde(default)]
    pub exempt: BTreeMap<String, String>,
}

fn one() -> u64 {
    1
}

#[derive(Deserialize, Serialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Headless ticks only.
    Sim,
    /// One tick and one offscreen frame per step (needs a GPU; software GPUs count).
    Render,
    /// An agent drives a live session through the operation table.
    Agent,
}

/// One operation run before the mode (for example to generate its scene).
#[derive(Deserialize, Serialize, JsonSchema, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct SetupOp {
    pub op: String,
    #[serde(default)]
    pub input: Value,
}

#[derive(Deserialize, Serialize, JsonSchema, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Mode {
    /// Unique name, e.g. `physics-3d`.
    pub name: String,
    /// What game mode this stands for (one line).
    #[serde(default)]
    pub description: String,
    pub kind: Kind,
    pub scene: String,
    /// Feed seeded random presses of every input in the scene's action map.
    #[serde(default)]
    pub random_input: bool,
    /// Feed seeded random typing: text with composed characters and caret keys (decision 0513).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub random_text: bool,
    /// Scripted input file instead (or as well).
    pub input: Option<String>,
    pub fast_ticks: u64,
    pub long_ticks: u64,
    /// p99 budget of one simulation tick, milliseconds (release build).
    pub tick_budget_ms: Option<f64>,
    /// p99 budget of one whole frame (tick + extract + render + GPU wait), milliseconds.
    pub frame_budget_ms: Option<f64>,
    /// Allowed resident memory growth after warm-up, MiB (default 32).
    pub memory_growth_mib: Option<f64>,
    /// Render size (default `320x180`).
    pub size: Option<String>,
    /// Views per frame: 1, or 2 for both eyes of an emulated headset (default 1).
    pub views: Option<u32>,
    /// Seconds without a finished tick that count as a hang (default 20).
    pub hang_s: Option<f64>,
    /// Play the measured run this many times from a fresh load (1 to 9, default 1) and judge
    /// each tick's lowest time over the runs (decision 0900). Release timing only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timing_runs: Option<u32>,
    /// Script errors during the run are allowed (default false: any is a failure).
    #[serde(default)]
    pub allow_script_errors: bool,
    /// Skip the replay check (same input, same hash).
    #[serde(default)]
    pub no_replay: bool,
    /// Skip the snapshot check (restore the mid-run snapshot, run on, same hash).
    #[serde(default)]
    pub no_snapshot: bool,
    /// Operations to run first (with the caller's read-only setting, so read-only refuses them).
    #[serde(default)]
    pub setup: Vec<SetupOp>,
    /// `agent` kind: files (relative to the scene) reloaded with `assets_reload` after every
    /// step, to check that repeated reloads keep memory flat (decision 0540).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reload_assets: Vec<String>,
    /// `sim` kind: roll back as a rollback game does (decision 0567): keep a snapshot of every
    /// tick and every `every` ticks restore the one from `depth` ticks ago and run those
    /// ticks again. The replay check then compares with a run that never rolled back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback: Option<RollbackStress>,
}

/// How often and how far a `sim` mode rolls back ([`Mode::rollback`]).
#[derive(Deserialize, Serialize, JsonSchema, Clone, Copy, Debug)]
#[serde(deny_unknown_fields)]
pub struct RollbackStress {
    /// Ticks between rollbacks (1 or more).
    pub every: u64,
    /// Ticks each rollback goes back and runs again (1 to 60).
    pub depth: u64,
}

/// Reads and checks a suite file.
pub fn load_suite(agent: &Agent, path: &str) -> Result<Suite, Errors> {
    let text = read_text(&agent.resolve(path)?, path)?;
    let suite: Suite = serde_json::from_str(&text).map_err(|e| {
        Errors::from(
            Diagnostic::error(errors::SUITE, format!("invalid stability suite: {e}"))
                .file(path)
                .at(Some(e.line()), Some(e.column()))
                .fix("see `stability_run` in docs/ai/reference/operations.md and docs/ai/STABILITY.md"),
        )
    })?;
    let mut problems = Vec::new();
    if suite.format != SUITE_FORMAT {
        problems.push(format!("format must be `{SUITE_FORMAT}`"));
    }
    let mut seen = std::collections::BTreeSet::new();
    for m in &suite.modes {
        if !seen.insert(m.name.as_str()) {
            problems.push(format!("mode `{}` appears twice", m.name));
        }
        if m.fast_ticks == 0 || m.long_ticks < m.fast_ticks {
            problems.push(format!("mode `{}`: need 0 < fast_ticks <= long_ticks", m.name));
        }
        if !matches!(m.views.unwrap_or(1), 1 | 2) {
            problems.push(format!("mode `{}`: views must be 1 or 2", m.name));
        }
        if m.views.unwrap_or(1) == 2 && m.kind != Kind::Render {
            problems.push(format!("mode `{}`: views 2 needs kind `render`", m.name));
        }
        if let Some(r) = m.rollback
            && (m.kind != Kind::Sim || r.every == 0 || !(1..=60).contains(&r.depth))
        {
            problems.push(format!(
                "mode `{}`: rollback needs kind `sim`, every >= 1 and depth 1 to 60",
                m.name
            ));
        }
        if let Some(n) = m.timing_runs
            && !(1..=MAX_TIMING_RUNS).contains(&n)
        {
            problems.push(format!(
                "mode `{}`: timing_runs must be 1 to {MAX_TIMING_RUNS}, not {n}",
                m.name
            ));
        }
    }
    if problems.is_empty() {
        Ok(suite)
    } else {
        Err(Diagnostic::error(
            errors::SUITE,
            format!("invalid stability suite: {}", problems.join("; ")),
        )
        .file(path)
        .into())
    }
}

// ---------------------------------------------------------------------------------------------
// Operation input and output

#[derive(Deserialize, Serialize, JsonSchema, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Length {
    /// `fast_ticks` per mode, one seed: every push.
    #[default]
    Fast,
    /// `long_ticks` per mode, `seeds` seeds: scheduled or on demand.
    Long,
}

/// Makes the harness fail on purpose, to test that failures are caught and reported.
#[derive(Deserialize, Serialize, JsonSchema, Clone, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct Inject {
    /// Only this mode (default: every mode).
    pub mode: Option<String>,
    /// Panic at this tick.
    pub panic_at: Option<u64>,
    /// Stop making progress at this tick (until the hang is detected).
    pub hang_at: Option<u64>,
    /// Seed the replay run's simulation RNG differently (its input stays the same).
    #[serde(default)]
    pub nondeterminism: bool,
    /// Sleep this long in every tick (to miss a budget).
    pub slow_ms: Option<f64>,
    /// Keep this many KiB per tick alive until the run ends (to fail the memory check).
    pub leak_kib: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunInput {
    /// Suite file (default `stability/suite.json`).
    pub suite: Option<String>,
    /// Only these modes (default: all).
    #[serde(default)]
    pub modes: Vec<String>,
    /// `fast` (default) or `long`.
    #[serde(default)]
    pub length: Length,
    /// First seed (default: the suite's seed).
    pub seed: Option<u64>,
    /// Seeds per mode (default 1 for fast, 3 for long).
    pub seeds: Option<u32>,
    /// Ticks per mode, overriding fast_ticks/long_ticks.
    pub ticks: Option<u64>,
    /// Multiplies every time budget (default: env `SPROUTYARD_BUDGET_SCALE`, else 1).
    pub budget_scale: Option<f64>,
    /// Check time budgets (default: only in release builds; debug timings mean nothing).
    pub enforce_timing: Option<bool>,
    /// Seconds without a finished tick that count as a hang, overriding every mode's `hang_s`.
    pub hang_s: Option<f64>,
    /// Test the harness: make modes fail on purpose.
    pub inject: Option<Inject>,
    /// Run share `"k/n"` of the modes, balanced by estimated cost (docs/ai/STABILITY.md).
    pub shard: Option<String>,
    /// Start no run expected to end after this many seconds; the rest is listed in `skipped`.
    pub time_limit_s: Option<f64>,
    /// Start the mode list this many places further on (wrapping).
    pub rotate: Option<u64>,
    /// Seconds past the limit before a running run is cut (default 300).
    pub cut_grace_s: Option<f64>,
    /// Rewrite the report here after every run (`finished: false` until the last).
    pub progress_file: Option<String>,
}

#[derive(Serialize, JsonSchema, Clone, Debug, Default)]
pub struct Percentiles {
    pub count: usize,
    pub avg_ms: f64,
    pub p50_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
}

impl Percentiles {
    fn of(samples: &[f64]) -> Self {
        if samples.is_empty() {
            return Self::default();
        }
        let mut s = samples.to_vec();
        s.sort_by(f64::total_cmp);
        let pct = |p: f64| s[((s.len() as f64 - 1.0) * p).round() as usize];
        let r = |x: f64| (x * 1000.0).round() / 1000.0;
        Self {
            count: s.len(),
            avg_ms: r(s.iter().sum::<f64>() / s.len() as f64),
            p50_ms: r(pct(0.5)),
            p99_ms: r(pct(0.99)),
            max_ms: r(s.last().copied().unwrap_or(0.0)),
        }
    }
}

// One measured run's own times after warm-up, milliseconds (not judged).
#[derive(Serialize, JsonSchema, Clone, Debug, Default, PartialEq)]
pub struct RunTiming {
    pub tick_p99_ms: f64,
    pub tick_max_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_p99_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_max_ms: Option<f64>,
}

/// Per tick index, the lowest time over the runs (as long as the shortest run).
fn fastest_per_tick(runs: &[&[f64]]) -> Vec<f64> {
    let len = runs.iter().map(|r| r.len()).min().unwrap_or(0);
    (0..len)
        .map(|i| runs.iter().map(|r| r[i]).fold(f64::INFINITY, f64::min))
        .collect()
}

/// The judged tick and frame percentiles of one mode from its runs' per-tick times (`ticks[i]`
/// and `frames[i]` of run `i`; no frames without a renderer), after the first `skip`: those
/// of each tick's lowest time. With one run they are that run's own, and no run is listed.
fn timing_of(
    ticks: &[&[f64]],
    frames: &[&[f64]],
    skip: usize,
) -> (Percentiles, Option<Percentiles>, Vec<RunTiming>) {
    fn warm(v: &[f64], skip: usize) -> &[f64] {
        &v[skip.min(v.len())..]
    }
    let tick = Percentiles::of(warm(&fastest_per_tick(ticks), skip));
    let has_frames = frames.iter().any(|f| !f.is_empty());
    let frame = has_frames.then(|| Percentiles::of(warm(&fastest_per_tick(frames), skip)));
    let mut runs = Vec::new();
    if ticks.len() > 1 {
        for (i, t) in ticks.iter().enumerate() {
            let t = Percentiles::of(warm(t, skip));
            let f = frames
                .get(i)
                .filter(|_| has_frames)
                .map(|f| Percentiles::of(warm(f, skip)));
            runs.push(RunTiming {
                tick_p99_ms: t.p99_ms,
                tick_max_ms: t.max_ms,
                frame_p99_ms: f.as_ref().map(|f| f.p99_ms),
                frame_max_ms: f.as_ref().map(|f| f.max_ms),
            });
        }
    }
    (tick, frame, runs)
}

/// The failure message when a timing run ended at another state hash than the first: the
/// per-tick minimum compares runs that must do the same work.
fn timing_runs_differ(hashes: &[String]) -> Option<String> {
    let first = hashes.first()?;
    let (i, h) = hashes.iter().enumerate().find(|(_, h)| *h != first)?;
    Some(format!(
        "timing run {} of {} ended at {h}, run 1 at {first}: the runs did not do the same work",
        i + 1,
        hashes.len()
    ))
}

#[derive(Serialize, JsonSchema, Clone, Debug, Default)]
pub struct Memory {
    /// What was measured: `heap` (counted heap, decision 0069), `resident` (process RSS) or
    /// the name of a custom probe.
    pub probe: String,
    pub start_mib: f64,
    pub after_warmup_mib: f64,
    pub end_mib: f64,
    pub peak_mib: f64,
    pub growth_mib: f64,
    pub limit_mib: f64,
    /// Resident size growth after warm-up, for information when the check used another
    /// probe (not judged: allocator arenas and drivers move it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resident_growth_mib: Option<f64>,
}

#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct Failure {
    /// One of `panic`, `hang`, `nondeterminism`, `snapshot`, `budget`, `memory`,
    /// `script_error`, `error`, `timing_runs_differ`.
    pub kind: String,
    /// Tick the failure happened at, if it belongs to one.
    pub tick: Option<u64>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backtrace: Option<String>,
}

#[derive(Serialize, JsonSchema, Clone, Debug, Default)]
pub struct ModeResult {
    pub format: String,
    pub mode: String,
    pub description: String,
    pub kind: String,
    pub scene: String,
    pub seed: u64,
    pub ticks: u64,
    pub passed: bool,
    /// Why the mode did not run (no GPU). Not a failure unless `SPROUTYARD_REQUIRE_GPU=1`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
    pub failures: Vec<Failure>,
    /// Ticks completed before the end or the failure.
    pub ticks_done: u64,
    pub state_hash: String,
    // With several timing runs: of each tick's lowest time (decision 0900).
    pub tick: Percentiles,
    /// Whole frames after warm-up (the first fifth of the run is left out); `max_ms` is the
    /// worst frame after warm-up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<Percentiles>,
    /// The first frame of a render mode: models load and pipelines are made (decision 0412).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_frame_ms: Option<f64>,
    /// Pipelines made after the first frame of a render mode (decision 0412). Each one
    /// stopped a frame for a driver compile, so the worst frame after warm-up is often one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub late_pipelines: Option<u32>,
    /// The GPU adapter of a render mode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu: Option<String>,
    /// Whether `frame_budget_ms` was checked: only on a hardware GPU (decision 0023).
    // A software rasterizer (lavapipe, WARP) draws on the CPU and says nothing about frame
    // time. Tick budgets are checked either way.
    pub frame_budget_checked: bool,
    pub tick_budget_ms: Option<f64>,
    pub frame_budget_ms: Option<f64>,
    /// Per timing run, not judged.
    // Listed when `timing_runs` is above 1 and timing is checked. The per-tick minimum
    // hides a stall that does not repeat on the same tick (disk, thread); a run's max shows it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub timing_runs: Vec<RunTiming>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<Memory>,
    pub entities_start: usize,
    pub entities_end: usize,
    pub engine_events: usize,
    pub script_errors: usize,
    pub seconds: f64,
    /// Shell command that reruns exactly this mode, seed and length.
    pub reproduce: String,
    /// The input this run was fed (only when it failed), as a replayable events file body.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_events: Option<Vec<InputEvent>>,
}

#[derive(Serialize, JsonSchema)]
pub struct RunOutput {
    pub suite: String,
    pub length: Length,
    pub passed: bool,
    pub timing_enforced: bool,
    pub budget_scale: f64,
    pub build: String,
    /// The shard that ran, `"k/n"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shard: Option<String>,
    /// False while a progress report is written before the last run; true in the final one.
    /// A report that stays `false` belongs to a job that was cancelled or killed.
    pub finished: bool,
    /// Every selected mode and seed ran (nothing in `skipped`).
    pub complete: bool,
    /// Runs not started because of the time limit.
    pub skipped: Vec<Skipped>,
    pub results: Vec<ModeResult>,
}

/// A mode and seed that the time limit kept from starting.
#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct Skipped {
    pub mode: String,
    pub seed: u64,
    /// Shell command that runs exactly this one.
    pub reproduce: String,
    /// Set when the run was started and then cut at the hard deadline.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

// ---------------------------------------------------------------------------------------------
// Memory probe

/// Reads the memory in use, in bytes; `None` if unavailable on this platform.
pub type MemoryProbe = fn() -> Option<u64>;

/// The counted heap when the binary installed `engine_host::alloc::Counting` (the
/// `sproutyard` binary does): it measures what the engine keeps on every platform and is not
/// moved by allocator arenas the way resident size is (decision 0069). Otherwise resident
/// size where the platform has one.
fn probe() -> (&'static str, MemoryProbe) {
    if heap_bytes().is_some() {
        ("heap", heap_bytes)
    } else {
        ("resident", resident_bytes)
    }
}

/// Live bytes of the counted heap; `None` unless `Counting` is the global allocator.
pub fn heap_bytes() -> Option<u64> {
    Some(engine_host::alloc::stats().live_bytes).filter(|b| *b > 0)
}

/// Process resident set size (Linux: `/proc/self/statm`). `None` elsewhere.
pub fn resident_bytes() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = text.split_whitespace().nth(1)?.parse().ok()?;
    Some(pages * 4096)
}

fn mib(bytes: u64) -> f64 {
    (bytes as f64 / (1024.0 * 1024.0) * 100.0).round() / 100.0
}

// ---------------------------------------------------------------------------------------------
// Panics: a hook keeps the message and backtrace of panics on stability worker threads.

type PanicRecord = (String, String);
static PANICS: Mutex<BTreeMap<String, PanicRecord>> = Mutex::new(BTreeMap::new());

fn install_panic_hook() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let thread = std::thread::current();
            match thread.name().filter(|n| n.starts_with(THREAD_PREFIX)) {
                Some(name) => {
                    let payload = info
                        .payload()
                        .downcast_ref::<&str>()
                        .map(|s| s.to_string())
                        .or_else(|| info.payload().downcast_ref::<String>().cloned())
                        .unwrap_or_else(|| "non-string panic payload".into());
                    let at = info
                        .location()
                        .map(|l| format!(" at {}:{}", l.file(), l.line()))
                        .unwrap_or_default();
                    let mut bt = std::backtrace::Backtrace::force_capture().to_string();
                    if bt.len() > 24_000 {
                        bt.truncate(24_000);
                        bt.push_str("\n...(truncated)");
                    }
                    PANICS
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(name.to_string(), (format!("{payload}{at}"), bt));
                }
                None => previous(info),
            }
        }));
    });
}

// ---------------------------------------------------------------------------------------------
// Random input

/// Seeded random input for `ticks` ticks over every device input in the action map: about one
/// change every six ticks; keys toggle, axes take values in steps of 0.1. Independent of the
/// simulation's own RNG, so feeding it does not change what the scene does with its seed.
pub fn random_events(map: &ActionMap, seed: u64, ticks: u64) -> Vec<InputEvent> {
    let mut inputs: Vec<&str> = map
        .actions
        .values()
        .flat_map(|a| a.bindings.iter().map(|b| b.input.as_str()))
        .collect();
    inputs.sort_unstable();
    inputs.dedup();
    if inputs.is_empty() {
        return Vec::new();
    }
    let mut rng = engine_core::rng::SimRng::new(seed ^ 0x5717_ab11_7e57_0001);
    let mut held: BTreeMap<&str, bool> = BTreeMap::new();
    let mut out = Vec::new();
    for tick in 0..ticks {
        if !rng.next_u64().is_multiple_of(6) {
            continue;
        }
        let input = inputs[(rng.next_u64() % inputs.len() as u64) as usize];
        let value = if input.starts_with("axis:") {
            ((rng.next_u64() % 21) as f32 - 10.0) / 10.0
        } else {
            let h = held.entry(input).or_insert(false);
            *h = !*h;
            if *h { 1.0 } else { 0.0 }
        };
        out.push(InputEvent {
            tick,
            input: Some(input.to_string()),
            action: None,
            value,
            ..InputEvent::default()
        });
    }
    out
}

/// Seeded random typing for `ticks` ticks (decision 0513): about one event every four ticks,
/// text (plain letters, precomposed and combining accents, a flag, a line break, a long
/// paste) or a caret, selection, copy or Enter key. Independent of the scene's RNG.
pub fn random_text(seed: u64, ticks: u64) -> Vec<InputEvent> {
    use engine_core::text_entry::Edit;
    const TEXTS: [&str; 8] = ["a", "Zo", "é", "e\u{0301}", "🇫🇷", " ", "line\nbreak", "ß"];
    let long = "paste ".repeat(40);
    let mut rng = engine_core::rng::SimRng::new(seed ^ 0x7e47_5eed_0513_0001);
    let mut out = Vec::new();
    for tick in 0..ticks {
        if !rng.next_u64().is_multiple_of(4) {
            continue;
        }
        let pick = rng.next_u64();
        out.push(match pick % 10 {
            0..=5 => InputEvent::text(tick, TEXTS[(pick / 10 % TEXTS.len() as u64) as usize]),
            6 if (pick / 10).is_multiple_of(8) => InputEvent::text(tick, &long),
            _ => InputEvent::edit(tick, Edit::ALL[(pick / 10 % Edit::ALL.len() as u64) as usize]),
        });
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Running

fn run(agent: &mut Agent, input: RunInput) -> Result<RunOutput, Errors> {
    if let Some(file) = &input.progress_file {
        // Written past the agent, after every run.
        crate::may_write(&agent.root().join(file), file)?;
    }
    let suite_path = input.suite.clone().unwrap_or_else(|| DEFAULT_SUITE.into());
    let suite = load_suite(agent, &suite_path)?;
    for name in &input.modes {
        if !suite.modes.iter().any(|m| &m.name == name) {
            let names: Vec<&str> = suite.modes.iter().map(|m| m.name.as_str()).collect();
            return Err(
                Diagnostic::error(errors::UNKNOWN_MODE, format!("no mode `{name}` in {suite_path}"))
                    .fix(format!("modes: {}", names.join(", ")))
                    .into(),
            );
        }
    }
    let budget_scale = input.budget_scale.unwrap_or_else(|| {
        std::env::var("SPROUTYARD_BUDGET_SCALE")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1.0)
    });
    let release = !cfg!(debug_assertions);
    let timing_enforced = input.enforce_timing.unwrap_or(release);
    let first_seed = input.seed.unwrap_or(suite.seed);
    let seeds = input.seeds.unwrap_or(match input.length {
        Length::Fast => 1,
        Length::Long => 3,
    });
    let shard = input.shard.as_deref().map(parse_shard).transpose()?;
    // Suite order, then this shard's share, then rotated: the order is a pure function of
    // the suite, the shard and the rotation, so a night can be reproduced.
    let mut selected: Vec<&Mode> = suite
        .modes
        .iter()
        .filter(|m| input.modes.is_empty() || input.modes.contains(&m.name))
        .collect();
    if let Some((k, n)) = shard {
        selected = shard_by_cost(selected, k, n, |m| {
            run_cost(m, input.length, input.ticks) * u64::from(seeds.max(1))
        });
    }
    if let Some(r) = input.rotate.filter(|_| !selected.is_empty()) {
        let by = (r % selected.len() as u64) as usize;
        selected.rotate_left(by);
    }
    install_panic_hook();
    let started = Instant::now();
    // A few minutes above the start limit: estimates are good to about 25%, and a run that
    // is still going after that would take the job past its own limit and lose the shard.
    let deadline = input
        .time_limit_s
        .map(|l| started + Duration::from_secs_f64(l + input.cut_grace_s.unwrap_or(CUT_GRACE_S)));
    let frame = Frame {
        suite: &suite_path,
        length: input.length,
        shard: input.shard.as_deref(),
        release,
        timing_enforced,
        budget_scale,
    };
    let mut results: Vec<ModeResult> = Vec::new();
    let mut skipped: Vec<Skipped> = Vec::new();
    let total_runs = selected.len() as u64 * u64::from(seeds.max(1));
    let mut run_index = 0u64;
    for mode in selected {
        let ticks = input.ticks.unwrap_or(match input.length {
            Length::Fast => mode.fast_ticks,
            Length::Long => mode.long_ticks,
        });
        let inject = input
            .inject
            .clone()
            .filter(|i| i.mode.as_ref().is_none_or(|m| m == &mode.name));
        let mut setup_error = None;
        let mut setup_done = false;
        let mut last_seconds = 0.0;
        // What this run is likely to take: the same mode's last seed, or the shard's measured
        // seconds per cost unit times this run's cost (the first run has no data and starts).
        let estimate = |last: f64, results: &[ModeResult]| -> f64 {
            // Seconds per cost unit of this kind of mode on this machine (a software GPU is
            // several times slower than the CPU for render modes and not for sim modes);
            // all kinds together when this kind has not run yet.
            let rate = |same_kind: bool| -> Option<f64> {
                let (mut secs, mut cost) = (0.0, 0u64);
                for r in results {
                    let Some(m) = suite.modes.iter().find(|m| m.name == r.mode) else {
                        continue;
                    };
                    if !same_kind || m.kind == mode.kind {
                        secs += r.seconds;
                        cost += run_cost(m, input.length, input.ticks);
                    }
                }
                (cost > 0).then_some(secs / cost as f64)
            };
            let by_rate = rate(true)
                .or_else(|| rate(false))
                .map_or(0.0, |r| r * run_cost(mode, input.length, input.ticks) as f64);
            // 25% margin: a run's time varies and the job limit sits above the start limit.
            last.max(by_rate) * 1.25
        };
        for k in 0..seeds.max(1) {
            let seed = first_seed + u64::from(k);
            agent.step(run_index, total_runs, || {
                format!("{} seed {seed}", mode.name).into()
            })?;
            run_index += 1;
            // A later seed starts only if the one before it says it would fit.
            let out_of_time = input.time_limit_s.is_some_and(|limit| {
                started.elapsed().as_secs_f64() + estimate(last_seconds, &results) >= limit
            });
            if out_of_time {
                skipped.push(Skipped {
                    mode: mode.name.clone(),
                    seed,
                    reproduce: reproduce(&suite_path, &mode.name, seed, ticks),
                    note: None,
                });
                continue;
            }
            if !setup_done {
                setup_done = true;
                // The caller's operation table is checked out while this operation runs, so
                // setup goes through a second agent on the same project with the same
                // read-only setting.
                let mut helper = (!mode.setup.is_empty())
                    .then(|| Agent::with_engine(agent.root(), agent.read_only(), agent.engine().clone()));
                for s in &mode.setup {
                    // Made above whenever there is setup.
                    let Some(helper) = helper.as_mut() else {
                        break;
                    };
                    if let Err(e) = helper.call(&s.op, s.input.clone()) {
                        setup_error = Some(format!("setup operation `{}` failed: {e}", s.op));
                        break;
                    }
                }
            }
            let mut job_mode = mode.clone();
            job_mode.hang_s = input.hang_s.or(mode.hang_s);
            let job = Job {
                engine: agent.engine().clone(),
                mode: job_mode,
                root: agent.root().to_path_buf(),
                scene_path: agent.resolve(&mode.scene)?,
                input_path: mode.input.as_deref().map(|p| agent.resolve(p)).transpose()?,
                seed,
                ticks,
                budget_scale,
                timing_enforced,
                inject: inject.clone().unwrap_or_default(),
                deadline,
            };
            let mut result = match &setup_error {
                Some(message) => {
                    let mut r = job.empty_result();
                    r.failures.push(Failure {
                        kind: failure::ERROR.into(),
                        tick: None,
                        message: message.clone(),
                        backtrace: None,
                    });
                    r
                }
                None => supervise(job),
            };
            result.passed = result.failures.is_empty();
            result.reproduce = reproduce(&suite_path, &mode.name, seed, ticks);
            if result.passed {
                result.input_events = None;
            }
            last_seconds = result.seconds;
            if result.skipped.as_deref().is_some_and(|m| m.starts_with(CUT)) {
                // Abandoned at the hard deadline: listed as not run, not judged.
                skipped.push(Skipped {
                    mode: mode.name.clone(),
                    seed,
                    reproduce: result.reproduce.clone(),
                    note: result.skipped.clone(),
                });
                eprintln!(
                    "cut {} seed {} {}",
                    mode.name,
                    seed,
                    result.skipped.as_deref().unwrap_or("")
                );
                continue;
            }
            if input.progress_file.is_some() {
                // One line per run in the job log, so the real times are readable even when
                // the job is cancelled and its report cannot be downloaded.
                eprintln!(
                    "run {} seed {} ticks {} seconds {:.0} {}",
                    result.mode,
                    result.seed,
                    result.ticks,
                    result.seconds,
                    if result.passed { "ok" } else { "FAILED" }
                );
            }
            results.push(result);
            if let Some(path) = &input.progress_file {
                // Best effort: a full disk must not turn a finished run into a failure.
                let _ = write_progress(path, &frame.summarize(false, &results, &skipped));
            }
        }
    }
    let report = frame.summarize(true, &results, &skipped);
    if let Some(path) = &input.progress_file {
        let _ = write_progress(path, &report);
    }
    Ok(report)
}

/// What a report says that does not change while the run goes on.
struct Frame<'a> {
    suite: &'a str,
    length: Length,
    shard: Option<&'a str>,
    release: bool,
    timing_enforced: bool,
    budget_scale: f64,
}

impl Frame<'_> {
    fn summarize(&self, finished: bool, results: &[ModeResult], skipped: &[Skipped]) -> RunOutput {
        RunOutput {
            suite: self.suite.to_string(),
            length: self.length,
            passed: results.iter().all(|r| r.passed),
            timing_enforced: self.timing_enforced,
            budget_scale: self.budget_scale,
            build: if self.release { "release" } else { "debug" }.into(),
            shard: self.shard.map(str::to_string),
            finished,
            complete: skipped.is_empty(),
            skipped: skipped.to_vec(),
            // A copy: the progress report is written while the run goes on.
            results: results.to_vec(),
        }
    }
}

/// A first guess at how long one run of `mode` takes, in arbitrary units: ticks, times a
/// weight per kind (a rendered tick draws a frame, an agent tick goes through the operation
/// table), times the measured runs (`timing_runs`). The nightly summary lists the slowest real
/// runs so the weights can be corrected.
fn run_cost(mode: &Mode, length: Length, ticks: Option<u64>) -> u64 {
    let ticks = ticks.unwrap_or(match length {
        Length::Fast => mode.fast_ticks,
        Length::Long => mode.long_ticks,
    });
    let weight = match mode.kind {
        Kind::Sim => 1,
        Kind::Agent => 5,
        Kind::Render => 30,
    };
    // Each further timing run plays the measured run again.
    let runs = u64::from(mode.timing_runs.unwrap_or(1).clamp(1, MAX_TIMING_RUNS));
    ticks.saturating_mul(weight).saturating_mul(runs)
}

/// Shard `k` of `n`: the modes are dealt out heaviest first, each to the shard with the least
/// cost so far (ties go to the lower shard), so every shard gets about the same work. Pure
/// function of the suite, so every night and every machine cuts it the same way. The result
/// keeps suite order.
fn shard_by_cost(modes: Vec<&Mode>, k: u64, n: u64, cost: impl Fn(&Mode) -> u64) -> Vec<&Mode> {
    let mut order: Vec<usize> = (0..modes.len()).collect();
    // Stable sort: equal costs stay in suite order.
    order.sort_by_key(|&i| std::cmp::Reverse(cost(modes[i])));
    let mut load = vec![0u64; n as usize];
    let mut mine = vec![false; modes.len()];
    for i in order {
        let lightest = (0..n as usize).min_by_key(|&s| load[s]).unwrap_or(0);
        load[lightest] = load[lightest].saturating_add(cost(modes[i]));
        mine[i] = lightest as u64 == k - 1;
    }
    modes
        .into_iter()
        .zip(mine)
        .filter_map(|(m, keep)| keep.then_some(m))
        .collect()
}

/// `"k/n"` with 1 <= k <= n.
fn parse_shard(text: &str) -> Result<(u64, u64), Errors> {
    let bad = || {
        Errors::from(
            Diagnostic::error(
                errors::SHARD,
                format!("shard `{text}` is not `k/n` with 1 <= k <= n"),
            )
            .fix("for example `2/6`"),
        )
    };
    let (k, n) = text.split_once('/').ok_or_else(bad)?;
    let k = k.trim().parse::<u64>().map_err(|_| bad())?;
    let n = n.trim().parse::<u64>().map_err(|_| bad())?;
    if k == 0 || k > n {
        return Err(bad());
    }
    Ok((k, n))
}

/// The report minus the (possibly long) input lists, written so that a kill leaves a whole file.
fn write_progress(path: &str, out: &RunOutput) -> std::io::Result<()> {
    let mut v = serde_json::to_value(out).unwrap_or_default();
    for r in v["results"].as_array_mut().into_iter().flatten() {
        if let Some(o) = r.as_object_mut() {
            o.remove("input_events");
        }
    }
    let text = serde_json::to_string_pretty(&v).unwrap_or_default() + "\n";
    engine_host::write_replacing(Path::new(path), text.as_bytes(), None).map(|_| ())
}

fn reproduce(suite: &str, mode: &str, seed: u64, ticks: u64) -> String {
    let suite = if suite == DEFAULT_SUITE {
        String::new()
    } else {
        format!(" --suite {suite}")
    };
    format!(
        "cargo run --release -q -p engine-cli -- stability{suite} --mode {mode} --seed {seed} --ticks {ticks}"
    )
}

#[derive(Clone)]
struct Job {
    engine: crate::Engine,
    mode: Mode,
    root: PathBuf,
    scene_path: PathBuf,
    input_path: Option<PathBuf>,
    seed: u64,
    ticks: u64,
    budget_scale: f64,
    timing_enforced: bool,
    inject: Inject,
    /// Hard stop: a run still going at this time is abandoned and reported as cut.
    deadline: Option<Instant>,
}

impl Job {
    fn empty_result(&self) -> ModeResult {
        ModeResult {
            format: REPORT_FORMAT.into(),
            mode: self.mode.name.clone(),
            description: self.mode.description.clone(),
            kind: format!("{:?}", self.mode.kind).to_lowercase(),
            scene: self.mode.scene.clone(),
            seed: self.seed,
            ticks: self.ticks,
            tick_budget_ms: self.mode.tick_budget_ms,
            frame_budget_ms: self.mode.frame_budget_ms,
            ..Default::default()
        }
    }
}

/// Shared between the worker and the supervisor.
struct Progress {
    ticks: AtomicU64,
    cancel: AtomicBool,
}

/// Start of `ModeResult::skipped` for a run abandoned at the hard deadline.
const CUT: &str = "cut by the time limit";
/// Seconds between the start limit and the hard deadline.
const CUT_GRACE_S: f64 = 300.0;
/// Seconds the first tick may take before it counts as a hang, when that is more than the
/// mode's `hang_s` (decision 0745). The first tick holds scene load, renderer setup and the
/// first frame's pipeline builds, which a software GPU on Windows (WARP with FXC) takes many
/// times longer to do than lavapipe; a tick after it that stalls is still caught at `hang_s`.
const START_S: f64 = 120.0;

/// Runs a job on its own thread and watches it: a panic becomes a `panic` failure with its
/// backtrace, no progress for `hang_s` becomes a `hang` failure (the thread is left behind;
/// the CLI exits after reporting, so nothing outlives the process).
fn supervise(job: Job) -> ModeResult {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = format!(
        "{THREAD_PREFIX}{}-{}-{}",
        job.mode.name,
        job.seed,
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let progress = Arc::new(Progress {
        ticks: AtomicU64::new(0),
        cancel: AtomicBool::new(false),
    });
    let partial = Arc::new(Mutex::new(job.empty_result()));
    let (tx, rx) = mpsc::channel();
    let hang = Duration::from_secs_f64(job.mode.hang_s.unwrap_or(20.0));
    let start = hang.max(Duration::from_secs_f64(START_S));
    let worker = {
        // The worker thread owns its copy of the job (a few strings and numbers).
        let (job, progress, partial) = (job.clone(), Arc::clone(&progress), Arc::clone(&partial));
        std::thread::Builder::new()
            .name(name.clone())
            .stack_size(64 << 20)
            .spawn(move || {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    work(&job, &progress, &partial)
                }));
                let _ = tx.send(r.is_ok());
            })
    };
    let started = Instant::now();
    let mut finished = None;
    let mut cut = false;
    match worker {
        Err(e) => {
            let mut r = job.empty_result();
            r.failures.push(Failure {
                kind: failure::ERROR.into(),
                tick: None,
                message: format!("cannot start a worker thread: {e}"),
                backtrace: None,
            });
            return r;
        }
        Ok(handle) => {
            let mut last = (0, Instant::now());
            loop {
                match rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(ok) => {
                        let _ = handle.join();
                        finished = Some(ok);
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        let _ = handle.join();
                        finished = Some(false);
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if job.deadline.is_some_and(|d| Instant::now() >= d) {
                            cut = true;
                            progress.cancel.store(true, Ordering::Relaxed);
                            break;
                        }
                        let now = progress.ticks.load(Ordering::Relaxed);
                        let limit = if now == 0 { start } else { hang };
                        if now != last.0 {
                            last = (now, Instant::now());
                        } else if last.1.elapsed() >= limit {
                            progress.cancel.store(true, Ordering::Relaxed);
                            break;
                        }
                    }
                }
            }
        }
    }
    let mut result = partial.lock().unwrap_or_else(|e| e.into_inner()).clone();
    result.seconds = (started.elapsed().as_secs_f64() * 100.0).round() / 100.0;
    let at = progress.ticks.load(Ordering::Relaxed);
    if cut {
        // Not a failure: the run could not be judged. The caller lists it as not run.
        result.ticks_done = at;
        result.skipped = Some(format!("{CUT} at tick {at} of {}", job.ticks));
        return result;
    }
    match finished {
        Some(true) => {}
        Some(false) => {
            let (message, backtrace) = PANICS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&name)
                .unwrap_or_else(|| ("panic without a message".into(), String::new()));
            result.ticks_done = at;
            result.failures.push(Failure {
                kind: failure::PANIC.into(),
                tick: Some(at),
                message,
                backtrace: Some(backtrace).filter(|b| !b.is_empty()),
            });
        }
        None => {
            result.ticks_done = at;
            result.failures.push(Failure {
                kind: failure::HANG.into(),
                tick: Some(at),
                message: format!(
                    "no tick finished for {:.1} s (stuck in or after tick {at}); the worker thread was abandoned",
                    if at == 0 { start } else { hang }.as_secs_f64()
                ),
                backtrace: None,
            });
        }
    }
    result
}

/// What one pass over the scene produced.
struct Pass {
    hash: String,
    snapshot: Option<SimSnapshot>,
}

/// Counts `script_error` events as they arrive, so a long run whose event log drops old
/// events still sees an early error. A rollback rewinds the log; the ticks it plays again
/// are not counted twice.
#[derive(Default)]
struct ScriptErrors {
    /// Absolute log position read up to.
    read: u64,
    /// Highest tick read; events of it or earlier after a rewind are replays.
    last_tick: Option<u64>,
    replayed_through: Option<u64>,
    count: usize,
    first: Option<(u64, String)>,
    /// Events dropped from the log before they were read.
    missed: u64,
}

impl ScriptErrors {
    fn read(&mut self, log: &EventLog) {
        if log.end() < self.read {
            self.read = log.end();
            self.replayed_through = self.last_tick;
        }
        self.missed += log.dropped.saturating_sub(self.read);
        for e in log.since(self.read) {
            self.last_tick = Some(self.last_tick.map_or(e.tick, |t| t.max(e.tick)));
            if e.kind != "script_error" || self.replayed_through.is_some_and(|t| e.tick <= t) {
                continue;
            }
            self.count += 1;
            if self.first.is_none() {
                self.first = Some((e.tick, e.detail.to_string()));
            }
        }
        self.read = log.end();
    }

    /// Writes the count, and a failure unless the mode allows script errors.
    fn report(&self, allow: bool, r: &mut ModeResult) {
        r.script_errors = self.count;
        if allow {
            return;
        }
        if let Some((tick, detail)) = &self.first {
            r.failures.push(Failure {
                kind: failure::SCRIPT_ERROR.into(),
                tick: Some(*tick),
                message: format!("{} script error(s); first: {detail}", self.count),
                backtrace: None,
            });
        } else if self.missed > 0 {
            r.failures.push(Failure {
                kind: failure::SCRIPT_ERROR.into(),
                tick: None,
                message: format!(
                    "{} events left the event log before they were read: script errors are unknown",
                    self.missed
                ),
                backtrace: None,
            });
        }
    }
}

fn fail(r: &Mutex<ModeResult>, kind: &str, tick: Option<u64>, message: String) {
    r.lock()
        .unwrap_or_else(|e| e.into_inner())
        .failures
        .push(Failure {
            kind: kind.into(),
            tick,
            message,
            backtrace: None,
        });
}

fn entities(sim: &mut Sim) -> usize {
    sim.world.query::<&SceneId>().iter(&sim.world).count()
}

fn load(job: &Job) -> Result<Sim, Errors> {
    job.engine.load_file(&job.scene_path, &job.mode.scene, job.seed)
}

fn inputs_for(job: &Job, sim: &Sim) -> Result<Vec<InputEvent>, Errors> {
    let mut events = Vec::new();
    if let Some(p) = &job.input_path {
        events.extend(engine_input::load_events(
            p,
            job.mode.input.as_deref().unwrap_or(""),
        )?);
    }
    if job.mode.random_input
        && let Some(map) = sim.world.get_resource::<ActionMap>()
    {
        events.extend(random_events(map, job.seed, job.ticks));
    }
    if job.mode.random_text {
        events.extend(random_text(job.seed, job.ticks));
    }
    // Stable: events of one tick keep their order, which typed text depends on.
    events.sort_by_key(|e| e.tick);
    Ok(events)
}

fn require_gpu() -> bool {
    std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() == Ok("1")
}

/// The worker: the measured run, then the replay and snapshot checks.
fn work(job: &Job, progress: &Progress, out: &Mutex<ModeResult>) {
    let r = match job.mode.kind {
        Kind::Sim | Kind::Render => work_sim(job, progress, out),
        Kind::Agent => work_agent(job, progress, out),
    };
    if let Err(e) = r {
        fail(out, failure::ERROR, None, e.to_string());
    }
}

struct Meter {
    ticks: Vec<f64>,
    frames: Vec<f64>,
    warmup: u64,
    probe: (&'static str, MemoryProbe),
    start: Option<u64>,
    after_warmup: Option<u64>,
    /// Resident size after warm-up, kept for information when `probe` is another probe.
    resident_after_warmup: Option<u64>,
    peak: u64,
    leak: Vec<Vec<u8>>,
    /// Frames are drawn by a software rasterizer: frame times are not checked.
    software_gpu: bool,
    /// Memory at the end of the first run, read by [`Meter::stop`] (else when finishing).
    end: Option<Option<u64>>,
    /// Tick and frame times of the further timing runs (`Mode::timing_runs`).
    more: Vec<(Vec<f64>, Vec<f64>)>,
}

impl Meter {
    fn new(ticks: u64) -> Self {
        let probe = probe();
        let start = (probe.1)();
        Self {
            ticks: Vec::with_capacity(ticks as usize),
            frames: Vec::new(),
            warmup: (ticks / 5).max(1),
            probe,
            start,
            after_warmup: None,
            resident_after_warmup: None,
            peak: start.unwrap_or(0),
            leak: Vec::new(),
            software_gpu: false,
            end: None,
            more: Vec::new(),
        }
    }

    fn sample(&mut self, tick: u64, every: u64) {
        if !tick.is_multiple_of(every) && tick + 1 != self.warmup {
            return;
        }
        if let Some(b) = (self.probe.1)() {
            self.peak = self.peak.max(b);
            if tick + 1 >= self.warmup && self.after_warmup.is_none() {
                self.after_warmup = Some(b);
                self.resident_after_warmup = resident_bytes();
            }
        }
    }

    /// Reads the memory at the end of the first run, before further timing runs.
    fn stop(&mut self) {
        self.end = Some((self.probe.1)());
    }

    /// Writes timing and memory into the result and checks budgets and growth.
    fn finish(self, job: &Job, out: &Mutex<ModeResult>) {
        let skip = self.warmup.min(self.ticks.len() as u64 / 2) as usize;
        let mut ticks: Vec<&[f64]> = vec![&self.ticks];
        let mut frames: Vec<&[f64]> = vec![&self.frames];
        for (t, f) in &self.more {
            ticks.push(t);
            frames.push(f);
        }
        let (tick, frame, runs) = timing_of(&ticks, &frames, skip);
        let end = self.end.unwrap_or_else(|| (self.probe.1)());
        let mut r = out.lock().unwrap_or_else(|e| e.into_inner());
        let of = if runs.len() > 1 {
            format!(" (each tick's fastest of {} runs)", runs.len())
        } else {
            String::new()
        };
        if job.timing_enforced {
            let s = job.budget_scale;
            if let Some(b) = job.mode.tick_budget_ms
                && tick.p99_ms > b * s
            {
                r.failures.push(Failure {
                    kind: failure::BUDGET.into(),
                    tick: None,
                    message: format!("tick p99 {} ms{of} is over the budget {b} ms x {s}", tick.p99_ms),
                    backtrace: None,
                });
            }
            if let (Some(b), Some(f), false) = (job.mode.frame_budget_ms, &frame, self.software_gpu)
                && f.p99_ms > b * s
            {
                r.failures.push(Failure {
                    kind: failure::BUDGET.into(),
                    tick: None,
                    message: format!("frame p99 {} ms{of} is over the budget {b} ms x {s}", f.p99_ms),
                    backtrace: None,
                });
            }
        }
        if let (Some(start), Some(warm), Some(end)) = (self.start, self.after_warmup, end) {
            let limit = job.mode.memory_growth_mib.unwrap_or(32.0);
            let growth = mib(end.saturating_sub(warm));
            if growth > limit {
                r.failures.push(Failure {
                    kind: failure::MEMORY.into(),
                    tick: None,
                    message: format!(
                        "memory ({}) grew {growth} MiB after warm-up (limit {limit} MiB): {} -> {} MiB",
                        self.probe.0,
                        mib(warm),
                        mib(end)
                    ),
                    backtrace: None,
                });
            }
            r.memory = Some(Memory {
                probe: self.probe.0.into(),
                start_mib: mib(start),
                after_warmup_mib: mib(warm),
                end_mib: mib(end),
                peak_mib: mib(self.peak.max(end)),
                growth_mib: growth,
                limit_mib: limit,
                resident_growth_mib: match (self.probe.0, self.resident_after_warmup, resident_bytes()) {
                    ("resident", ..) => None,
                    (_, Some(w), Some(e)) => Some(mib(e.saturating_sub(w))),
                    _ => None,
                },
            });
        }
        r.frame_budget_checked = job.timing_enforced
            && job.mode.frame_budget_ms.is_some()
            && frame.is_some()
            && !self.software_gpu;
        r.first_frame_ms = self.frames.first().map(|f| (f * 1000.0).round() / 1000.0);
        r.tick = tick;
        r.frame = frame;
        r.timing_runs = runs;
        drop(self.leak);
    }
}

// The harness's own tests inject a panic on purpose, to prove a crashing mode is caught.
#[allow(clippy::panic)]
fn inject_tick(job: &Job, tick: u64, progress: &Progress, meter: &mut Meter) {
    if job.inject.panic_at == Some(tick) {
        panic!("injected panic at tick {tick} (stability harness test)");
    }
    if job.inject.hang_at == Some(tick) {
        while !progress.cancel.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("injected hang cancelled");
    }
    if let Some(ms) = job.inject.slow_ms {
        std::thread::sleep(Duration::from_secs_f64(ms / 1000.0));
    }
    if let Some(kib) = job.inject.leak_kib {
        meter.leak.push(vec![1u8; (kib * 1024) as usize]);
    }
}

/// Feeds the input events of `sim`'s current tick (a rollback mode's input, fed tick by tick).
fn feed_tick(sim: &mut Sim, by_tick: &BTreeMap<u64, Vec<engine_input::InputEvent>>) -> Result<(), Errors> {
    match by_tick.get(&sim.tick()) {
        Some(events) => engine_input::feed(&mut sim.world, events),
        None => Ok(()),
    }
}

/// Measured runs a job plays: `timing_runs` when time budgets are checked, else 1 (debug
/// timings mean nothing, so the further runs would only cost time).
fn timing_runs(job: &Job) -> u64 {
    if !job.timing_enforced {
        return 1;
    }
    u64::from(job.mode.timing_runs.unwrap_or(1).clamp(1, MAX_TIMING_RUNS))
}

/// One measured run of a `sim` or `render` mode.
struct Played {
    sim: Sim,
    meter: Meter,
    snapshot: Option<SimSnapshot>,
    script_errors: ScriptErrors,
    by_tick: BTreeMap<u64, Vec<InputEvent>>,
    /// Kept until the memory at the end is read.
    render: Option<engine_render::Offscreen>,
}

/// Plays the measured run from a fresh load. Run 0 (`run`) writes the input and the start
/// count into the result before it starts (a crash report needs them) and takes the
/// halfway snapshot; progress counts on from `run x ticks`.
fn play(
    job: &Job,
    progress: &Progress,
    gpu: Option<&engine_render::Gpu>,
    run: u64,
    out: &Mutex<ModeResult>,
) -> Result<Played, Errors> {
    let first = run == 0;
    let mut sim = load(job)?;
    let events = inputs_for(job, &sim)?;
    // A rollback mode feeds each tick's input just before the tick, as a rollback game does
    // (the queue of every future tick would be copied into every checkpoint otherwise).
    let mut by_tick: BTreeMap<u64, Vec<InputEvent>> = BTreeMap::new();
    if job.mode.rollback.is_some() {
        for e in &events {
            by_tick.entry(e.tick).or_default().push(e.clone());
        }
    } else if !events.is_empty() {
        engine_input::feed(&mut sim.world, &events)?;
    }
    if first {
        let start = entities(&mut sim);
        let mut r = out.lock().unwrap_or_else(|e| e.into_inner());
        r.entities_start = start;
        r.input_events = Some(events);
    }
    // The renderer, for render modes: a fresh one per run, as a fresh load would make.
    let mut render = None;
    if let Some(gpu) = gpu {
        let (w, h) = crate::observe::parse_size(job.mode.size.as_deref().unwrap_or("320x180"))?;
        let dir = job.scene_path.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut off = engine_render::Offscreen::new(gpu, w, h, 1, dir);
        // As the window loop does: late models decode off the frame (decision 0068).
        off.set_streaming(true);
        render = Some(off);
    }
    let views = job.mode.views.unwrap_or(1);
    let mut meter = Meter::new(job.ticks);
    if let Some(gpu) = gpu {
        meter.software_gpu = format!("{:?}", gpu.adapter.get_info().device_type) == "Cpu";
    }
    let sample_every = (job.ticks / 50).max(1);
    let half = job.ticks / 2;
    let offset = run * job.ticks;
    let mut snapshot = None;
    // Rollback snapshots, oldest first (one per tick, `depth` of them).
    // Checked when the suite is read; a mode built in code with other values does not roll back.
    let rollback = job
        .mode
        .rollback
        .filter(|r| r.every > 0 && (1..=60).contains(&r.depth));
    let mut ring: std::collections::VecDeque<engine_core::Checkpoint> = std::collections::VecDeque::new();
    let mut script_errors = ScriptErrors::default();
    for t in 0..job.ticks {
        let start = Instant::now();
        inject_tick(job, t, progress, &mut meter);
        if let Some(r) = rollback {
            if ring.len() as u64 == r.depth {
                ring.pop_front();
            }
            ring.push_back(sim.checkpoint());
            feed_tick(&mut sim, &by_tick)?;
        }
        sim.step();
        if let Some(r) = rollback
            && (t + 1) % r.every == 0
            && ring.len() as u64 == r.depth
            && let Some(back) = ring.front()
        {
            sim.rewind(back)?;
            for _ in 0..r.depth {
                feed_tick(&mut sim, &by_tick)?;
                sim.step();
            }
        }
        if let Some(log) = sim.world.get_resource::<EventLog>() {
            script_errors.read(log);
        }
        meter.ticks.push(start.elapsed().as_secs_f64() * 1000.0);
        if let (Some(gpu), Some(off)) = (gpu, render.as_mut()) {
            let frame = engine_render::extract(&sim.world);
            if views == 2 {
                // Both eyes of an emulated headset, 64 mm apart (decision 0025).
                off.render_eyes(gpu, &frame, None, 2, 0.064)?;
            } else {
                off.render(gpu, &frame, None)?;
            }
            meter.frames.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        if first && t + 1 == half && !job.mode.no_snapshot {
            snapshot = Some(sim.save_state());
        }
        meter.sample(t, sample_every);
        progress.ticks.store(offset + t + 1, Ordering::Relaxed);
    }
    Ok(Played {
        sim,
        meter,
        snapshot,
        script_errors,
        by_tick,
        render,
    })
}

fn work_sim(job: &Job, progress: &Progress, out: &Mutex<ModeResult>) -> Result<(), Errors> {
    let mut gpu = None;
    if job.mode.kind == Kind::Render {
        match engine_render::Gpu::headless() {
            Ok(g) => {
                out.lock().unwrap_or_else(|e| e.into_inner()).gpu = Some(g.describe());
                gpu = Some(g);
            }
            Err(e) if !require_gpu() => {
                out.lock().unwrap_or_else(|e| e.into_inner()).skipped = Some(format!(
                    "no GPU adapter ({e}); set SPROUTYARD_REQUIRE_GPU=1 to make this a failure"
                ));
                return Ok(());
            }
            Err(e) => return Err(e),
        }
    }
    let Played {
        mut sim,
        mut meter,
        snapshot,
        script_errors,
        by_tick,
        render,
    } = play(job, progress, gpu.as_ref(), 0, out)?;
    let main = Pass {
        hash: sim.state_hash(),
        snapshot,
    };
    {
        let mut r = out.lock().unwrap_or_else(|e| e.into_inner());
        r.ticks_done = job.ticks;
        r.state_hash = main.hash.clone();
        r.entities_end = entities(&mut sim);
        let log = sim.world.get_resource::<EventLog>();
        r.engine_events = log.map_or(0, |l| l.events.len());
        r.late_pipelines = render.as_ref().map(|off| off.late_pipelines());
        script_errors.report(job.mode.allow_script_errors, &mut r);
    }
    meter.stop();
    drop(render);
    drop(sim);
    let runs = timing_runs(job);
    let mut hashes = vec![main.hash.clone()];
    for run in 1..runs {
        let mut p = play(job, progress, gpu.as_ref(), run, out)?;
        hashes.push(p.sim.state_hash());
        meter.more.push((p.meter.ticks, p.meter.frames));
    }
    if let Some(message) = timing_runs_differ(&hashes) {
        fail(out, failure::TIMING_RUNS_DIFFER, None, message);
    }
    meter.finish(job, out);
    drop(gpu);

    if !job.mode.no_replay {
        let mut again = if job.inject.nondeterminism {
            // Same input, but the simulation's own RNG starts elsewhere.
            job.engine
                .load_file(&job.scene_path, &job.mode.scene, job.seed ^ 0xbad)?
        } else {
            load(job)?
        };
        let events = inputs_for(job, &again)?;
        if !events.is_empty() {
            engine_input::feed(&mut again.world, &events)?;
        }
        for t in 0..job.ticks {
            again.step();
            progress.ticks.store(runs * job.ticks + t + 1, Ordering::Relaxed);
        }
        let hash = again.state_hash();
        if hash != main.hash {
            fail(
                out,
                failure::NONDETERMINISM,
                None,
                format!(
                    "replay with the same scene, seed and input ended at {hash}, first run at {}",
                    main.hash
                ),
            );
        }
    }
    if let Some(snap) = main.snapshot {
        let mut resumed = load(job)?;
        resumed.restore(&snap)?;
        let from = resumed.tick();
        // A rollback mode fed input tick by tick, so the snapshot holds none of later ticks.
        let later: Vec<InputEvent> = by_tick
            .range(from..)
            .flat_map(|(_, e)| e.iter().cloned())
            .collect();
        if !later.is_empty() {
            engine_input::feed(&mut resumed.world, &later)?;
        }
        for t in from..job.ticks {
            resumed.step();
            progress
                .ticks
                .store((runs + 1) * job.ticks + t + 1, Ordering::Relaxed);
        }
        let hash = resumed.state_hash();
        if hash != main.hash {
            fail(
                out,
                failure::SNAPSHOT,
                Some(snap.tick),
                format!(
                    "restoring the snapshot of tick {} and running on ended at {hash}, uninterrupted run at {}",
                    snap.tick, main.hash
                ),
            );
        }
    }
    Ok(())
}

/// An agent session: the steps an AI takes while building a game, repeated with seeded choices.
/// Returns the final state hash.
fn agent_pass(
    job: &Job,
    progress: &Progress,
    offset: u64,
    meter: Option<&mut Meter>,
    out: &Mutex<ModeResult>,
) -> Result<String, Errors> {
    let mut agent = Agent::with_engine(&job.root, false, job.engine.clone());
    let started = agent.call(
        "session_start",
        json!({ "scene": job.mode.scene, "seed": job.seed }),
    )?;
    let session = started["session"].as_str().unwrap_or_default().to_string();
    let map = agent
        .sessions
        .get(&session)
        .and_then(|s| s.sim.world.get_resource::<ActionMap>().cloned());
    let events = match (&map, job.mode.random_input) {
        (Some(m), true) => random_events(m, job.seed, job.ticks),
        _ => Vec::new(),
    };
    if offset == 0 {
        out.lock().unwrap_or_else(|e| e.into_inner()).input_events = Some(events.clone());
    }
    let mut rng = engine_core::rng::SimRng::new(job.seed ^ 0xa6e7_0000_5e55_1011);
    let mut meter = meter;
    let mut created: Vec<u64> = Vec::new();
    let mut snapshotted = false;
    let mut no_gpu = false;
    let mut tick = 0;
    let mut script_errors = ScriptErrors::default();
    let sample_every = (job.ticks / 50).max(1);
    while tick < job.ticks {
        let n = (1 + rng.next_u64() % 8).min(job.ticks - tick);
        let batch: Vec<&InputEvent> = events
            .iter()
            .filter(|e| e.tick >= tick && e.tick < tick + n)
            .collect();
        let start = Instant::now();
        agent.call(
            "session_step",
            json!({ "session": session, "ticks": n, "events": batch }),
        )?;
        let ms = start.elapsed().as_secs_f64() * 1000.0 / n as f64;
        script_errors.read(crate::session::get_mut(&mut agent, &session)?.sim.events());
        for t in tick..tick + n {
            if let Some(m) = meter.as_deref_mut() {
                inject_tick(job, t, progress, m);
                m.ticks.push(ms);
                m.sample(t, sample_every);
            }
            progress.ticks.store(offset + t + 1, Ordering::Relaxed);
        }
        tick += n;
        if !job.mode.reload_assets.is_empty() {
            let r = agent.call(
                "assets_reload",
                json!({ "session": session, "paths": job.mode.reload_assets }),
            )?;
            if r["failed_count"] != 0 {
                return Err(Diagnostic::error(errors::SUITE, format!("assets_reload failed: {r}")).into());
            }
            // The session's kept renderer replaces its GPU copies too, where there is a GPU.
            if !no_gpu {
                let shot = agent.call(
                    "observe_screenshot",
                    json!({ "session": session, "size": "64x36", "msaa": 1,
                            "out": "target/stability/asset-reload.png" }),
                );
                match shot {
                    Ok(_) => {}
                    Err(e) if e.0.iter().any(|d| d.code == "render.no_adapter") && !require_gpu() => {
                        no_gpu = true;
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        match rng.next_u64() % 8 {
            0 => {
                agent.call(
                    "observe_query",
                    json!({ "session": session, "with": ["Transform"], "select": ["Transform"] }),
                )?;
            }
            1 => {
                agent.call("observe_stats", json!({ "session": session }))?;
            }
            2 => {
                let r = agent.call(
                    "entity_create",
                    json!({ "session": session, "name": format!("stability-{tick}"), "components": {} }),
                )?;
                created.extend(r["id"].as_u64());
            }
            3 => {
                if let Some(id) = created.pop() {
                    agent.call("entity_delete", json!({ "session": session, "id": id }))?;
                }
            }
            4 if !snapshotted => {
                agent.call(
                    "session_snapshot",
                    json!({ "session": session, "name": "stability" }),
                )?;
                snapshotted = true;
            }
            5 => {
                agent.call("observe_events", json!({ "session": session }))?;
            }
            _ => {}
        }
    }
    let end = agent.call("session_step", json!({ "session": session, "ticks": 0 }))?;
    if offset == 0 {
        let s = crate::session::get_mut(&mut agent, &session)?;
        let ents = entities(&mut s.sim);
        let mut r = out.lock().unwrap_or_else(|e| e.into_inner());
        r.entities_end = ents;
        r.engine_events = s.sim.events().events.len();
        r.ticks_done = job.ticks;
        script_errors.report(job.mode.allow_script_errors, &mut r);
    }
    if snapshotted {
        // Restoring must work after a long run too.
        agent.call(
            "session_restore",
            json!({ "session": session, "snapshot": "stability" }),
        )?;
    }
    agent.call("session_stop", json!({ "session": session }))?;
    Ok(end["state_hash"].as_str().unwrap_or_default().to_string())
}

fn work_agent(job: &Job, progress: &Progress, out: &Mutex<ModeResult>) -> Result<(), Errors> {
    let mut meter = Meter::new(job.ticks);
    let hash = agent_pass(job, progress, 0, Some(&mut meter), out)?;
    out.lock().unwrap_or_else(|e| e.into_inner()).state_hash = hash.clone();
    meter.stop();
    let runs = timing_runs(job);
    let mut hashes = vec![hash.clone()];
    for run in 1..runs {
        let mut more = Meter::new(job.ticks);
        hashes.push(agent_pass(job, progress, run * job.ticks, Some(&mut more), out)?);
        meter.more.push((more.ticks, more.frames));
    }
    if let Some(message) = timing_runs_differ(&hashes) {
        fail(out, failure::TIMING_RUNS_DIFFER, None, message);
    }
    meter.finish(job, out);
    if !job.mode.no_replay {
        let again = agent_pass(job, progress, runs * job.ticks, None, out)?;
        if again != hash {
            fail(
                out,
                failure::NONDETERMINISM,
                None,
                format!("the same agent session replayed ended at {again}, first at {hash}"),
            );
        }
    }
    Ok(())
}

/// Every `*.scene.json` under `dir` (relative paths, `/` separators, sorted), skipping build
/// output and hidden folders. Used by the rule that every scene has a stability mode.
pub fn scene_files(root: &Path, dirs: &[&str]) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name == "target" {
                continue;
            }
            if p.is_dir() {
                walk(root, &p, out);
            } else if name.ends_with(".scene.json")
                && let Ok(rel) = p.strip_prefix(root)
            {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = Vec::new();
    for d in dirs {
        walk(root, &root.join(d), &mut out);
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_early_script_error_is_seen_after_the_log_dropped_it() {
        let mut log = EventLog::default();
        let mut seen = ScriptErrors::default();
        log.push(1, "script_error", None, None, json!("boom"));
        seen.read(&log);
        for t in 2..(EventLog::KEEP as u64 + 100) {
            log.push(t, "sound", None, None, Value::Null);
            seen.read(&log);
        }
        assert_eq!(log.events.iter().filter(|e| e.kind == "script_error").count(), 0);
        let mut r = ModeResult::default();
        seen.report(false, &mut r);
        assert_eq!(r.script_errors, 1);
        assert_eq!(r.failures.len(), 1);
        assert_eq!(r.failures[0].tick, Some(1));
    }

    #[test]
    fn ticks_played_again_after_a_rewind_are_not_counted_twice() {
        let mut log = EventLog::default();
        let mut seen = ScriptErrors::default();
        log.push(1, "script_error", None, None, Value::Null);
        log.push(2, "script_error", None, None, Value::Null);
        seen.read(&log);
        log.rewind(2);
        log.push(2, "script_error", None, None, Value::Null);
        log.push(3, "script_error", None, None, Value::Null);
        seen.read(&log);
        assert_eq!(seen.count, 3);
    }

    /// 100 ticks of 1 ms with two slow ticks (90, 91) in every run and a stall in each run
    /// at a tick of its own.
    fn fake_run(slow: f64, stall_at: usize, stall: f64) -> Vec<f64> {
        let mut v = vec![1.0; 100];
        v[90] = slow;
        v[91] = slow;
        v[stall_at] = stall;
        v
    }

    #[test]
    fn the_judged_p99_is_of_each_ticks_fastest_time_and_each_run_keeps_its_own() {
        let a = fake_run(5.0, 50, 9.0);
        let b = fake_run(6.0, 70, 8.0);
        assert_eq!(fastest_per_tick(&[&a, &b])[50], 1.0);
        assert_eq!(fastest_per_tick(&[&a, &b])[90], 5.0);
        let (tick, frame, runs) = timing_of(&[&a, &b], &[&[], &[]], 0);
        // The slowness both runs share is judged; each run's lone stall is not.
        assert_eq!((tick.count, tick.p99_ms, tick.max_ms), (100, 5.0, 5.0));
        assert!(frame.is_none());
        let own: Vec<(f64, f64)> = runs.iter().map(|r| (r.tick_p99_ms, r.tick_max_ms)).collect();
        assert_eq!(own, [(5.0, 9.0), (6.0, 8.0)], "the stalls stay visible per run");
        assert!(runs.iter().all(|r| r.frame_p99_ms.is_none()));
        // Frames are taken the same way, after the same warm-up.
        let (tick, frame, runs) = timing_of(&[&a, &b], &[&b, &a], 10);
        assert_eq!(tick.count, 90);
        assert_eq!(frame.map(|f| f.p99_ms), Some(5.0));
        assert_eq!(runs[0].frame_max_ms, Some(8.0));
    }

    #[test]
    fn one_timing_run_gives_that_runs_own_percentiles_as_before() {
        let a = fake_run(5.0, 50, 9.0);
        let frames: Vec<f64> = a.iter().map(|t| t + 2.0).collect();
        let (tick, frame, runs) = timing_of(&[&a], &[&frames], 20);
        let before = Percentiles::of(&a[20..]);
        let before_frame = Percentiles::of(&frames[20..]);
        assert_eq!(
            serde_json::to_value(&tick).ok(),
            serde_json::to_value(&before).ok()
        );
        assert_eq!(
            serde_json::to_value(&frame).ok(),
            serde_json::to_value(Some(before_frame)).ok()
        );
        assert!(runs.is_empty(), "one run lists no runs");
        let (_, frame, _) = timing_of(&[&a], &[&[]], 20);
        assert!(frame.is_none(), "no renderer, no frame times");
    }

    #[test]
    fn timing_runs_that_end_at_different_hashes_are_a_failure() {
        let same = vec!["aa".to_string(); 3];
        assert_eq!(timing_runs_differ(&same), None);
        assert_eq!(timing_runs_differ(&same[..1]), None);
        let differ = ["aa".to_string(), "aa".to_string(), "bb".to_string()];
        let message = timing_runs_differ(&differ).unwrap_or_default();
        assert!(
            message.starts_with("timing run 3 of 3 ended at bb, run 1 at aa"),
            "{message}"
        );
    }

    #[test]
    fn the_cost_estimate_counts_every_timing_run() {
        let mut mode: Mode = serde_json::from_value(json!({ "name": "m", "kind": "sim",
            "scene": "s.scene.json", "fast_ticks": 10, "long_ticks": 10 }))
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(run_cost(&mode, Length::Fast, None), 10);
        mode.timing_runs = Some(3);
        assert_eq!(run_cost(&mode, Length::Fast, None), 30);
    }
}
