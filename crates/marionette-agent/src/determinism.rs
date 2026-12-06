//! Determinism on every axis (package TLS-12, decisions 0646 and 0647).
//!
//! `state_hashset` runs a fixed set of scenes and recordings and records the state hash after
//! every tick (a hash trace). Each build or machine (debug, release, distribution profile, one
//! or many job threads, CPUs with and without fused multiply-add, x86-64 and ARM64, Linux and
//! Windows) writes its own trace; one build then reads the others' traces with `against` and
//! names, for each run that ends differently, the first different tick through `state_bisect`.
//!
//! `test_determinism_source` reads simulation source for what ARCHITECTURE.md
//! ("Determinism") forbids there: wall clock, hash map iteration, platform float functions,
//! unseeded randomness and threads of their own. Each use that is fine has an entry with a
//! reason in an allow list, as the `unsafe` list has.
//!
//! Ownership in C terms: every function here owns its buffers (`String`, `Vec`) on the heap
//! and lends them down as `&str` and `&[T]`; nothing is kept between calls.

use crate::state::{self, Run};
use crate::{Agent, Op, codes, op};
use marionette_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "state_hashset",
            "Run the determinism hash set (scenes and recordings for many ticks) and record the state hash after every tick; with `against`, compare other builds' traces and name each run's first different tick through `state_bisect`.",
            false,
            hashset,
        ),
        op(
            "test_determinism_source",
            "Read simulation source for what the determinism rules forbid (wall clock, hash map iteration, platform float functions, unseeded randomness, threads), less an allow list with reasons.",
            false,
            source_check,
        ),
    ]
}

/// Hex characters of each per-tick hash kept in a trace (64 bits: a false match is about one
/// in 10^19 per tick, and a trace of 10,000 ticks stays at 160 KB).
const PREFIX: usize = 16;

fn bad(message: impl Into<String>, fix: &str) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, message).fix(fix).into()
}

fn parse<T: serde::de::DeserializeOwned>(text: &str, shown: &str) -> Result<T, Errors> {
    serde_json::from_str(text).map_err(|e| {
        Diagnostic::error(codes::BAD_INPUT, format!("{shown}: {e}"))
            .file(shown)
            .into()
    })
}

// ---------------------------------------------------------------------------------------
// The hash set and its traces.

/// The set file (`marionette.hashset`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HashSetFile {
    format: String,
    /// Ticks per run unless a run says otherwise.
    ticks: u64,
    runs: Vec<SetRun>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetRun {
    name: String,
    scene: String,
    #[serde(default)]
    seed: u64,
    input: Option<String>,
    ticks: Option<u64>,
    /// What the run covers (physics, navigation, ...), for people reading the file.
    #[allow(dead_code)]
    covers: String,
}

/// Where a trace was made. Read from the build itself, so a trace cannot claim another.
#[derive(Serialize, Deserialize, JsonSchema, Clone, PartialEq, Debug)]
pub struct Build {
    pub os: String,
    pub arch: String,
    /// True for a build with debug assertions (the dev profile).
    pub debug: bool,
    /// True when the build may use fused multiply-add instructions.
    pub fma: bool,
    /// Worker threads of the job pool (`MARIONETTE_JOB_THREADS`).
    pub job_threads: usize,
}

impl Build {
    fn this() -> Self {
        Self {
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            debug: cfg!(debug_assertions),
            fma: cfg!(target_feature = "fma"),
            job_threads: marionette_jobs::Jobs::shared().threads(),
        }
    }
}

/// A hash trace file (`marionette.hashtrace`), written by `state_hashset` with `out`.
#[derive(Serialize, Deserialize)]
pub(crate) struct Trace {
    format: String,
    version: u32,
    label: String,
    build: Build,
    runs: Vec<TraceRun>,
}

/// One run of a trace.
#[derive(Serialize, Deserialize)]
pub(crate) struct TraceRun {
    pub name: String,
    pub scene: String,
    pub seed: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    /// Tick count before the first step.
    pub start: u64,
    pub ticks: u64,
    /// Ticks between recorded hashes (1: every tick).
    pub every: u64,
    /// The full state hash at the end.
    pub hash: String,
    /// The first 16 hex characters of the state hash at the start and after every `every`
    /// ticks, one after another (`(ticks / every + 1) * 16` characters).
    pub hashes: String,
    /// States kept for `explain`: every tick of the window that ends at its tick.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub snapshots: Vec<TraceSnapshot>,
}

/// The parts of a state that feed its hash (module state is not kept across machines).
#[derive(Serialize, Deserialize)]
pub(crate) struct TraceSnapshot {
    pub tick: u64,
    pub rng: u64,
    pub scene: String,
}

impl TraceRun {
    /// The recorded hash prefix at `tick`, if the trace holds it.
    pub(crate) fn hash_at(&self, tick: u64) -> Option<&str> {
        let d = tick.checked_sub(self.start)?;
        let every = self.every.max(1);
        if d % every != 0 {
            return None;
        }
        let i = usize::try_from(d / every).ok()?;
        self.hashes.get(i * PREFIX..(i + 1) * PREFIX)
    }

    /// The kept state at `tick`, if any.
    pub(crate) fn snapshot_at(&self, tick: u64) -> Option<&TraceSnapshot> {
        self.snapshots.iter().find(|s| s.tick == tick)
    }
}

/// True when the full hash `full` starts with the recorded prefix `recorded`.
pub(crate) fn same_hash(full: &str, recorded: Option<&str>) -> bool {
    recorded.is_some_and(|r| r.len() == PREFIX && full.starts_with(r))
}

/// Reads a trace file and finds the run `name` in it.
pub(crate) fn load_trace(agent: &Agent, file: &str) -> Result<Trace, Errors> {
    let text = crate::read_text(&agent.resolve(file)?, file)?;
    let trace: Trace = parse(&text, file)?;
    if trace.format != "marionette.hashtrace" {
        return Err(bad(
            format!("{file} is not a hash trace (format `{}`)", trace.format),
            "give a file written by state_hashset with `out`",
        ));
    }
    Ok(trace)
}

pub(crate) fn run_of(trace: Trace, file: &str, name: &str) -> Result<TraceRun, Errors> {
    let names: Vec<String> = trace.runs.iter().map(|r| r.name.clone()).collect();
    trace.runs.into_iter().find(|r| r.name == name).ok_or_else(|| {
        Diagnostic::error(codes::NOT_FOUND, format!("{file} has no run `{name}`"))
            .fix(format!("runs: {}", names.join(", ")))
            .into()
    })
}

fn default_set() -> String {
    "determinism/hashset.json".into()
}

fn default_mismatches() -> usize {
    4
}

/// Record one run at every tick and keep its states in the window that ends at `tick` (the
/// `first_tick` a comparison at a coarser `every` named), so a comparison can find the exact
/// tick and diff the states there.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Explain {
    pub run: String,
    pub tick: u64,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HashsetInput {
    /// The set file (default `determinism/hashset.json`).
    #[serde(default = "default_set")]
    pub file: String,
    /// Only these runs (default: all).
    pub only: Option<Vec<String>>,
    /// Ticks per run instead of the file's (a quick check of the set itself).
    pub ticks: Option<u64>,
    /// Record the hash every this many ticks (default 1). Hashing costs about as much as a
    /// tick of a large scene in a debug build; a comparison then names a window of this many
    /// ticks, and `explain` narrows it to one.
    pub every: Option<u64>,
    /// Name of this build in the trace (default: os-arch).
    pub label: Option<String>,
    /// Write this build's trace here.
    pub out: Option<String>,
    /// Other builds' traces to compare with this build's runs.
    #[serde(default)]
    pub against: Vec<String>,
    /// Keep one run's state at one tick in the trace, so a comparison can diff it there.
    pub explain: Option<Explain>,
    /// Mismatches to explain in the answer (default 4); the counts cover all of them.
    #[serde(default = "default_mismatches")]
    pub limit: usize,
}

#[derive(Serialize, JsonSchema)]
pub struct Compared {
    pub label: String,
    pub build: Build,
    pub same: usize,
    pub differ: usize,
    /// Runs the other trace lacks or ran for another number of ticks.
    pub skipped: usize,
}

#[derive(Serialize, JsonSchema)]
pub struct Mismatch {
    /// The other trace's label.
    pub label: String,
    pub run: String,
    /// What `state_bisect` of this build against the other trace found.
    pub bisect: state::BisectOutput,
    /// How to see the differing fields when the other trace holds no state at that tick.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct HashsetOutput {
    pub runs: usize,
    /// Ticks simulated, all runs together.
    pub ticks: u64,
    /// One hash over every run's name and final hash: equal digests mean equal results.
    pub digest: String,
    pub build: Build,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub compared: Vec<Compared>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mismatches: Vec<Mismatch>,
    /// Mismatches not explained above (over `limit`).
    #[serde(skip_serializing_if = "is_zero")]
    pub more_mismatches: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// Runs one set entry for `ticks`, hashing after every tick.
fn record(
    agent: &mut Agent,
    r: &SetRun,
    ticks: u64,
    every: u64,
    explain: Option<&Explain>,
) -> Result<TraceRun, Errors> {
    let mut sim = agent.load_sim(&r.scene, r.seed)?;
    crate::engine::feed(agent, &mut sim, r.input.as_deref(), &[])?;
    let start = sim.tick();
    // An explained run is recorded at every tick, and keeps the states of the window of
    // `every` ticks that ends at the explained tick.
    let (every, keep) = match explain.filter(|e| e.run == r.name) {
        Some(e) => (1, Some((e.tick.saturating_sub(every), e.tick))),
        None => (every, None),
    };
    if every == 0 || !ticks.is_multiple_of(every) {
        return Err(bad(
            format!("{}: {ticks} ticks is not a multiple of `every` ({every})", r.name),
            "pick an `every` that divides the run's ticks",
        ));
    }
    let cap = usize::try_from(ticks / every).unwrap_or(0).saturating_add(1) * PREFIX;
    let mut hashes = String::with_capacity(cap);
    let mut snapshots = Vec::new();
    let mut hash = sim.state_hash();
    hashes.push_str(hash.get(..PREFIX).unwrap_or(&hash));
    for i in 1..=ticks {
        sim.run(1);
        if i % every != 0 && i != ticks {
            continue;
        }
        hash = sim.state_hash();
        hashes.push_str(hash.get(..PREFIX).unwrap_or(&hash));
        if let Some((from, to)) = keep
            && (from + 1..=to).contains(&sim.tick())
        {
            let s = sim.save_state();
            snapshots.push(TraceSnapshot {
                tick: s.tick,
                rng: s.rng,
                scene: s.scene,
            });
        }
    }
    Ok(TraceRun {
        name: r.name.clone(),
        scene: r.scene.clone(),
        seed: r.seed,
        input: r.input.clone(),
        start,
        ticks,
        every,
        hash,
        hashes,
        snapshots,
    })
}

fn hashset(agent: &mut Agent, input: HashsetInput) -> Result<HashsetOutput, Errors> {
    let text = crate::read_text(&agent.resolve(&input.file)?, &input.file)?;
    let set: HashSetFile = parse(&text, &input.file)?;
    if set.format != "marionette.hashset" {
        return Err(bad(
            format!("{} is not a hash set (format `{}`)", input.file, set.format),
            "the file starts {\"format\": \"marionette.hashset\", ...}",
        ));
    }
    if let Some(only) = &input.only
        && let Some(missing) = only.iter().find(|n| !set.runs.iter().any(|r| &r.name == *n))
    {
        return Err(bad(
            format!("the set has no run `{missing}`"),
            "name runs from the set file",
        ));
    }
    let chosen: Vec<&SetRun> = set
        .runs
        .iter()
        .filter(|r| input.only.as_ref().is_none_or(|o| o.contains(&r.name)))
        .collect();

    let every = input.every.unwrap_or(1);
    let build = Build::this();
    let mut runs = Vec::with_capacity(chosen.len());
    let mut digest = Sha256::new();
    let mut total = 0;
    for r in &chosen {
        let ticks = input.ticks.or(r.ticks).unwrap_or(set.ticks);
        let t = record(agent, r, ticks, every, input.explain.as_ref())?;
        digest.update(format!("{} {}\n", t.name, t.hash).as_bytes());
        total += ticks;
        runs.push(t);
    }
    let digest: String = digest
        .finalize()
        .iter()
        .take(PREFIX / 2)
        .map(|b| format!("{b:02x}"))
        .collect();

    let mut compared = Vec::new();
    let mut mismatches = Vec::new();
    let mut more = 0;
    for file in &input.against {
        let other = load_trace(agent, file)?;
        let mut c = Compared {
            label: other.label.clone(),
            build: other.build.clone(),
            same: 0,
            differ: 0,
            skipped: 0,
        };
        for mine in &runs {
            let Some(theirs) = other.runs.iter().find(|t| t.name == mine.name) else {
                c.skipped += 1;
                continue;
            };
            if theirs.ticks != mine.ticks || theirs.start != mine.start {
                c.skipped += 1;
                continue;
            }
            if theirs.hash == mine.hash {
                c.same += 1;
                continue;
            }
            c.differ += 1;
            if mismatches.len() >= input.limit {
                more += 1;
                continue;
            }
            let run = Run {
                scene: Some(mine.scene.clone()),
                seed: mine.seed,
                input: mine.input.clone(),
                ..Run::default()
            };
            let found = state::bisect_recorded(agent, &run, theirs, mine.ticks, 4)?;
            let next = match found.first_tick {
                Some(t) if theirs.snapshot_at(t).is_some() => None,
                Some(t) => Some(format!(
                    "run state_hashset in the other build with {{\"explain\": {{\"run\": \"{}\", \"tick\": {t}}}}} and compare again: the answer then names the exact tick and the differing fields",
                    mine.name
                )),
                None => None,
            };
            mismatches.push(Mismatch {
                label: other.label.clone(),
                run: mine.name.clone(),
                bisect: found,
                next,
            });
        }
        compared.push(c);
    }

    let count = runs.len();
    if let Some(out) = &input.out {
        let trace = Trace {
            format: "marionette.hashtrace".into(),
            version: 1,
            label: input
                .label
                .clone()
                .unwrap_or_else(|| format!("{}-{}", build.os, build.arch)),
            build: build.clone(), // the answer reports it too
            runs,
        };
        agent.write_file(out, crate::json_text(&trace)?.as_bytes())?;
    }
    Ok(HashsetOutput {
        runs: count,
        ticks: total,
        digest,
        build,
        compared,
        mismatches,
        more_mismatches: more,
    })
}

// ---------------------------------------------------------------------------------------
// The source check.

/// What a source line may not hold, and its class. A method form (`.sin(`) and a path form
/// (`f32::sin(`) are both platform float functions; `sqrt` and `+ - * /` are exact.
const RULES: &[(&str, &str)] = &[
    ("Instant::now(", "clock"),
    ("SystemTime::now(", "clock"),
    ("HashMap", "hash_order"),
    ("HashSet", "hash_order"),
    ("hashbrown", "hash_order"),
    ("thread_rng", "random"),
    ("rand::random", "random"),
    ("OsRng", "random"),
    ("getrandom", "random"),
    ("RandomState", "random"),
    ("fastrand", "random"),
    ("from_entropy", "random"),
    ("thread::spawn", "threads"),
    ("rayon::", "threads"),
    // glam helpers that call platform trigonometry inside.
    ("from_rotation_x", "float"),
    ("from_rotation_y", "float"),
    ("from_rotation_z", "float"),
    ("from_euler", "float"),
    ("from_axis_angle", "float"),
    ("slerp", "float"),
    ("angle_between", "float"),
    ("to_euler", "float"),
    ("look_at", "float"),
];

/// Platform float functions, checked as `.name(` and `f32::name(` / `f64::name(`.
const FLOAT_FNS: &[&str] = &[
    "sin", "cos", "tan", "asin", "acos", "atan", "atan2", "sin_cos", "sinh", "cosh", "tanh", "asinh",
    "acosh", "atanh", "exp", "exp2", "exp_m1", "ln", "ln_1p", "log", "log2", "log10", "powf", "powi", "cbrt",
    "hypot",
];

fn fix_for(class: &str) -> &'static str {
    match class {
        "clock" => {
            "simulation time is the tick count; measure costs outside the tick or allow it with a reason"
        }
        "hash_order" => "use BTreeMap or BTreeSet, or sort; a lookup-only map may be allowed with a reason",
        "random" => "draw from SimRng (seeded from --seed)",
        "threads" => "run parallel work through marionette-jobs",
        _ => "use libm (the same results on every machine), or allow a use outside the tick with a reason",
    }
}

/// One allowed use: a token in a file, with why it cannot change a result.
#[derive(Deserialize, Serialize, JsonSchema, Clone)]
#[serde(deny_unknown_fields)]
pub struct Allow {
    pub file: String,
    pub token: String,
    pub reason: String,
}

/// The check's configuration (`marionette.determinism-source`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceConfig {
    format: String,
    /// Folders of simulation source, relative to the project root.
    dirs: Vec<String>,
    allow: Vec<Allow>,
}

fn default_source_config() -> String {
    "determinism/source-check.json".into()
}

fn default_findings() -> usize {
    8
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SourceInput {
    /// The configuration: folders to read and the allow list (default
    /// `determinism/source-check.json`).
    #[serde(default = "default_source_config")]
    pub config: String,
    /// Findings to list (default 8); `total` counts all.
    #[serde(default = "default_findings")]
    pub limit: usize,
}

#[derive(Serialize, JsonSchema, Debug, PartialEq)]
pub struct Finding {
    pub file: String,
    pub line: usize,
    pub token: String,
    pub class: String,
    pub fix: String,
}

#[derive(Serialize, JsonSchema)]
pub struct SourceOutput {
    pub ok: bool,
    pub files: usize,
    pub total: usize,
    pub findings: Vec<Finding>,
    /// Allow entries that match nothing any more: remove them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stale: Vec<String>,
}

/// Every `.rs` file under `dir`, sorted, skipping test folders and `tests.rs` files.
fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.filter_map(Result::ok).map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned());
        let name = name.as_deref().unwrap_or("");
        if p.is_dir() {
            if name != "tests" {
                rust_files(&p, out);
            }
        } else if name.ends_with(".rs") && name != "tests.rs" {
            out.push(p);
        }
    }
}

/// The tokens a line of code holds (comments already removed).
fn tokens_in(code: &str) -> Vec<(String, &'static str)> {
    let mut found = Vec::new();
    for (t, class) in RULES {
        if code.contains(t) {
            found.push(((*t).to_string(), *class));
        }
    }
    for f in FLOAT_FNS {
        let method = format!(".{f}(");
        if code.contains(&method) {
            found.push((method, "float"));
        }
        for ty in ["f32", "f64"] {
            let path = format!("{ty}::{f}(");
            if code.contains(&path) {
                found.push((path, "float"));
            }
        }
    }
    found
}

/// Findings in one file's text. Test items (`#[cfg(test)]` and what follows it, up to its
/// closing brace or semicolon) and comments are left out. Braces inside strings can end a
/// skipped test item early; the check then reads more, never less.
pub fn scan_text(file: &str, text: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut skipping = false;
    let mut depth = 0i64;
    let mut opened = false;
    for (n, line) in text.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        if skipping {
            for ch in code.chars() {
                match ch {
                    '{' => {
                        depth += 1;
                        opened = true;
                    }
                    '}' => depth -= 1,
                    _ => {}
                }
            }
            if (opened && depth <= 0) || (!opened && code.trim_end().ends_with(';')) {
                skipping = false;
            }
            continue;
        }
        if code.trim_start().starts_with("#[cfg(test)]") {
            skipping = true;
            depth = 0;
            opened = false;
            continue;
        }
        for (token, class) in tokens_in(code) {
            out.push(Finding {
                file: file.to_string(),
                line: n + 1,
                token,
                class: class.to_string(),
                fix: fix_for(class).to_string(),
            });
        }
    }
    out
}

fn source_check(agent: &mut Agent, input: SourceInput) -> Result<SourceOutput, Errors> {
    let text = crate::read_text(&agent.resolve(&input.config)?, &input.config)?;
    let config: SourceConfig = parse(&text, &input.config)?;
    if config.format != "marionette.determinism-source" {
        return Err(bad(
            format!("{} has format `{}`", input.config, config.format),
            "the file starts {\"format\": \"marionette.determinism-source\", ...}",
        ));
    }
    let root = agent.root().to_path_buf();
    let mut files = Vec::new();
    for d in &config.dirs {
        let dir = agent.resolve(d)?;
        if !dir.is_dir() {
            return Err(bad(
                format!("{}: `{d}` is not a folder", input.config),
                "list folders of simulation source, relative to the project root",
            ));
        }
        rust_files(&dir, &mut files);
    }
    let mut used = vec![false; config.allow.len()];
    let mut findings = Vec::new();
    for path in &files {
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        for f in scan_text(&rel, &text) {
            let allowed = config
                .allow
                .iter()
                .position(|a| a.file == f.file && a.token == f.token);
            match allowed {
                Some(i) => used[i] = true,
                None => findings.push(f),
            }
        }
    }
    let stale = config
        .allow
        .iter()
        .zip(&used)
        .filter(|(_, u)| !**u)
        .map(|(a, _)| format!("{} {}", a.file, a.token))
        .collect();
    let total = findings.len();
    findings.truncate(input.limit);
    Ok(SourceOutput {
        ok: total == 0,
        files: files.len(),
        total,
        findings,
        stale,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_planted_sin_is_found_and_test_code_is_not() {
        let text = "fn step(q: &mut Query<&mut Spin>) {\n    for mut s in q { s.y = s.a.sin(); }\n}\n\
                    #[cfg(test)]\nmod tests {\n    fn t() { let _ = 1.0f32.cos(); }\n}\n\
                    fn after() { let _ = f64::exp(1.0); } // a .tan( in a comment\n";
        let f = scan_text("x.rs", text);
        let got: Vec<(usize, &str)> = f.iter().map(|f| (f.line, f.token.as_str())).collect();
        assert_eq!(got, vec![(2, ".sin("), (8, "f64::exp(")]);
        assert_eq!(f[0].class, "float");
    }

    #[test]
    fn hash_prefixes_are_read_by_tick() {
        let r = TraceRun {
            name: "a".into(),
            scene: "a".into(),
            seed: 0,
            input: None,
            start: 10,
            ticks: 1,
            every: 1,
            hash: String::new(),
            hashes: format!("{}{}", "0".repeat(16), "1".repeat(16)),
            snapshots: Vec::new(),
        };
        assert_eq!(r.hash_at(10), Some("0000000000000000"));
        assert_eq!(r.hash_at(11), Some("1111111111111111"));
        assert_eq!(r.hash_at(12), None);
        assert_eq!(r.hash_at(9), None);
        assert!(same_hash(&format!("{}ff", "1".repeat(16)), r.hash_at(11)));
        assert!(!same_hash("11", Some("11")));
        let coarse = TraceRun {
            every: 5,
            ticks: 10,
            hashes: format!("{}{}{}", "0".repeat(16), "1".repeat(16), "2".repeat(16)),
            ..r
        };
        assert_eq!(coarse.hash_at(15), Some("1111111111111111"));
        assert_eq!(coarse.hash_at(20), Some("2222222222222222"));
        assert_eq!(coarse.hash_at(12), None);
    }
}
