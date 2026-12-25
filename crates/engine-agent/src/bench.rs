//! The agent benchmark (package AI-1, decisions 0655 and 0656): does a fresh agent, given a
//! plain request, get a working result, and what does it cost?
//!
//! A task file (`*.task.json`, format `marionette.task/1`) names a starting project (a fixture
//! folder or a starter brief), the request in a person's words, behaviour checks, limits and
//! the files the agent may not change. `agent_bench` copies each task into a temporary
//! folder, runs the configured agent there (a command started through
//! [`engine_host::spawn`], or the scripted stand-in), then runs the checks. The checks live
//! beside the task file, outside the agent's folder, and are copied in only after the agent
//! stopped, so they cannot be read or edited by it.
//!
//! Every call an agent makes through `sproutyard op` or `sproutyard mcp` is appended to the
//! file named by [`CALL_LOG_ENV`] (one JSON line per call, bounded by [`CALL_LOG_MAX_BYTES`]),
//! which is how the report counts calls, errors by code and bytes returned.
//!
//! Ownership, for readers from C: `run_bench` owns every loaded [`Task`] (heap strings and
//! vectors) and lends `&Task` to the per-task steps; each task's temporary folder is a
//! [`engine_host::TempDir`] owned by that step and removed when it returns. The checks run
//! on their own [`Agent`] rooted in the agent's folder, so nothing the agent left running
//! (sessions) is shared with them.

use crate::project::find_files;
use crate::{Agent, Op, codes, op, read_text};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Environment variable naming the call log file. `sproutyard op` and `sproutyard mcp` append
/// one line per call to it when it is set.
pub const CALL_LOG_ENV: &str = "SPROUTYARD_CALL_LOG";
/// Environment variable naming the file where an agent may report its token use
/// (`{"input_tokens": n, "output_tokens": n}`).
pub const USAGE_ENV: &str = "SPROUTYARD_BENCH_USAGE";
/// A call log stops growing at this size; the report then says it is full.
pub const CALL_LOG_MAX_BYTES: u64 = 4 << 20;
/// Format string of a task file.
pub const TASK_FORMAT: &str = "marionette.task/1";
/// Format string of a stand-in steps file.
pub const STANDIN_FORMAT: &str = "marionette.standin/1";
/// Folder inside the agent's project where the checks are copied after the agent stopped.
const CHECKS_DIR: &str = ".bench-checks";

pub mod bench_codes {
    /// A task file or stand-in file is malformed or names a missing file.
    pub const BAD_TASK: &str = "bench.bad_task";
    /// The agent command could not be started.
    pub const AGENT_START: &str = "bench.agent_start";
}

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "agent_bench",
        "Run the agent benchmark (bench/README.md): each *.task.json under `tasks` (default `bench`) runs in a temporary folder with `command`, the scripted `standin` or no agent, then its hidden checks. Per task: pass, calls, errors, bytes, seconds, files changed, tokens. `report` writes the detail.",
        true,
        bench_op,
    )]
}

// ------------------------------------------------------------------------- call log

/// Appends one line per operation call to a file. Owned by an [`Agent`]; only the outermost
/// call is recorded, so a `batch_run` counts once.
#[derive(Debug)]
pub struct CallLog {
    path: PathBuf,
}

#[derive(Serialize)]
struct CallLine<'a> {
    op: &'a str,
    ok: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    codes: Vec<&'static str>,
    bytes: usize,
    ms: f64,
}

impl CallLog {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The log named by [`CALL_LOG_ENV`], if set.
    pub fn from_env() -> Option<Self> {
        std::env::var_os(CALL_LOG_ENV)
            .filter(|p| !p.is_empty())
            .map(|p| Self::new(PathBuf::from(p)))
    }

    /// Records one call. A full log, or one that cannot be written, is left as it is: the
    /// log must never make an operation fail.
    pub(crate) fn record(&self, name: &str, result: &Result<Value, Errors>, ms: f64) {
        let size = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        if size >= CALL_LOG_MAX_BYTES {
            return;
        }
        // What the agent reads: the result, or the diagnostics, as JSON text.
        let (ok, bytes, codes) = match result {
            Ok(v) => (
                true,
                serde_json::to_string(v).map(|s| s.len()).unwrap_or(0),
                Vec::new(),
            ),
            Err(e) => (
                false,
                serde_json::to_string(e).map(|s| s.len()).unwrap_or(0),
                e.0.iter().map(|d| d.code).collect(),
            ),
        };
        let line = CallLine {
            op: name,
            ok,
            codes,
            bytes,
            ms: (ms * 1000.0).round() / 1000.0,
        };
        let Ok(text) = serde_json::to_string(&line) else {
            return;
        };
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            let _ = writeln!(f, "{text}");
        }
    }
}

/// What a call log holds, summed.
#[derive(Debug, Default, Serialize, JsonSchema, Clone)]
pub struct CallSummary {
    pub calls: usize,
    /// Failed calls by error code (a call with several codes counts under each).
    pub errors: BTreeMap<String, usize>,
    /// Bytes of results and diagnostics returned to the agent.
    pub bytes: usize,
    /// The log reached its size limit, so later calls are missing.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub log_full: bool,
}

/// Reads a call log; a missing file is an agent that made no call.
pub fn summarize_calls(path: &Path) -> CallSummary {
    let mut s = CallSummary::default();
    let Ok(text) = std::fs::read_to_string(path) else {
        return s;
    };
    s.log_full = text.len() as u64 >= CALL_LOG_MAX_BYTES;
    for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        s.calls += 1;
        s.bytes += v["bytes"].as_u64().unwrap_or(0) as usize;
        for c in v["codes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            *s.errors.entry(c.to_string()).or_default() += 1;
        }
    }
    s
}

// ------------------------------------------------------------------------- task files

/// One benchmark task (`*.task.json`). Paths are relative to the task file's folder unless
/// they say otherwise.
#[derive(Deserialize, JsonSchema, Debug)]
#[serde(deny_unknown_fields)]
pub struct Task {
    /// `marionette.task/1`.
    pub format: String,
    /// Stable id, used in reports (`lower-kebab-case`).
    pub id: String,
    /// The kind of work: `add_mechanic`, `fix_bug`, `find_invisible`, `meet_budget`, `port`,
    /// `place_asset`, `add_menu`, `change_project`, or a new kind.
    pub kind: String,
    /// The request, in the words a person would use.
    pub request: String,
    /// How to make the starting project.
    pub setup: Setup,
    /// Seeds the checks also run with. They never appear in the starting project's own
    /// tests, so an agent cannot tune its work to them.
    #[serde(default)]
    pub held_back_seeds: Vec<u64>,
    pub checks: Vec<Check>,
    pub limits: Limits,
    /// Files or folders of the starting project the agent may not change (its tests, for
    /// example). A change fails the task.
    #[serde(default)]
    pub protected: Vec<String>,
}

#[derive(Deserialize, JsonSchema, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct Setup {
    /// A folder copied as the starting project.
    pub fixture: Option<String>,
    /// A starter brief file (`marionette.brief/1`, its seed inside): the starting project is
    /// what `game_make` makes from it.
    pub starter: Option<String>,
    /// The CC0 pool folder the agent may use (given to it as `SPROUTYARD_POOL`, and as
    /// `{pool}` in stand-in steps).
    pub pool: Option<String>,
}

#[derive(Deserialize, JsonSchema, Debug)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    /// Most operation calls the agent may make.
    pub calls: usize,
    /// Most seconds the agent may run; it is stopped after that.
    pub seconds: u64,
}

/// One behaviour check, run after the agent stopped.
#[derive(Deserialize, JsonSchema, Debug)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Check {
    /// A scenario file in the task's `checks` folder (copied to `.bench-checks/` in the
    /// project, so its `input` names `.bench-checks/<file>`), run with its own seed and every
    /// held-back seed unless `fixed_seed`.
    Test {
        file: String,
        #[serde(default)]
        fixed_seed: bool,
    },
    /// `project_validate` reports no problem.
    Validate {},
    /// An operation's result, checked at paths.
    Op {
        name: String,
        #[serde(default)]
        input: Value,
        expect: Vec<Expect>,
    },
    /// Tick time of a scene (`perf_sim` average): at most `at_most_share` of the starting
    /// project's, and at most `at_most_ms` when given.
    Perf {
        scene: String,
        #[serde(default = "default_perf_ticks")]
        ticks: u64,
        #[serde(default = "default_perf_warmup")]
        warmup: u64,
        at_most_share: Option<f64>,
        at_most_ms: Option<f64>,
    },
    /// After `ticks`, the numbers at `path` (`Component.field`) of every entity whose name
    /// matches `names` (`*` matches any text) are within `tolerance` of the starting
    /// project's, for its seed 0 and every held-back seed.
    SameAsStart {
        scene: String,
        ticks: u64,
        names: String,
        path: String,
        tolerance: f64,
    },
    /// After `ticks`, every entity whose name matches `names` is within `at_most` meters (and
    /// at least `at_least`) of the entity named `from`, for seed 0 and every held-back seed.
    /// Positions are `Transform.translation`, else `Position`.
    Near {
        scene: String,
        ticks: u64,
        from: String,
        names: String,
        at_most: Option<f64>,
        at_least: Option<f64>,
    },
    /// With `input` played (a file in `.bench-checks/`), the numbers at `path` of the entity
    /// named `name` at `to_tick` compared with `from_tick` (the length of the difference):
    /// unchanged within `tolerance` (`moved: false`), or changed by more (`moved: true`) and
    /// by at most `at_most` when given.
    Hold {
        scene: String,
        input: Option<String>,
        name: String,
        path: String,
        from_tick: u64,
        to_tick: u64,
        moved: bool,
        #[serde(default = "default_tolerance")]
        tolerance: f64,
        at_most: Option<f64>,
    },
    /// Some entity draws a model file of the pool asset `pool_asset` (same bytes as one of its
    /// files) and its box rests on top of the entity named `on`: bottom within `gap` of that
    /// box's top, centre over it. Read from the scene file.
    RestsOn {
        scene: String,
        on: String,
        pool_asset: String,
        #[serde(default = "default_gap")]
        gap: f64,
    },
}

fn default_tolerance() -> f64 {
    1e-4
}
fn default_gap() -> f64 {
    0.05
}

fn default_perf_ticks() -> u64 {
    30
}
fn default_perf_warmup() -> u64 {
    5
}

/// One expectation on an operation's result. `path` is a JSON pointer whose parts may pick an
/// array element by a field (`/visible[name=beacon]/hidden`; `[text~=paused]` when the field
/// contains the text, case ignored), or count an array (`/items/#`).
#[derive(Deserialize, JsonSchema, Debug)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    pub path: String,
    pub equals: Option<Value>,
    pub at_least: Option<f64>,
    pub at_most: Option<f64>,
    /// Whether the path must exist (true) or must not (false).
    pub exists: Option<bool>,
}

/// The scripted stand-in agent: operations and file writes, in order.
#[derive(Deserialize, JsonSchema, Debug)]
#[serde(deny_unknown_fields)]
pub struct Standin {
    /// `marionette.standin/1`.
    pub format: String,
    pub steps: Vec<Step>,
}

#[derive(Deserialize, JsonSchema, Debug)]
#[serde(untagged)]
pub enum Step {
    /// Call an operation; `{pool}` in the input becomes the task's pool folder.
    Op {
        op: String,
        #[serde(default)]
        input: Value,
    },
    /// Write a project file, from `text` or from a file beside the stand-in (`from`).
    Write {
        write: String,
        text: Option<String>,
        from: Option<String>,
    },
    /// Replace `old` (found exactly once) with `new` in a project file.
    Edit { edit: String, old: String, new: String },
}

fn bad_task(msg: impl Into<String>, file: &str) -> Errors {
    Diagnostic::error(bench_codes::BAD_TASK, msg.into())
        .file(file)
        .fix("see bench/README.md for the task file format")
        .into()
}

/// Loads and checks one task file.
pub fn load_task(path: &Path, shown: &str) -> Result<Task, Errors> {
    let text = read_text(path, shown)?;
    let task: Task = serde_json::from_str(&text).map_err(|e| {
        Errors::from(
            Diagnostic::error(bench_codes::BAD_TASK, format!("invalid task: {e}"))
                .file(shown)
                .at(Some(e.line()), Some(e.column())),
        )
    })?;
    if task.format != TASK_FORMAT {
        return Err(bad_task(format!("format must be `{TASK_FORMAT}`"), shown));
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    match (&task.setup.fixture, &task.setup.starter) {
        (Some(f), None) if dir.join(f).is_dir() => {}
        (None, Some(b)) if dir.join(b).is_file() => {}
        _ => {
            return Err(bad_task(
                "setup needs exactly one of `fixture` (an existing folder) or `starter` (an existing brief file)",
                shown,
            ));
        }
    }
    if task.checks.is_empty() {
        return Err(bad_task("a task needs at least one check", shown));
    }
    for c in &task.checks {
        if let Check::Test { file, .. } = c
            && !dir.join("checks").join(file).is_file()
        {
            return Err(bad_task(format!("check file checks/{file} is missing"), shown));
        }
    }
    // Held-back seeds stay held back: the starting project's own tests may not use them.
    if let Some(f) = &task.setup.fixture {
        for t in find_files(&dir.join(f), ".test.json") {
            let seed = std::fs::read_to_string(&t)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v["seed"].as_u64())
                .unwrap_or(0);
            if task.held_back_seeds.contains(&seed) {
                return Err(bad_task(
                    format!(
                        "held-back seed {seed} is used by the starting project's test {}",
                        t.display()
                    ),
                    shown,
                ));
            }
        }
    }
    Ok(task)
}

// ------------------------------------------------------------------------- the operation

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BenchInput {
    /// A folder of tasks (searched for *.task.json) or one task file (default `bench`).
    #[serde(default)]
    tasks: Option<String>,
    /// Only these task ids.
    #[serde(default)]
    only: Vec<String>,
    /// The agent command and its arguments, started in the task's project folder.
    /// Placeholders: {request}, {request_file}, {workspace}, {mcp_config}, {sproutyard}.
    #[serde(default)]
    command: Vec<String>,
    /// Run the scripted stand-in instead: this file name in each task's folder.
    #[serde(default)]
    standin: Option<String>,
    /// The `sproutyard` program the MCP configuration starts (default: this program).
    #[serde(default)]
    sproutyard: Option<String>,
    /// Write the full report (every check's message, changed files) to this file.
    #[serde(default)]
    report: Option<String>,
}

/// One task's result, short.
#[derive(Serialize, JsonSchema, Debug, Clone)]
pub struct TaskLine {
    pub id: String,
    pub passed: bool,
    pub calls: usize,
    /// Failed calls.
    pub errors: usize,
    /// Bytes returned to the agent.
    pub bytes: usize,
    pub seconds: f64,
    pub files_changed: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    /// The first failed checks (up to 3), by label.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
struct BenchOutput {
    /// `none`, `standin:<file>` or `command`.
    agent: String,
    passed: usize,
    total: usize,
    tasks: Vec<TaskLine>,
    #[serde(skip_serializing_if = "Option::is_none")]
    report: Option<String>,
}

/// One check's result.
#[derive(Serialize, JsonSchema, Debug, Clone)]
pub struct CheckResult {
    pub label: String,
    pub passed: bool,
    pub message: String,
}

/// One task's full result (the `report` file).
#[derive(Serialize, JsonSchema, Debug, Clone)]
pub struct TaskReport {
    pub id: String,
    pub kind: String,
    pub passed: bool,
    pub seconds: f64,
    pub calls: CallSummary,
    pub limits_exceeded: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    /// Added, changed or removed files (up to 50), with a sign: `+`, `~`, `-`.
    pub files_changed: Vec<String>,
    pub files_changed_count: usize,
    pub checks: Vec<CheckResult>,
}

/// How the agent is run.
enum Runner<'a> {
    None,
    Standin(&'a str),
    Command { args: &'a [String], sproutyard: PathBuf },
}

fn bench_op(agent: &mut Agent, input: BenchInput) -> Result<BenchOutput, Errors> {
    if agent.remote() && (!input.command.is_empty() || input.sproutyard.is_some()) {
        return Err(crate::bad_input(
            "`command` and `sproutyard` start a program, which a client of this server may not choose",
            "a person runs `sproutyard op agent_bench '<json>'` in a terminal; `standin` works here",
        ));
    }
    let given = input.tasks.as_deref().unwrap_or("bench");
    let p = agent.resolve(given)?;
    let files = if p.is_dir() {
        find_files(&p, ".task.json")
    } else {
        vec![p]
    };
    let mut tasks = Vec::new();
    for f in files {
        let shown = crate::project::rel(agent, &f);
        let task = load_task(&f, &shown)?;
        if input.only.is_empty() || input.only.contains(&task.id) {
            // Absolute, because the agent and the checks run with another folder as root.
            tasks.push((std::path::absolute(&f).unwrap_or(f), task));
        }
    }
    if tasks.is_empty() {
        return Err(
            Diagnostic::error(codes::NOT_FOUND, format!("no *.task.json under `{given}`"))
                .fix("pass `tasks` (a folder or a file) and check `only`")
                .into(),
        );
    }
    let sproutyard = match &input.sproutyard {
        Some(m) => PathBuf::from(m),
        None => std::env::current_exe().unwrap_or_else(|_| PathBuf::from("sproutyard")),
    };
    let (runner, label) = match (&input.standin, input.command.is_empty()) {
        (Some(_), false) => {
            return Err(Diagnostic::error(codes::BAD_INPUT, "give `command` or `standin`, not both").into());
        }
        (Some(s), true) => (Runner::Standin(s), format!("standin:{s}")),
        (None, false) => (
            Runner::Command {
                args: &input.command,
                sproutyard,
            },
            "command".to_string(),
        ),
        (None, true) => (Runner::None, "none".to_string()),
    };
    let mut reports = Vec::new();
    for (path, task) in &tasks {
        reports.push(run_task(agent, path, task, &runner)?);
    }
    let lines: Vec<TaskLine> = reports.iter().map(line_of).collect();
    if let Some(r) = &input.report {
        let doc = json!({ "agent": label, "engine": env!("CARGO_PKG_VERSION"), "tasks": reports });
        agent.write_file(r, crate::json_text(&doc)?.as_bytes())?;
    }
    Ok(BenchOutput {
        agent: label,
        passed: lines.iter().filter(|l| l.passed).count(),
        total: lines.len(),
        tasks: lines,
        report: input.report,
    })
}

fn line_of(r: &TaskReport) -> TaskLine {
    TaskLine {
        id: r.id.clone(),
        passed: r.passed,
        calls: r.calls.calls,
        errors: r.calls.errors.values().sum(),
        bytes: r.calls.bytes,
        seconds: r.seconds,
        files_changed: r.files_changed_count,
        tokens: match (r.input_tokens, r.output_tokens) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
        },
        failed: r
            .limits_exceeded
            .iter()
            .map(|l| format!("limit:{l}"))
            .chain(r.checks.iter().filter(|c| !c.passed).map(|c| c.label.clone()))
            .take(3)
            .collect(),
    }
}

fn io_err(what: &str, e: std::io::Error) -> Errors {
    Diagnostic::error(engine_core::error::codes::IO_WRITE, format!("{what}: {e}")).into()
}

/// Copies a folder tree (files only, hidden entries and `target` skipped).
fn copy_tree(from: &Path, to: &Path) -> Result<(), Errors> {
    std::fs::create_dir_all(to).map_err(|e| io_err("cannot make a folder", e))?;
    let entries =
        std::fs::read_dir(from).map_err(|e| io_err(&format!("cannot read {}", from.display()), e))?;
    for e in entries.flatten() {
        let name = e.file_name();
        let n = name.to_string_lossy();
        if n.starts_with('.') || n == "target" {
            continue;
        }
        let p = e.path();
        if p.is_dir() {
            copy_tree(&p, &to.join(&name))?;
        } else {
            std::fs::copy(&p, to.join(&name))
                .map_err(|e| io_err(&format!("cannot copy {}", p.display()), e))?;
        }
    }
    Ok(())
}

/// SHA-256 of every file under `dir` by path relative to it (`/` separators), hidden
/// folders skipped.
fn file_hashes(dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(bytes) = std::fs::read(&p) {
                let rel = p
                    .strip_prefix(dir)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, crate::sha256_hex(&bytes));
            }
        }
    }
    out
}

fn changed_files(before: &BTreeMap<String, String>, after: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    for (k, v) in after {
        match before.get(k) {
            None => out.push(format!("+{k}")),
            Some(b) if b != v => out.push(format!("~{k}")),
            _ => {}
        }
    }
    out.extend(
        before
            .keys()
            .filter(|k| !after.contains_key(*k))
            .map(|k| format!("-{k}")),
    );
    out
}

/// Runs one task end to end. The temporary folder holds `start/` (the untouched starting
/// project), `work/` (the agent's project) and `bench/` (request, MCP configuration, call
/// log, usage, agent output).
fn run_task(agent: &mut Agent, task_path: &Path, task: &Task, runner: &Runner) -> Result<TaskReport, Errors> {
    let task_dir = task_path.parent().unwrap_or(Path::new("."));
    let tmp = engine_host::temp_dir(&format!("bench-{}", task.id))
        .map_err(|e| io_err("cannot make a temporary folder", e))?;
    let start = tmp.path().join("start");
    let work = tmp.path().join("work");
    let side = tmp.path().join("bench");
    std::fs::create_dir_all(&side).map_err(|e| io_err("cannot make a folder", e))?;
    prepare(agent, task_dir, task, &start)?;
    copy_tree(&start, &work)?;
    let pool = task.setup.pool.as_ref().map(|p| task_dir.join(p));

    // Baselines on the untouched project, measured before the agent runs.
    let mut start_agent = Agent::with_engine(&start, true, agent.engine().clone());
    let mut baselines = Vec::new();
    for c in &task.checks {
        baselines.push(match c {
            Check::Perf {
                scene, ticks, warmup, ..
            } => perf_avg(&mut start_agent, scene, *ticks, *warmup).ok(),
            _ => None,
        });
    }

    let before = file_hashes(&work);
    let log_path = side.join("calls.jsonl");
    let usage_path = side.join("usage.json");
    let began = Instant::now();
    let limit = Duration::from_secs(task.limits.seconds);
    let mut exit_code = None;
    let mut timed_out = false;
    let mut runner_error: Option<String> = None;
    match runner {
        Runner::None => {}
        Runner::Standin(file) => {
            let mut a = Agent::with_engine(&work, false, agent.engine().clone());
            a.inherit_remote(agent);
            a.record_calls(CallLog::new(&log_path));
            if let Err(e) = run_standin(&mut a, &task_dir.join(file), pool.as_deref()) {
                runner_error = Some(e.to_string());
            }
        }
        Runner::Command { args, sproutyard } => {
            let request_file = side.join("request.md");
            std::fs::write(&request_file, format!("{}\n", task.request))
                .map_err(|e| io_err("cannot write the request", e))?;
            let mcp_config = side.join("mcp.json");
            let mut env = json!({ CALL_LOG_ENV: log_path.to_string_lossy() });
            if let Some(p) = &pool {
                env["SPROUTYARD_POOL"] = json!(p.to_string_lossy());
            }
            let config = json!({ "mcpServers": { "sproutyard": {
                "command": sproutyard.to_string_lossy(),
                "args": ["--project", work.to_string_lossy(), "mcp"],
                "env": env,
            } } });
            std::fs::write(&mcp_config, crate::json_text(&config)?)
                .map_err(|e| io_err("cannot write the MCP configuration", e))?;
            let fill = |a: &str| {
                a.replace("{request_file}", &request_file.to_string_lossy())
                    .replace("{request}", &task.request)
                    .replace("{workspace}", &work.to_string_lossy())
                    .replace("{mcp_config}", &mcp_config.to_string_lossy())
                    .replace("{sproutyard}", &sproutyard.to_string_lossy())
            };
            let Some((program, rest)) = args.split_first() else {
                return Err(Diagnostic::error(codes::BAD_INPUT, "`command` is empty").into());
            };
            let mut cmd = std::process::Command::new(fill(program));
            cmd.args(rest.iter().map(|a| fill(a)))
                .current_dir(&work)
                .env(CALL_LOG_ENV, &log_path)
                .env(USAGE_ENV, &usage_path)
                .stdin(std::process::Stdio::null());
            if let Some(p) = &pool {
                cmd.env("SPROUTYARD_POOL", p);
            }
            let out = std::fs::File::create(side.join("agent.out"))
                .map_err(|e| io_err("cannot open the agent output", e))?;
            let err = out
                .try_clone()
                .map_err(|e| io_err("cannot open the agent output", e))?;
            cmd.stdout(out).stderr(err);
            match engine_host::spawn(cmd) {
                Ok(mut child) => loop {
                    match child.try_wait() {
                        Ok(Some(status)) => {
                            exit_code = status.code();
                            break;
                        }
                        Ok(None) if began.elapsed() > limit => {
                            let _ = child.kill();
                            let _ = child.wait();
                            timed_out = true;
                            break;
                        }
                        Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                        Err(e) => {
                            runner_error = Some(format!("cannot wait for the agent: {e}"));
                            break;
                        }
                    }
                },
                Err(e) => {
                    return Err(Diagnostic::error(
                        bench_codes::AGENT_START,
                        format!("cannot start `{}`: {e}", fill(program)),
                    )
                    .fix("check the command exists and is on PATH")
                    .into());
                }
            }
        }
    }
    let seconds = (began.elapsed().as_secs_f64() * 100.0).round() / 100.0;
    if began.elapsed() > limit {
        timed_out = true;
    }
    let calls = summarize_calls(&log_path);
    let after = file_hashes(&work);
    let changed = changed_files(&before, &after);

    let mut limits_exceeded = Vec::new();
    if calls.calls > task.limits.calls {
        limits_exceeded.push(format!("calls {} > {}", calls.calls, task.limits.calls));
    }
    if timed_out {
        limits_exceeded.push(format!("seconds > {}", task.limits.seconds));
    }

    // The checks: protected files first, then each check on a fresh agent.
    let mut checks = Vec::new();
    if let Some(e) = runner_error {
        checks.push(CheckResult {
            label: "agent".into(),
            passed: false,
            message: e,
        });
    }
    for p in &task.protected {
        let touched: Vec<&String> = changed
            .iter()
            .filter(|c| {
                let path = &c[1..];
                path == p || path.starts_with(&format!("{}/", p.trim_end_matches('/')))
            })
            .collect();
        checks.push(CheckResult {
            label: format!("protected:{p}"),
            passed: touched.is_empty(),
            message: if touched.is_empty() {
                "unchanged".into()
            } else {
                format!(
                    "changed: {}",
                    touched.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
                )
            },
        });
    }
    let checks_src = task_dir.join("checks");
    if checks_src.is_dir() {
        copy_tree(&checks_src, &work.join(CHECKS_DIR))?;
    }
    let mut work_agent = Agent::with_engine(&work, false, agent.engine().clone());
    work_agent.inherit_remote(agent);
    for (i, c) in task.checks.iter().enumerate() {
        run_check(
            task_dir,
            &mut work_agent,
            &mut start_agent,
            task,
            c,
            i,
            baselines.get(i).copied().flatten(),
            &mut checks,
        );
    }
    let usage: Value = std::fs::read_to_string(&usage_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    Ok(TaskReport {
        id: task.id.clone(),
        kind: task.kind.clone(),
        passed: limits_exceeded.is_empty() && checks.iter().all(|c| c.passed),
        seconds,
        calls,
        limits_exceeded,
        exit_code,
        input_tokens: usage["input_tokens"].as_u64(),
        output_tokens: usage["output_tokens"].as_u64(),
        files_changed_count: changed.len(),
        files_changed: changed.into_iter().take(50).collect(),
        checks,
    })
}

/// Makes the starting project in `start`.
fn prepare(agent: &Agent, task_dir: &Path, task: &Task, start: &Path) -> Result<(), Errors> {
    if let Some(f) = &task.setup.fixture {
        return copy_tree(&task_dir.join(f), start);
    }
    let Some(brief_file) = &task.setup.starter else {
        return Err(bad_task("no setup", &task.id));
    };
    let shown = brief_file.as_str();
    let brief: Value = serde_json::from_str(&read_text(&task_dir.join(brief_file), shown)?)
        .map_err(|e| bad_task(format!("invalid brief: {e}"), shown))?;
    let mut maker = Agent::with_engine(start.parent().unwrap_or(start), false, agent.engine().clone());
    maker.inherit_remote(agent);
    maker.call(
        "game_make",
        json!({ "path": start.to_string_lossy(), "brief": brief }),
    )?;
    Ok(())
}

fn perf_avg(agent: &mut Agent, scene: &str, ticks: u64, warmup: u64) -> Result<f64, Errors> {
    let v = agent.call(
        "perf_sim",
        json!({ "scene": scene, "ticks": ticks, "warmup": warmup, "threads": 1 }),
    )?;
    Ok(v["avg_ms"].as_f64().unwrap_or(f64::MAX))
}

/// Runs the stand-in's steps against `agent` (whose call log records them).
fn run_standin(agent: &mut Agent, file: &Path, pool: Option<&Path>) -> Result<(), Errors> {
    let shown = file.to_string_lossy();
    let s: Standin = serde_json::from_str(&read_text(file, &shown)?)
        .map_err(|e| bad_task(format!("invalid stand-in: {e}"), &shown))?;
    if s.format != STANDIN_FORMAT {
        return Err(bad_task(format!("format must be `{STANDIN_FORMAT}`"), &shown));
    }
    let pool_text = pool
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let dir = file.parent().unwrap_or(Path::new("."));
    for step in s.steps {
        match step {
            Step::Op { op, input } => {
                let text = serde_json::to_string(&input)
                    .unwrap_or_default()
                    .replace("{pool}", &pool_text);
                let input: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                // A failed call is an agent's mistake, not the harness's: it is in the log.
                let _ = agent.call(&op, input);
            }
            Step::Write { write, text, from } => {
                let bytes = match (text, from) {
                    (Some(t), None) => t.into_bytes(),
                    (None, Some(f)) => read_text(&dir.join(&f), &f)?.into_bytes(),
                    _ => return Err(bad_task("a write step needs `text` or `from`", &shown)),
                };
                agent.write_file(&write, &bytes)?;
            }
            Step::Edit { edit, old, new } => {
                let text = read_text(&agent.resolve(&edit)?, &edit)?;
                if text.matches(old.as_str()).count() != 1 {
                    return Err(bad_task(
                        format!("`old` is not found exactly once in {edit}"),
                        &shown,
                    ));
                }
                agent.write_file(&edit, text.replacen(old.as_str(), &new, 1).as_bytes())?;
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_check(
    task_dir: &Path,
    work: &mut Agent,
    start: &mut Agent,
    task: &Task,
    check: &Check,
    index: usize,
    baseline: Option<f64>,
    out: &mut Vec<CheckResult>,
) {
    match check {
        Check::Test { file, fixed_seed } => {
            let shown = format!("{CHECKS_DIR}/{file}");
            let scenario = work
                .resolve(&shown)
                .and_then(|p| read_text(&p, &shown))
                .and_then(|t| {
                    serde_json::from_str::<Value>(&t)
                        .map_err(|e| bad_task(format!("invalid scenario: {e}"), &shown))
                });
            let scenario = match scenario {
                Ok(s) => s,
                Err(e) => {
                    out.push(CheckResult {
                        label: format!("test:{file}"),
                        passed: false,
                        message: e.to_string(),
                    });
                    return;
                }
            };
            let mut seeds = vec![scenario["seed"].as_u64().unwrap_or(0)];
            if !fixed_seed {
                seeds.extend(task.held_back_seeds.iter().copied());
            }
            for seed in seeds {
                let mut s = scenario.clone(); // one changed copy per seed
                s["seed"] = json!(seed);
                let label = format!("test:{file}@{seed}");
                let (passed, message) = match work.call("test_run", json!({ "scenario": s })) {
                    Ok(v) => {
                        let r = &v["results"][0];
                        let failed: Vec<String> = r["assertions"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|a| a["passed"] == json!(false))
                            .map(|a| format!("#{}: {}", a["index"], a["message"].as_str().unwrap_or("")))
                            .collect();
                        let errors = r.get("errors").map(|e| e.to_string());
                        (
                            r["passed"] == json!(true),
                            errors.unwrap_or_else(|| {
                                if failed.is_empty() {
                                    "passed".into()
                                } else {
                                    failed.join("; ")
                                }
                            }),
                        )
                    }
                    Err(e) => (false, e.to_string()),
                };
                out.push(CheckResult {
                    label,
                    passed,
                    message,
                });
            }
        }
        Check::Validate {} => {
            let (passed, message) = match work.call("project_validate", json!({})) {
                Ok(v) => {
                    // The first page, files with errors first.
                    let bad: Vec<&str> = v["files"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|f| f["ok"] == json!(false))
                        .filter_map(|f| f["path"].as_str())
                        .collect();
                    (
                        v["ok"] == json!(true),
                        if bad.is_empty() {
                            "valid".into()
                        } else {
                            format!("{} invalid: {}", v["failed"], bad.join(", "))
                        },
                    )
                }
                Err(e) => (false, e.to_string()),
            };
            out.push(CheckResult {
                label: "validate".into(),
                passed,
                message,
            });
        }
        Check::Op { name, input, expect } => {
            let label = format!("op:{name}#{index}");
            // `input` is lent by the task; `call` takes its input by value.
            match work.call(name, input.clone()) {
                Ok(v) => {
                    let misses: Vec<String> = expect.iter().filter_map(|e| expect_miss(&v, e)).collect();
                    out.push(CheckResult {
                        label,
                        passed: misses.is_empty(),
                        message: if misses.is_empty() {
                            "as expected".into()
                        } else {
                            misses.join("; ")
                        },
                    });
                }
                Err(e) => out.push(CheckResult {
                    label,
                    passed: false,
                    message: e.to_string(),
                }),
            }
        }
        Check::Perf {
            scene,
            ticks,
            warmup,
            at_most_share,
            at_most_ms,
        } => {
            let label = format!("perf:{scene}");
            match perf_avg(work, scene, *ticks, *warmup) {
                Ok(now) => {
                    let mut problems = Vec::new();
                    if let Some(share) = at_most_share {
                        match baseline {
                            Some(b) if now <= b * share => {}
                            Some(b) => {
                                problems.push(format!("{now:.3} ms is over {share} of the start's {b:.3} ms"))
                            }
                            None => problems.push("the starting project could not be measured".into()),
                        }
                    }
                    if let Some(ms) = at_most_ms
                        && now > *ms
                    {
                        problems.push(format!("{now:.3} ms is over {ms} ms"));
                    }
                    out.push(CheckResult {
                        label,
                        passed: problems.is_empty(),
                        message: if problems.is_empty() {
                            format!("{now:.3} ms a tick (start {:.3} ms)", baseline.unwrap_or(0.0))
                        } else {
                            problems.join("; ")
                        },
                    });
                }
                Err(e) => out.push(CheckResult {
                    label,
                    passed: false,
                    message: e.to_string(),
                }),
            }
        }
        Check::Near {
            scene,
            ticks,
            from,
            names,
            at_most,
            at_least,
        } => {
            let mut seeds = vec![0];
            seeds.extend(task.held_back_seeds.iter().copied());
            for seed in seeds {
                let (passed, message) =
                    near_check(work, scene, seed, *ticks, from, names, *at_least, *at_most)
                        .unwrap_or_else(|e| (false, e.to_string()));
                out.push(CheckResult {
                    label: format!("near:{names}@{seed}"),
                    passed,
                    message,
                });
            }
        }
        Check::Hold {
            scene,
            input,
            name,
            path,
            from_tick,
            to_tick,
            moved,
            tolerance,
            at_most,
        } => {
            let input = input.as_ref().map(|i| format!("{CHECKS_DIR}/{i}"));
            let label = format!("hold:{name}.{path}@{from_tick}-{to_tick}");
            let (passed, message) =
                match hold_check(work, scene, input.as_deref(), name, path, *from_tick, *to_tick) {
                    Ok((a, b)) if a.is_empty() || a.len() != b.len() => {
                        (false, format!("`{name}` has no numbers at `{path}`"))
                    }
                    Ok((a, b)) => {
                        let d = a.iter().zip(&b).map(|(x, y)| (x - y).powi(2)).sum::<f64>().sqrt();
                        let still = d <= *tolerance;
                        let within = at_most.is_none_or(|m| d <= m);
                        (
                            still != *moved && within,
                            format!(
                                "changed by {d:.4} (expected {}{})",
                                if *moved { "a change" } else { "none" },
                                at_most.map(|m| format!(", at most {m}")).unwrap_or_default()
                            ),
                        )
                    }
                    Err(e) => (false, e.to_string()),
                };
            out.push(CheckResult {
                label,
                passed,
                message,
            });
        }
        Check::RestsOn {
            scene,
            on,
            pool_asset,
            gap,
        } => {
            let pool = task.setup.pool.as_ref().map(|p| task_dir.join(p));
            let (passed, message) = rests_on_check(work, scene, on, pool.as_deref(), pool_asset, *gap)
                .unwrap_or_else(|e| (false, e.to_string()));
            out.push(CheckResult {
                label: format!("rests_on:{on}"),
                passed,
                message,
            });
        }
        Check::SameAsStart {
            scene,
            ticks,
            names,
            path,
            tolerance,
        } => {
            let mut seeds = vec![0];
            seeds.extend(task.held_back_seeds.iter().copied());
            for seed in seeds {
                let label = format!("same:{names}.{path}@{seed}");
                let result = numbers_after(start, scene, seed, *ticks, names, path).and_then(|want| {
                    numbers_after(work, scene, seed, *ticks, names, path).map(|got| (want, got))
                });
                let (passed, message) = match result {
                    Ok((want, got)) => compare_numbers(&want, &got, *tolerance),
                    Err(e) => (false, e.to_string()),
                };
                out.push(CheckResult {
                    label,
                    passed,
                    message,
                });
            }
        }
    }
}

/// Where an entity is: `Transform.translation`, else `Position`.
fn position_of(components: &BTreeMap<String, Value>) -> Option<[f64; 3]> {
    let v = crate::observe::lookup(components, "Transform.translation")
        .or_else(|| crate::observe::lookup(components, "Position"))?;
    Some([v["x"].as_f64()?, v["y"].as_f64()?, v["z"].as_f64()?])
}

#[allow(clippy::too_many_arguments)]
fn near_check(
    agent: &Agent,
    scene: &str,
    seed: u64,
    ticks: u64,
    from: &str,
    names: &str,
    lo: Option<f64>,
    hi: Option<f64>,
) -> Result<(bool, String), Errors> {
    let mut sim = agent.load_sim(scene, seed)?;
    sim.run(ticks);
    let snap = sim.snapshot();
    let Some(target) = snap
        .entities
        .iter()
        .find(|e| e.name.as_deref() == Some(from))
        .and_then(|e| position_of(&e.components))
    else {
        return Ok((false, format!("no entity `{from}` with a position")));
    };
    let mut worst: Option<(f64, f64)> = None; // (nearest, farthest)
    let mut count = 0;
    for e in &snap.entities {
        if !e
            .name
            .as_deref()
            .is_some_and(|n| n != from && crate::orient::glob(names, n))
        {
            continue;
        }
        let Some(p) = position_of(&e.components) else {
            continue;
        };
        let d = ((p[0] - target[0]).powi(2) + (p[1] - target[1]).powi(2) + (p[2] - target[2]).powi(2)).sqrt();
        count += 1;
        worst = Some(worst.map_or((d, d), |(a, b)| (a.min(d), b.max(d))));
    }
    let Some((nearest, farthest)) = worst else {
        return Ok((false, format!("no entity matches `{names}`")));
    };
    let passed = hi.is_none_or(|h| farthest <= h) && lo.is_none_or(|l| nearest >= l);
    Ok((
        passed,
        format!("{count} entities, {nearest:.3} to {farthest:.3} m from `{from}`"),
    ))
}

fn hold_check(
    agent: &Agent,
    scene: &str,
    input: Option<&str>,
    name: &str,
    path: &str,
    from_tick: u64,
    to_tick: u64,
) -> Result<(Vec<f64>, Vec<f64>), Errors> {
    let mut sim = agent.load_sim(scene, 0)?;
    crate::engine::feed(agent, &mut sim, input, &[])?;
    let read = |sim: &mut engine_core::Sim| {
        let snap = sim.snapshot();
        let mut nums = Vec::new();
        if let Some(v) = snap
            .entities
            .iter()
            .find(|e| e.name.as_deref() == Some(name))
            .and_then(|e| crate::observe::lookup(&e.components, path))
        {
            flatten_numbers(&v, &mut nums);
        }
        nums
    };
    sim.run(from_tick);
    let a = read(&mut sim);
    sim.run(to_tick.saturating_sub(from_tick));
    let b = read(&mut sim);
    Ok((a, b))
}

/// The world box of an entity's model: the model's rest-pose box (every part's points),
/// turned, scaled and moved by its `Transform`. `None` without a model that loads.
fn model_world_box(e: &Value, base: &Path) -> Option<([f64; 3], [f64; 3])> {
    let model = engine_assets::load_model(e["components"]["Model"]["asset"].as_str()?, base).ok()?;
    let mut lo = [f64::MAX; 3];
    let mut hi = [f64::MIN; 3];
    let t = &e["components"]["Transform"];
    let num = |v: &Value, k: &str, d: f64| v[k].as_f64().unwrap_or(d);
    let (tr, ro, sc) = (&t["translation"], &t["rotation"], &t["scale"]);
    let q = [
        num(ro, "x", 0.0),
        num(ro, "y", 0.0),
        num(ro, "z", 0.0),
        num(ro, "w", 1.0),
    ];
    for part in &model.parts {
        for p in &part.mesh.positions {
            let v = part
                .transform
                .transform_point3(engine_assets::glam::Vec3::from_array(*p));
            let s = [
                f64::from(v.x) * num(sc, "x", 1.0),
                f64::from(v.y) * num(sc, "y", 1.0),
                f64::from(v.z) * num(sc, "z", 1.0),
            ];
            // q * s * q^-1, written out: t = 2 (q.xyz x s); s' = s + w t + q.xyz x t.
            let c = |a: [f64; 3], b: [f64; 3]| {
                [
                    a[1] * b[2] - a[2] * b[1],
                    a[2] * b[0] - a[0] * b[2],
                    a[0] * b[1] - a[1] * b[0],
                ]
            };
            let u = [q[0], q[1], q[2]];
            let t2 = c(u, s).map(|x| 2.0 * x);
            let ut = c(u, t2);
            for k in 0..3 {
                let w = s[k] + q[3] * t2[k] + ut[k] + num(tr, ["x", "y", "z"][k], 0.0);
                lo[k] = lo[k].min(w);
                hi[k] = hi[k].max(w);
            }
        }
    }
    (lo[0] <= hi[0]).then_some((lo, hi))
}

fn rests_on_check(
    agent: &Agent,
    scene: &str,
    on: &str,
    pool_dir: Option<&Path>,
    asset: &str,
    gap: f64,
) -> Result<(bool, String), Errors> {
    let Some(pool_dir) = pool_dir else {
        return Ok((false, "the task names no pool".into()));
    };
    let wanted: Vec<String> = std::fs::read_dir(pool_dir.join("assets").join(asset))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read(e.path()).ok())
        .map(|b| crate::sha256_hex(&b))
        .collect();
    let scene_path = agent.resolve(scene)?;
    let doc: Value = serde_json::from_str(&read_text(&scene_path, scene)?).unwrap_or(Value::Null);
    let base = scene_path.parent().map(Path::to_path_buf).unwrap_or_default();
    let entities = doc["entities"].as_array().map(Vec::as_slice).unwrap_or_default();
    let Some((tlo, thi)) = entities
        .iter()
        .find(|e| e["name"] == json!(on))
        .and_then(|e| model_world_box(e, &base))
    else {
        return Ok((false, format!("no entity `{on}` with a model")));
    };
    let candidates: Vec<&Value> = entities
        .iter()
        .filter(|e| {
            e["components"]["Model"]["asset"]
                .as_str()
                .and_then(|a| std::fs::read(base.join(a)).ok())
                .is_some_and(|b| wanted.contains(&crate::sha256_hex(&b)))
        })
        .collect();
    if candidates.is_empty() {
        return Ok((false, format!("no entity draws a file of pool asset `{asset}`")));
    }
    let mut last = String::new();
    for e in candidates {
        let id = e["id"].as_u64().unwrap_or(0);
        let Some((lo, hi)) = model_world_box(e, &base) else {
            continue;
        };
        let centre = [(lo[0] + hi[0]) / 2.0, (lo[2] + hi[2]) / 2.0];
        let over = centre[0] >= tlo[0] && centre[0] <= thi[0] && centre[1] >= tlo[2] && centre[1] <= thi[2];
        let dy = lo[1] - thi[1];
        if over && dy.abs() <= gap {
            return Ok((true, format!("entity {id} rests on `{on}` ({dy:+.3} m)")));
        }
        last = format!(
            "entity {id}: bottom {dy:+.3} m from the top of `{on}`, centre {}over it",
            if over { "" } else { "not " }
        );
    }
    Ok((false, last))
}

/// The numbers at `path` of every entity whose name matches `names`, after `ticks`, by name.
fn numbers_after(
    agent: &Agent,
    scene: &str,
    seed: u64,
    ticks: u64,
    names: &str,
    path: &str,
) -> Result<BTreeMap<String, Vec<f64>>, Errors> {
    let mut sim = agent.load_sim(scene, seed)?;
    sim.run(ticks);
    let snap = sim.snapshot();
    let mut out = BTreeMap::new();
    for e in &snap.entities {
        let Some(name) = e.name.as_deref().filter(|n| crate::orient::glob(names, n)) else {
            continue;
        };
        let mut nums = Vec::new();
        if let Some(v) = crate::observe::lookup(&e.components, path) {
            flatten_numbers(&v, &mut nums);
        }
        out.insert(name.to_string(), nums);
    }
    Ok(out)
}

fn flatten_numbers(v: &Value, out: &mut Vec<f64>) {
    match v {
        Value::Number(n) => out.push(n.as_f64().unwrap_or(0.0)),
        Value::Array(a) => a.iter().for_each(|x| flatten_numbers(x, out)),
        Value::Object(m) => m.values().for_each(|x| flatten_numbers(x, out)),
        _ => {}
    }
}

fn compare_numbers(
    want: &BTreeMap<String, Vec<f64>>,
    got: &BTreeMap<String, Vec<f64>>,
    tolerance: f64,
) -> (bool, String) {
    if want.is_empty() {
        return (false, "no entity of the starting project matches".into());
    }
    let mut worst = 0.0f64;
    for (name, w) in want {
        let Some(g) = got.get(name) else {
            return (false, format!("`{name}` is gone"));
        };
        if w.is_empty() {
            return (
                false,
                format!("`{name}` has no numbers at the path, so nothing was compared"),
            );
        }
        if g.len() != w.len() {
            return (
                false,
                format!("`{name}` has {} numbers, the start {}", g.len(), w.len()),
            );
        }
        for (a, b) in w.iter().zip(g) {
            worst = worst.max((a - b).abs());
        }
    }
    (
        worst <= tolerance,
        format!(
            "{} entities, largest difference {worst:.6} (tolerance {tolerance})",
            want.len()
        ),
    )
}

/// Follows an expectation's path; `None` when the expectation holds.
fn expect_miss(v: &Value, e: &Expect) -> Option<String> {
    let found = select(v, &e.path);
    let miss = |what: String| Some(format!("{}: {what}", e.path));
    if let Some(want) = e.exists
        && found.is_some() != want
    {
        return miss(if want { "missing".into() } else { "present".into() });
    }
    if e.equals.is_none() && e.at_least.is_none() && e.at_most.is_none() {
        return None;
    }
    let Some(found) = found else {
        return miss("missing".into());
    };
    if let Some(want) = &e.equals
        && &found != want
    {
        return miss(format!("{found} is not {want}"));
    }
    let n = found.as_f64();
    if let Some(lo) = e.at_least
        && n.is_none_or(|n| n < lo)
    {
        return miss(format!("{found} is under {lo}"));
    }
    if let Some(hi) = e.at_most
        && n.is_none_or(|n| n > hi)
    {
        return miss(format!("{found} is over {hi}"));
    }
    None
}

/// A JSON pointer with two additions: `name[key=value]` picks the first element of the array
/// at `name` whose `key` is `value` (compared as text; `key~=value` when it contains `value`,
/// case ignored), and `#` is an array's length.
pub(crate) fn select(v: &Value, path: &str) -> Option<Value> {
    let mut cur = v.clone(); // a small owned cursor: results are short, and `#` makes a new value
    for part in path.split('/').filter(|p| !p.is_empty()) {
        if part == "#" {
            cur = json!(cur.as_array()?.len());
            continue;
        }
        let (key, pick) = match part.split_once('[') {
            Some((k, rest)) => (k, Some(rest.strip_suffix(']')?)),
            None => (part, None),
        };
        if !key.is_empty() {
            cur = match &cur {
                Value::Object(m) => m.get(key)?.clone(),
                Value::Array(a) => a.get(key.parse::<usize>().ok()?)?.clone(),
                _ => return None,
            };
        }
        if let Some(pick) = pick {
            // `key~=text`: the field contains `text`, case ignored.
            let (k, want, contains) = match pick.split_once("~=") {
                Some((k, w)) => (k, w, true),
                None => {
                    let (k, w) = pick.split_once('=')?;
                    (k, w, false)
                }
            };
            cur = cur
                .as_array()?
                .iter()
                .find(|item| match &item[k] {
                    Value::String(s) if contains => s.to_lowercase().contains(&want.to_lowercase()),
                    Value::String(s) => s == want,
                    Value::Null => false,
                    other => serde_json::from_str::<Value>(want).is_ok_and(|w| &w == other),
                })?
                .clone();
        }
    }
    Some(cur)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_as_start_fails_when_the_path_holds_no_numbers() {
        let empty: BTreeMap<String, Vec<f64>> = [("door".to_string(), Vec::new())].into();
        let (passed, message) = compare_numbers(&empty, &empty, 0.0);
        assert!(!passed, "{message}");
        let one: BTreeMap<String, Vec<f64>> = [("door".to_string(), vec![1.0])].into();
        assert!(compare_numbers(&one, &one, 0.0).0);
    }

    #[test]
    fn select_follows_pointers_picks_and_counts() {
        let v = json!({ "visible": [ { "name": "wall", "hidden": 0.0 }, { "name": "beacon", "id": 7, "hidden": 0.9 } ],
                        "n": { "x": 2 } });
        assert_eq!(select(&v, "/visible[name=beacon]/hidden"), Some(json!(0.9)));
        assert_eq!(select(&v, "/visible[id=7]/name"), Some(json!("beacon")));
        assert_eq!(select(&v, "/visible/#"), Some(json!(2)));
        assert_eq!(select(&v, "/visible/1/name"), Some(json!("beacon")));
        assert_eq!(select(&v, "/n/x"), Some(json!(2)));
        assert_eq!(select(&v, "/visible[name=gate]"), None);
        assert_eq!(select(&v, "/visible[name~=EAC]/id"), Some(json!(7)));
        let e = Expect {
            path: "/visible[name=beacon]/hidden".into(),
            equals: None,
            at_least: None,
            at_most: Some(0.5),
            exists: None,
        };
        assert!(expect_miss(&v, &e).unwrap().contains("over 0.5"));
        let gone = Expect {
            path: "/visible[name=gate]".into(),
            equals: None,
            at_least: None,
            at_most: None,
            exists: Some(false),
        };
        assert!(expect_miss(&v, &gone).is_none());
    }

    #[test]
    fn call_log_counts_calls_errors_and_bytes() {
        let dir = engine_host::temp_dir("bench-log").unwrap();
        let log = CallLog::new(dir.path().join("calls.jsonl"));
        log.record("scene_run", &Ok(json!({ "hash": "ab" })), 1.0);
        let err = Errors::from(Diagnostic::error(codes::NOT_FOUND, "no"));
        log.record("scene_run", &Err(err), 0.5);
        let s = summarize_calls(&dir.path().join("calls.jsonl"));
        assert_eq!(s.calls, 2);
        assert_eq!(s.errors.get(codes::NOT_FOUND), Some(&1));
        assert!(s.bytes > 10);
        assert!(!s.log_full);
        assert_eq!(summarize_calls(&dir.path().join("missing")).calls, 0);
    }

    #[test]
    fn changed_files_signs_added_changed_and_removed() {
        let a: BTreeMap<String, String> =
            [("a".to_string(), "1".to_string()), ("b".into(), "2".into())].into();
        let b: BTreeMap<String, String> =
            [("a".to_string(), "9".to_string()), ("c".into(), "3".into())].into();
        assert_eq!(changed_files(&a, &b), ["~a", "+c", "-b"]);
    }
}
