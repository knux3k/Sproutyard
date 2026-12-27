//! Crash folders that replay (decision 0612, package SHP-2).
//!
//! While a packaged game runs, [`CrashKeeper`] keeps a rolling snapshot (written off the tick
//! by the save crate's writer) and every input the window queued since it, plus the last log
//! lines. When the game panics or stops on a fatal error, [`CrashReporter::write`] turns them
//! into a folder; `crash_replay` (and `sproutyard replay <folder>`) loads the snapshot, feeds
//! the inputs headless and returns the tick and the error that came back.
//!
//! A report on demand (decision 0578) is the same folder with `kind` `report`, taken while
//! the game runs ([`CrashKeeper::report`], `report_capture` for a live session): it adds the
//! state hash of the tick it was taken at, and `crash_replay` checks that hash came back.
//!
//! Ownership: the keeper owns the save writer and its thread; the parts a crash needs after
//! the window run unwound (inputs, log, build facts) sit in one `Arc<Mutex<Shared>>` that the
//! keeper and its [`CrashReporter`] both hold, so the reporter outlives the keeper's drop.

use crate::bad_input as bad;
use crate::engine::Engine;
use crate::{Agent, Op, codes, op};
use engine_core::module::EventLog;
use engine_core::{Diagnostic, Errors, Sim};
use engine_input::{EventsFile, InputEvent};
use engine_save::{Pending, SaveInfo, SaveStore, SaveWriter};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Format tag of `crash.json`.
pub const FORMAT: &str = "marionette.crash";
/// The snapshot's slot name, in the rolling folder and in every crash folder.
pub const SNAPSHOT: &str = "snapshot";
/// Crash folders kept; older ones are removed when a new one is written. Report folders
/// (`report-*`) are kept apart, the newest [`KEEP`] of them too.
pub const KEEP: usize = 5;
/// Kind of a folder written on demand (decision 0578).
pub const REPORT: &str = "report";
/// Longest settings file copied into a folder; a longer one is left out.
pub const SETTINGS_MAX: u64 = 64 * 1024;
/// Longest note kept in a report.
pub const NOTE_MAX: usize = 200;
/// Recorded input changes kept since the snapshot; past this the folder cannot replay.
pub const INPUTS_MAX: usize = 50_000;
/// Log lines kept in memory for the folder.
pub const LOG_LINES: usize = 200;
/// Ticks between rolling snapshots (10 s at 60 Hz).
pub const EVERY_TICKS: u64 = 600;
/// Ticks `crash_replay` runs past the last tick the game reached, by default.
pub const REPLAY_MARGIN: u64 = 64;
/// Longest error text kept.
const ERROR_MAX: usize = 1000;

/// What a crash folder says about the build and the machine. No names, no paths.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, JsonSchema)]
pub struct CrashInfo {
    pub engine_version: String,
    /// The game's name (its data folder) and version from `game.package.json`.
    pub game: String,
    pub game_version: Option<u64>,
    /// SHA-256 of `game.package.json`, which lists every file's own hash.
    pub content_hash: String,
    /// `<os>-<arch>`.
    pub platform: String,
    /// GPU name and backend, once the window has a device.
    pub gpu: String,
    /// Entry scene, relative to the game folder.
    pub scene: String,
    pub seed: u64,
    /// Names (never paths) of the folders laid over the game folder, bottom first
    /// (decision 0563): the pack set.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub packs: Vec<String>,
}

impl CrashInfo {
    /// Facts known before the window opens; `content` is the package manifest's bytes.
    pub fn new(game: &str, game_version: Option<u64>, content: &[u8], scene: &str, seed: u64) -> Self {
        Self {
            engine_version: env!("CARGO_PKG_VERSION").into(),
            game: game.into(),
            game_version,
            content_hash: sha256_hex(content),
            platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            gpu: String::new(),
            scene: scene.into(),
            seed,
            packs: Vec::new(),
        }
    }

    /// Records the pack set of `game_dir`: the names of the folders laid over it.
    pub fn set_packs(&mut self, game_dir: &Path) {
        // The first root is the game folder itself.
        self.packs = engine_host::files::roots(game_dir)
            .iter()
            .skip(1)
            .map(|r| {
                r.file_name()
                    .map(|n| engine_host::scrub(&n.to_string_lossy()))
                    .unwrap_or_default()
            })
            .collect();
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// `crash.json`.
#[derive(Serialize, Deserialize, Debug, Clone, JsonSchema)]
pub struct CrashFile {
    pub format: String,
    pub version: u32,
    /// `panic` or `error` (a fatal error the window run returned).
    pub kind: String,
    pub error: String,
    /// Source place of a panic (`file:line:column`), scrubbed.
    pub location: Option<String>,
    /// The last tick the game had finished before it stopped. A panic happened in a tick
    /// after it, which `crash_replay` finds.
    pub last_tick: u64,
    /// Tick of `snapshot.msave`, when there is one.
    pub snapshot_tick: Option<u64>,
    pub inputs: usize,
    /// More input changes than [`INPUTS_MAX`] came after the snapshot: no exact replay.
    pub inputs_lost: bool,
    pub info: CrashInfo,
    /// A report's `state_hash` after `last_tick`: what `crash_replay` must reach.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_hash: Option<String>,
    /// Settings files copied into the folder (`settings.json`, `input-bindings.json`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<String>,
}

/// The parts shared with the reporter.
struct Shared {
    info: CrashInfo,
    /// The player's settings files, copied into each folder when present.
    settings: Vec<PathBuf>,
    log: Option<engine_host::RollingLog>,
    lines: VecDeque<String>,
    /// Input changes from `from_tick` on.
    inputs: VecDeque<InputEvent>,
    inputs_lost: bool,
    last_tick: u64,
}

impl Shared {
    fn line(&mut self, text: &str) {
        let text = engine_host::scrub(text);
        if let Some(log) = self.log.as_mut() {
            // A failed write is retried on the next line; the game goes on.
            let _ = log.line(&text);
        }
        if self.lines.len() >= LOG_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(text);
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    // A panic while the lock was held leaves plain data that is still whole; keep using it.
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps what a crash folder needs while a game runs. Call [`CrashKeeper::input`] for every
/// input the window queues and [`CrashKeeper::after_ticks`] once per frame, after the
/// simulation caught up.
pub struct CrashKeeper {
    shared: Arc<Mutex<Shared>>,
    writer: SaveWriter,
    dir: PathBuf,
    every: u64,
    /// Tick at which the next snapshot is taken.
    next_at: u64,
    /// Engine events already looked at (absolute position in the event log).
    seen_events: u64,
    /// Window problems already logged.
    logged_problems: usize,
    /// Tick of the newest finished snapshot.
    snapshot_tick: Option<u64>,
}

impl CrashKeeper {
    /// A keeper writing under `dir` (the game's `crashes` folder) and logging to `log_dir`.
    pub fn new(engine: &Engine, dir: &Path, log_dir: &Path, info: CrashInfo) -> Result<Self, Errors> {
        let store = SaveStore::open(dir.join("rolling"))?;
        let registry = Arc::new(engine_core::module::registry_with(&engine.modules()));
        let writer = SaveWriter::new(store, registry)?;
        let log =
            engine_host::RollingLog::open(log_dir, "sproutyard", engine_host::RollingLog::MAX_BYTES).ok();
        let start = format!(
            "start: engine {}, game {} version {}, content {}, {}",
            info.engine_version,
            info.game,
            info.game_version.map_or_else(|| "-".into(), |v| v.to_string()),
            &info.content_hash[..info.content_hash.len().min(16)],
            info.platform
        );
        let mut shared = Shared {
            info,
            settings: Vec::new(),
            log,
            lines: VecDeque::new(),
            inputs: VecDeque::new(),
            inputs_lost: false,
            last_tick: 0,
        };
        shared.line(&start);
        Ok(Self {
            shared: Arc::new(Mutex::new(shared)),
            writer,
            dir: dir.to_path_buf(),
            every: EVERY_TICKS,
            next_at: 0,
            seen_events: 0,
            logged_problems: 0,
            snapshot_tick: None,
        })
    }

    /// Ticks between snapshots (tests use small numbers).
    pub fn set_every(&mut self, ticks: u64) {
        self.every = ticks.max(1);
    }

    /// The handle that writes a folder after the run stopped.
    pub fn reporter(&self) -> CrashReporter {
        CrashReporter {
            shared: Arc::clone(&self.shared),
            dir: self.dir.clone(), // the reporter outlives the keeper
        }
    }

    /// The player's settings files to copy into every folder (at most [`SETTINGS_MAX`]
    /// bytes each, scrubbed); a file that is missing then is left out.
    pub fn set_settings_files(&mut self, files: &[PathBuf]) {
        lock(&self.shared).settings = files.to_vec(); // a few short paths, kept for the folders
    }

    /// Records the pack set (see [`CrashInfo::set_packs`]).
    pub fn set_packs(&mut self, game_dir: &Path) {
        lock(&self.shared).info.set_packs(game_dir);
    }

    /// Records the GPU the window opened.
    pub fn set_gpu(&mut self, gpu: &str) {
        let mut s = lock(&self.shared);
        s.info.gpu = engine_host::scrub(gpu);
        s.line(&format!("gpu: {gpu}"));
    }

    /// A line in the log and the folder.
    pub fn log(&mut self, text: &str) {
        lock(&self.shared).line(text);
    }

    /// An input the window queued for `tick`, exactly as it went to the simulation (a device
    /// input, or an action set directly). Call it beside every `queue_live`.
    pub fn input(&mut self, tick: u64, name: &str, direct: bool, value: f32) {
        self.event(InputEvent {
            tick,
            input: (!direct).then(|| name.to_string()),
            action: direct.then(|| name.to_string()),
            value,
            ..InputEvent::default()
        });
    }

    /// Any queued input event as it went to the simulation, such as typed text (decision 0513).
    pub fn event(&mut self, event: InputEvent) {
        let mut s = lock(&self.shared);
        if s.inputs.len() >= INPUTS_MAX {
            s.inputs.pop_front();
            s.inputs_lost = true;
        }
        s.inputs.push_back(event);
    }

    /// Once per frame: log new problems and error events, take a
    /// snapshot when one is due, and collect finished snapshot writes.
    pub fn after_ticks(&mut self, sim: &mut Sim, problems: &[String]) {
        let tick = sim.tick();
        let mut s = lock(&self.shared);
        if tick < s.last_tick {
            // A save was loaded: what came before is another timeline.
            s.inputs.clear();
            s.inputs_lost = false;
            let line = format!("tick went back from {} to {tick}: new snapshot", s.last_tick);
            s.line(&line);
            self.snapshot_tick = None;
            self.next_at = tick;
        }
        s.last_tick = tick;
        for p in problems.iter().skip(self.logged_problems) {
            s.line(&format!("problem: {p}"));
        }
        self.logged_problems = self.logged_problems.max(problems.len());
        let log = sim.events();
        let mut errors = Vec::new();
        for e in log.since(self.seen_events) {
            if e.kind.ends_with("_error") || e.kind.ends_with("_failed") {
                errors.push(format!("event {} at tick {}: {}", e.kind, e.tick, e.detail));
            }
        }
        self.seen_events = log.end();
        for line in errors.iter().take(20) {
            s.line(line);
        }
        drop(s);
        for r in self.writer.take_results() {
            match &r.error {
                None => self.finished(r.tick),
                Some(e) => self.log(&format!("snapshot not written: {e}")),
            }
        }
        if tick >= self.next_at {
            self.next_at = tick + self.every;
            let info = SaveInfo {
                label: "crash snapshot".into(),
                meta: serde_json::Value::Null,
            };
            if let Err(e) = self.writer.submit(SNAPSHOT, Pending::capture(sim, info)) {
                self.log(&format!("snapshot not queued: {e}"));
            }
        }
    }

    /// A snapshot of `tick` is on disk: inputs before it are no longer needed.
    fn finished(&mut self, tick: u64) {
        self.snapshot_tick = Some(tick);
        let mut s = lock(&self.shared);
        while s.inputs.front().is_some_and(|e| e.tick < tick) {
            s.inputs.pop_front();
        }
        // Inputs lost before this snapshot do not matter any more.
        if s.inputs.len() < INPUTS_MAX {
            s.inputs_lost = false;
        }
    }

    /// Writes a report folder now (decision 0578): the newest rolling snapshot, the inputs
    /// since, and the state hash of `sim`'s tick, which `crash_replay` must reach. Waits for a
    /// snapshot being written, so the folder has the newest one. Call it after the frame's
    /// ticks, after [`CrashKeeper::after_ticks`].
    pub fn report(&mut self, sim: &mut Sim, note: &str) -> std::io::Result<PathBuf> {
        self.flush();
        let tick = sim.tick();
        lock(&self.shared).last_tick = tick;
        let hash = sim.state_hash();
        self.reporter().write_folder(REPORT, note, None, Some(hash))
    }

    /// Waits for a snapshot being written (tests; dropping the keeper does the same).
    pub fn flush(&mut self) {
        self.writer.flush();
        for r in self.writer.take_results() {
            if r.error.is_none() {
                self.finished(r.tick);
            }
        }
    }
}

/// Writes crash folders from what a [`CrashKeeper`] kept, after the run stopped.
#[derive(Clone)]
pub struct CrashReporter {
    shared: Arc<Mutex<Shared>>,
    dir: PathBuf,
}

impl CrashReporter {
    /// A line in the log (the end of a run).
    pub fn log(&self, text: &str) {
        lock(&self.shared).line(text);
    }

    /// Writes `crashes/crash-<time>-<n>/` and keeps the newest [`KEEP`]. `kind` is `panic`
    /// or `error`. Returns the folder.
    pub fn write(&self, kind: &str, error: &str, location: Option<&str>) -> std::io::Result<PathBuf> {
        self.write_folder(kind, error, location, None)
    }

    fn write_folder(
        &self,
        kind: &str,
        error: &str,
        location: Option<&str>,
        state_hash: Option<String>,
    ) -> std::io::Result<PathBuf> {
        let prefix = if kind == REPORT { "report-" } else { "crash-" };
        let folder = new_folder(&self.dir, prefix)?;
        let rolling = self.dir.join("rolling");
        // The newest whole snapshot (its backup when the newest is damaged).
        let snapshot_tick = SaveStore::open(&rolling)
            .and_then(|s| s.read(SNAPSHOT))
            .ok()
            .and_then(|(file, _)| {
                let out = folder.join(format!("{SNAPSHOT}.{}", engine_save::store::EXT));
                let bytes = file.to_bytes().ok()?;
                std::fs::write(out, bytes).ok()?;
                Some(file.header.tick)
            });
        let mut s = lock(&self.shared);
        let mut error = engine_host::scrub(error);
        cut(&mut error, if kind == REPORT { NOTE_MAX } else { ERROR_MAX });
        s.line(&format!("{kind}: {error}"));
        let events: Vec<InputEvent> = s
            .inputs
            .iter()
            .filter(|e| snapshot_tick.is_some_and(|t| e.tick >= t))
            .cloned() // the shared buffer stays for a later folder
            .collect();
        let file = CrashFile {
            format: FORMAT.into(),
            version: 1,
            kind: kind.into(),
            error,
            location: location.map(engine_host::scrub),
            last_tick: s.last_tick,
            snapshot_tick,
            inputs: events.len(),
            inputs_lost: s.inputs_lost,
            info: s.info.clone(), // the folder gets its own copy
            state_hash,
            settings: copy_settings(&s.settings, &folder),
        };
        std::fs::write(folder.join("inputs.json"), EventsFile::new(events).to_text())?;
        let log: Vec<&str> = s.lines.iter().map(String::as_str).collect();
        std::fs::write(folder.join("log.txt"), log.join("\n") + "\n")?;
        let text = serde_json::to_string_pretty(&file).unwrap_or_default() + "\n";
        std::fs::write(folder.join("crash.json"), text)?;
        let name = folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        s.line(&format!("{kind} folder written: crashes/{name}"));
        drop(s);
        engine_host::keep_newest(&self.dir, prefix, KEEP);
        Ok(folder)
    }
}

/// Copies each settings file that exists and is small enough into `folder`, scrubbed, and
/// returns the names written.
fn copy_settings(files: &[PathBuf], folder: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for f in files {
        let Some(name) = f.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if out.contains(&name) || std::fs::metadata(f).map_or(true, |m| m.len() > SETTINGS_MAX) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(f) else {
            continue;
        };
        if std::fs::write(folder.join(&name), engine_host::scrub(&text)).is_ok() {
            out.push(name);
        }
    }
    out
}

fn cut(text: &mut String, max: usize) {
    if text.len() > max {
        let mut at = max;
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        text.truncate(at);
        text.push_str("...");
    }
}

/// `<prefix><unix seconds, 12 digits>-<n>`: names sort by age.
fn new_folder(dir: &Path, prefix: &str) -> std::io::Result<PathBuf> {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    for n in 0..10_000u32 {
        let path = dir.join(format!("{prefix}{secs:012}-{n:04}"));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir_all(dir)?;
                std::fs::create_dir(&path)?;
                return Ok(path);
            }
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("too many report folders in one second"))
}

// ---------------------------------------------------------------------------------------------
// Panics: the hook notes the newest panic; the folder is written after the unwind.

/// A panic's message and source place.
#[derive(Debug, Clone, PartialEq)]
pub struct PanicNote {
    pub message: String,
    pub location: Option<String>,
}

thread_local! {
    /// Per thread: the simulation steps on one thread (single-threaded schedule), and a
    /// panic on a helper thread that reaches it panics again there.
    static LAST_PANIC: std::cell::RefCell<Option<PanicNote>> = const { std::cell::RefCell::new(None) };
}

/// Installs (once) a panic hook that notes each panic for [`take_panic`] on its thread, then runs the hook
/// that was there before (which prints it).
pub fn catch_panics() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // A panic in an init on a world's build thread is noted there; the note comes back
        // to the thread that takes the build's result (decision 0909).
        engine_core::build::add_thread_carrier(engine_core::build::ThreadCarrier {
            name: "crash notes",
            into_build: || None,
            out_of_build: || {
                let note = take_panic()?;
                Some(Box::new(move || note_panic(note)))
            },
        });
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let note = PanicNote {
                message: payload_text(info.payload()),
                location: info
                    .location()
                    .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())),
            };
            LAST_PANIC.with(|last| {
                if let Ok(mut last) = last.try_borrow_mut() {
                    *last = Some(note);
                }
            });
            previous(info);
        }));
    });
}

/// Notes `note` as this thread's newest panic (one carried from another thread).
fn note_panic(note: PanicNote) {
    LAST_PANIC.with(|last| {
        if let Ok(mut last) = last.try_borrow_mut() {
            *last = Some(note);
        }
    });
}

/// The newest panic on this thread noted since the last call.
pub fn take_panic() -> Option<PanicNote> {
    LAST_PANIC.with(|last| last.try_borrow_mut().ok().and_then(|mut l| l.take()))
}

/// The text of a panic payload.
pub fn payload_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "non-text panic payload".into())
}

// ---------------------------------------------------------------------------------------------
// crash_replay

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "crash_replay",
            "Replay a crash or report folder a packaged game wrote: load its snapshot, feed its inputs headless and return whether the same error (a report: its state hash) came back, the tick, the error and the last engine events.",
            false,
            replay,
        ),
        op(
            "report_capture",
            "Write a problem report of a live session (a crash folder with the state hash now) under `reports/`, newest 5 kept; `crash_replay` replays it.",
            true,
            capture,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplayInput {
    /// The crash folder (with `crash.json`), relative to the project root or absolute.
    pub folder: String,
    /// Entry scene to load before the snapshot (default: the folder's, relative to the
    /// project root, which should be the game folder).
    pub scene: Option<String>,
    /// Most ticks to run from the snapshot (default: up to 64 past the last tick reached; a
    /// report: its tick).
    pub ticks: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
pub struct ReplayOutput {
    /// The same error came back (a report: its state hash).
    pub reproduced: bool,
    /// Tick being stepped when the replay panicked, or the tick it stopped at.
    pub tick: u64,
    /// The replay's panic, if any.
    pub error: Option<String>,
    pub location: Option<String>,
    /// What the folder says happened.
    pub expected: Expected,
    pub snapshot_tick: u64,
    pub inputs: usize,
    /// The last engine events before it stopped (kind and tick).
    pub events: Vec<String>,
    /// Hash at the end when nothing panicked.
    pub state_hash: Option<String>,
    /// Why the result may not mean much (another build, lost inputs, not a panic).
    pub notes: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct Expected {
    pub kind: String,
    pub error: String,
    pub last_tick: u64,
    pub engine_version: String,
    pub content_hash: String,
    pub platform: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_hash: Option<String>,
}

/// Reads `crash.json` of a folder.
pub fn read_folder(folder: &Path) -> Result<CrashFile, Errors> {
    let path = folder.join("crash.json");
    let text = std::fs::read_to_string(&path).map_err(|e| {
        Errors::from(
            Diagnostic::error(codes::NOT_FOUND, format!("cannot read {}: {e}", path.display()))
                .fix("name a folder under the game's `crashes` folder"),
        )
    })?;
    let file: CrashFile = serde_json::from_str(&text).map_err(|e| {
        bad(
            format!("crash.json: {e}"),
            "the file must be one a packaged game wrote",
        )
    })?;
    if file.format != FORMAT || file.version != 1 {
        return Err(bad(
            "crash.json is not a version 1 crash file",
            "the file must be one a packaged game wrote",
        ));
    }
    Ok(file)
}

fn replay(agent: &mut Agent, input: ReplayInput) -> Result<ReplayOutput, Errors> {
    let folder = agent.resolve(&input.folder)?;
    let file = read_folder(&folder)?;
    let scene = input.scene.as_deref().unwrap_or(&file.info.scene);
    let mut sim = agent.load_sim(scene, file.info.seed)?;
    let store = SaveStore::open(&folder)?;
    let (save, _) = store.read(SNAPSHOT).map_err(|e| {
        Errors::from(
            Diagnostic::error(codes::NOT_FOUND, format!("the folder has no snapshot: {e}"))
                .fix("the game crashed before its first snapshot was written; it cannot replay"),
        )
    })?;
    engine_save::restore(&mut sim, save)?;
    let start = sim.tick();
    let events = engine_input::load_events(&folder.join("inputs.json"), "inputs.json")?;
    let events: Vec<InputEvent> = events.into_iter().filter(|e| e.tick >= start).collect();
    let inputs = events.len();
    // Feeding even an empty list adds input state to the world and so changes its hash: a
    // folder without inputs (a report from a session that had none) is restored as it is.
    if !events.is_empty() {
        engine_input::feed(&mut sim.world, &events)?;
    }
    let report = file.kind == REPORT;
    let end = match input.ticks {
        Some(n) => start.saturating_add(n),
        None if report => file.last_tick.max(start),
        None => file.last_tick.max(start).saturating_add(REPLAY_MARGIN),
    };
    let mut notes = Vec::new();
    if file.info.engine_version != env!("CARGO_PKG_VERSION") {
        notes.push(format!(
            "written by engine {}, replayed by {}",
            file.info.engine_version,
            env!("CARGO_PKG_VERSION")
        ));
    }
    if file.inputs_lost {
        notes.push("inputs were lost after the snapshot: the replay is not exact".into());
    }
    if file.kind != "panic" && !report {
        notes.push("not a panic: the simulation may not be what failed".into());
    }
    catch_panics();
    let mut panicked = None;
    let mut tick = sim.tick();
    while sim.tick() < end {
        tick = sim.tick();
        let _ = take_panic();
        let stepped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sim.step()));
        if let Err(payload) = stepped {
            let place = take_panic().and_then(|n| n.location);
            panicked = Some((payload_text(&*payload), place));
            break;
        }
        tick = sim.tick();
    }
    // After a panic a system may have left the log out of the world: read it if it is there.
    let last: Vec<String> = sim
        .world
        .get_resource::<EventLog>()
        .map(|log| {
            let skip = log.events.len().saturating_sub(10);
            log.events
                .iter()
                .skip(skip)
                .map(|e| format!("{} at {}", e.kind, e.tick))
                .collect()
        })
        .unwrap_or_default();
    let (error, location, state_hash) = match panicked {
        Some((mut message, place)) => {
            message = engine_host::scrub(&message);
            cut(&mut message, ERROR_MAX);
            (Some(message), place.map(|p| engine_host::scrub(&p)), None)
        }
        None => (None, None, Some(sim.state_hash())),
    };
    let reproduced = if report {
        tick == file.last_tick && state_hash.is_some() && state_hash == file.state_hash
    } else {
        file.kind == "panic" && error.as_deref() == Some(file.error.as_str())
    };
    Ok(ReplayOutput {
        reproduced,
        tick,
        error,
        location,
        expected: Expected {
            kind: file.kind,
            error: file.error,
            last_tick: file.last_tick,
            engine_version: file.info.engine_version,
            content_hash: file.info.content_hash,
            platform: file.info.platform,
            state_hash: file.state_hash,
        },
        snapshot_tick: start,
        inputs,
        events: last,
        state_hash,
        notes,
    })
}

// ---------------------------------------------------------------------------------------------
// report_capture

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CaptureInput {
    pub session: String,
    #[serde(default)]
    pub note: String,
    /// Default `reports`.
    pub dir: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct CaptureOutput {
    pub folder: String,
    pub tick: u64,
    pub state_hash: String,
}

fn capture(agent: &mut Agent, input: CaptureInput) -> Result<CaptureOutput, Errors> {
    let dir_shown = input.dir.unwrap_or_else(|| "reports".into());
    let dir = agent.resolve(&dir_shown)?;
    let root = agent.resolve(".")?;
    let registry = engine_core::module::registry_with(&agent.engine().modules());
    let s = crate::session::get_mut(agent, &input.session)?;
    let scene = s.scene.clone(); // the folder names the scene; the session keeps its own
    let seed = s.seed;
    let tick = s.sim.tick();
    let state_hash = s.sim.state_hash();
    let pending = Pending::capture(
        &mut s.sim,
        SaveInfo {
            label: "report snapshot".into(),
            meta: serde_json::Value::Null,
        },
    );
    let save = pending.into_file(&registry, 0)?;
    let content = engine_host::files::read(&root.join(&scene)).unwrap_or_default();
    let format = engine_save::format_of(&s.sim.world);
    let mut info = CrashInfo::new(
        &format.game,
        Some(u64::from(format.version)),
        &content,
        &scene,
        seed,
    );
    info.set_packs(&root);
    s.log("report", format!("report captured at tick {tick}"));
    let io = |e: std::io::Error| -> Errors {
        Diagnostic::error(
            engine_core::error::codes::IO_WRITE,
            format!("cannot write the report: {e}"),
        )
        .into()
    };
    let folder = new_folder(&dir, "report-").map_err(io)?;
    let bytes = save.to_bytes()?;
    std::fs::write(
        folder.join(format!("{SNAPSHOT}.{}", engine_save::store::EXT)),
        bytes,
    )
    .map_err(io)?;
    std::fs::write(folder.join("inputs.json"), EventsFile::new(Vec::new()).to_text()).map_err(io)?;
    let mut note = engine_host::scrub(&input.note);
    cut(&mut note, NOTE_MAX);
    let file = CrashFile {
        format: FORMAT.into(),
        version: 1,
        kind: REPORT.into(),
        error: note,
        location: None,
        last_tick: tick,
        snapshot_tick: Some(tick),
        inputs: 0,
        inputs_lost: false,
        info,
        state_hash: Some(state_hash.clone()),
        settings: Vec::new(),
    };
    let text = serde_json::to_string_pretty(&file).unwrap_or_default() + "\n";
    std::fs::write(folder.join("crash.json"), text).map_err(io)?;
    engine_host::keep_newest(&dir, "report-", KEEP);
    let name = folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(CaptureOutput {
        folder: format!("{}/{name}", dir_shown.trim_end_matches('/')),
        tick,
        state_hash,
    })
}
