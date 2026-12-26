//! Scenario tests: a scene, a seed, a number of ticks, assertions on the resulting world and an
//! optional reference image. Results are data (pass/fail per assertion), never a panic.
//!
//! File format (`tests/*.test.json`; paths are relative to the project root):
//!
//! ```json
//! {
//!   "scene": "scenes/main.scene.json", "seed": 1, "ticks": 60,
//!   "assertions": [
//!     { "count": { "with": ["Camera"], "equals": 1 } },
//!     { "field": { "entity": 4, "path": "Position.x", "op": "gt", "value": 0 } },
//!     { "state_hash": "…" }
//!   ],
//!   "image": { "reference": "tests/main.png", "camera": 1, "size": "320x180" }
//! }
//! ```

use crate::observe::{CompareOp, Predicate, holds, lookup, matching, parse_size, render_pixels};
use crate::project::{find_files, rel};
use crate::{Agent, Op, codes, op, read_text};
use engine_core::{Diagnostic, Errors, EventLog};
use engine_render::assets::decode_png;
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "test_run",
        "Run scenario tests: every *.test.json under `path` (default `tests`), or one inline `scenario`. \
         Returns pass/fail per assertion as data.",
        false,
        run,
    )]
}

#[derive(Deserialize, JsonSchema, Clone, Debug)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Assertion {
    /// A value inside one entity's component.
    Field {
        entity: u64,
        path: String,
        op: CompareOp,
        #[serde(default)]
        value: Value,
    },
    /// How many entities match a query.
    Count {
        #[serde(default)]
        with: Vec<String>,
        #[serde(default, rename = "where")]
        predicates: Vec<Predicate>,
        equals: usize,
    },
    /// The exact state hash after `ticks`.
    StateHash(String),
    /// The offline mixdown of the run (decision 0495; needs the `audio` feature): an onset
    /// within `within` ticks (default 2) of `onset_tick`, peak at most `peak_at_most`, at most
    /// `clicks_at_most` clicks and `clipped_at_most` clipped samples. Any of them may be left out.
    Audio {
        onset_tick: Option<u64>,
        within: Option<u64>,
        peak_at_most: Option<f32>,
        clicks_at_most: Option<usize>,
        clipped_at_most: Option<usize>,
    },
    /// An engine event happened (`kind` such as `sound`, `jump`, `collision_started`, or a
    /// script's `engine.emit` kind), optionally at `tick`, for `entity`, and for sounds with
    /// this `sound`; `at_least` / `at_most` bound how many times.
    Event {
        kind: String,
        tick: Option<u64>,
        entity: Option<u64>,
        sound: Option<String>,
        /// At least this many matching events (default 1, or 0 when `at_most` is given).
        at_least: Option<usize>,
        /// At most this many matching events (`0`: it never happened).
        at_most: Option<usize>,
    },
}

#[derive(Deserialize, JsonSchema, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct ImageCheck {
    /// Reference PNG (relative to the project root).
    pub reference: String,
    pub camera: Option<u64>,
    /// Default 320x180.
    pub size: Option<String>,
    /// Default 4.
    pub msaa: Option<u32>,
}

#[derive(Deserialize, JsonSchema, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub scene: String,
    #[serde(default)]
    pub seed: u64,
    #[serde(default)]
    pub ticks: u64,
    #[serde(default)]
    pub assertions: Vec<Assertion>,
    pub image: Option<ImageCheck>,
    /// Scripted input or a recording to replay (relative to the project root).
    pub input: Option<String>,
    /// Save folder, as in `scene_run`.
    pub saves: Option<String>,
}

pub(crate) fn load_file(agent: &Agent, path: &Path, shown: &str) -> Result<Scenario, Errors> {
    load_migrated(agent, path, shown).map(|(s, _)| s)
}

/// A scenario file read through the migration steps (decision 0696): old component names
/// in `with`, `where` and `field` are read as their replacements.
pub(crate) fn load_migrated(
    agent: &Agent,
    path: &Path,
    shown: &str,
) -> Result<(Scenario, engine_core::migrate::Applied), Errors> {
    let text = read_text(path, shown)?;
    let bad = |e: serde_json::Error| {
        Errors::from(
            Diagnostic::error(codes::BAD_INPUT, format!("invalid scenario: {e}"))
                .file(shown)
                .at(Some(e.line()), Some(e.column()))
                .fix("see the `scenario` part of test_run's input schema"),
        )
    };
    let mut doc: Value = serde_json::from_str(&text).map_err(bad)?;
    let applied = engine_core::migrate::apply(
        engine_core::migrate::FileKind::Test,
        &mut doc,
        &agent.registry().migrations(),
        false,
    );
    // Line numbers of a shape error are lost after a step changed the document; the
    // message still names the field.
    Ok((serde_json::from_value(doc).map_err(bad)?, applied))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunInput {
    /// A *.test.json file or a directory to search (default `tests`).
    pub path: Option<String>,
    /// Run this scenario instead of files.
    pub scenario: Option<Scenario>,
}

#[derive(Serialize, JsonSchema)]
pub struct AssertionResult {
    pub index: usize,
    pub passed: bool,
    pub message: String,
}

#[derive(Serialize, JsonSchema)]
pub struct ImageResult {
    pub passed: bool,
    pub max: u8,
    pub mean: f64,
    pub over_threshold: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct ScenarioResult {
    pub name: String,
    pub passed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_hash: Option<String>,
    pub assertions: Vec<AssertionResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<ImageResult>,
    /// Why the scenario could not run at all (invalid scene, missing file...).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Vec<Value>>")]
    pub errors: Option<Errors>,
}

#[derive(Serialize, JsonSchema)]
pub struct RunOutput {
    pub passed: usize,
    pub failed: usize,
    pub results: Vec<ScenarioResult>,
}

fn run(agent: &mut Agent, input: RunInput) -> Result<RunOutput, Errors> {
    let mut list: Vec<(String, Result<Scenario, Errors>)> = Vec::new();
    if let Some(s) = input.scenario {
        list.push(("inline".into(), Ok(s)));
    } else {
        let given = input.path.unwrap_or_else(|| "tests".into());
        let p = agent.resolve(&given)?;
        let files = if p.is_dir() {
            find_files(&p, ".test.json")
        } else {
            vec![p]
        };
        if files.is_empty() {
            return Err(
                Diagnostic::error(codes::NOT_FOUND, format!("no *.test.json files under `{given}`"))
                    .fix("add a scenario file, or pass `scenario` inline")
                    .into(),
            );
        }
        for f in files {
            let shown = rel(agent, &f);
            list.push((shown.clone(), load_file(agent, &f, &shown)));
        }
    }
    let results: Vec<ScenarioResult> = list
        .into_iter()
        .map(|(name, s)| match s.and_then(|s| run_one(agent, &s)) {
            Ok((state_hash, assertions, image)) => ScenarioResult {
                passed: assertions.iter().all(|a| a.passed) && image.as_ref().is_none_or(|i| i.passed),
                name,
                state_hash: Some(state_hash),
                assertions,
                image,
                errors: None,
            },
            Err(e) => ScenarioResult {
                name,
                passed: false,
                state_hash: None,
                assertions: Vec::new(),
                image: None,
                errors: Some(e),
            },
        })
        .collect();
    let passed = results.iter().filter(|r| r.passed).count();
    Ok(RunOutput {
        failed: results.len() - passed,
        passed,
        results,
    })
}

/// Runs every scenario under `tests`: (passed, failed). A project without tests is (0, 0).
pub(crate) fn run_project_tests(agent: &mut Agent) -> (usize, usize) {
    match run(
        agent,
        RunInput {
            path: None,
            scenario: None,
        },
    ) {
        Ok(out) => (out.passed, out.failed),
        // No test files at all is no test; any other error is a test that did not run.
        Err(e) if e.0.iter().all(|d| d.code == codes::NOT_FOUND) => (0, 0),
        Err(_) => (0, 1),
    }
}

type Outcome = (String, Vec<AssertionResult>, Option<ImageResult>);

/// Matching events per `Event` assertion, counted from the log after each tick.
struct Tally {
    /// Absolute log position read up to.
    read: u64,
    /// Count per assertion index (zero for assertions that are not `Event`).
    counts: Vec<usize>,
    /// Events dropped from the log before they were read.
    missed: u64,
    /// The latest tick a missed event can have had.
    missed_through: Option<u64>,
}

impl Tally {
    /// Starts after what the log already holds: events from before the run (loading,
    /// input) count as the old check counted them, so they are read on the first tick.
    fn new(log: &EventLog, assertions: usize) -> Self {
        Self {
            read: log.dropped,
            counts: vec![0; assertions],
            missed: 0,
            missed_through: None,
        }
    }

    fn read(&mut self, log: &EventLog, assertions: &[Assertion]) {
        // A restored save forgets events from the back; nothing past the end is re-read.
        self.read = self.read.min(log.end());
        if log.dropped > self.read {
            self.missed += log.dropped - self.read;
            let first_kept = log.events.front().map_or(u64::MAX, |e| e.tick);
            self.missed_through = Some(self.missed_through.map_or(first_kept, |m| m.max(first_kept)));
        }
        for e in log.since(self.read) {
            for (i, a) in assertions.iter().enumerate() {
                if let Assertion::Event {
                    kind,
                    tick,
                    entity,
                    sound,
                    ..
                } = a
                    && &e.kind == kind
                    && tick.is_none_or(|t| e.tick == t)
                    && entity.is_none_or(|id| e.entity == Some(id))
                    && sound.as_ref().is_none_or(|s| e.detail["sound"] == s.as_str())
                {
                    self.counts[i] += 1;
                }
            }
        }
        self.read = log.end();
    }
}

/// What the run sounds like, for `Audio` assertions.
#[cfg(feature = "audio")]
type Heard = engine_audio::MixReport;
#[cfg(not(feature = "audio"))]
type Heard = ();

#[cfg(feature = "audio")]
fn mixdown(sim: &mut engine_core::Sim, ticks: u64) -> Result<Heard, String> {
    let mix = engine_audio::render(sim, ticks, 48_000)?;
    Ok(engine_audio::analyze_mix(&mix.frames, mix.rate, mix.dt, 64))
}

#[cfg(not(feature = "audio"))]
fn mixdown(sim: &mut engine_core::Sim, ticks: u64) -> Result<Heard, String> {
    sim.run(ticks);
    Err("this build leaves out audio (cargo feature `audio`)".into())
}

#[cfg(feature = "audio")]
fn audio_holds(
    r: &Heard,
    onset_tick: Option<u64>,
    within: u64,
    peak_at_most: Option<f32>,
    clicks_at_most: Option<usize>,
    clipped_at_most: Option<usize>,
) -> (bool, String) {
    let peak = r.left.peak.max(r.right.peak);
    let near = onset_tick.map(|t| r.onsets.iter().find(|o| o.tick.abs_diff(t) <= within));
    let ok = near.is_none_or(|n| n.is_some())
        && peak_at_most.is_none_or(|p| peak <= p)
        && clicks_at_most.is_none_or(|c| r.clicks <= c)
        && clipped_at_most.is_none_or(|c| r.clipped <= c);
    let ticks: Vec<u64> = r.onsets.iter().map(|o| o.tick).collect();
    (
        ok,
        format!(
            "onsets at ticks {ticks:?}, peak {peak}, {} clicks, {} clipped",
            r.clicks, r.clipped
        ),
    )
}

#[cfg(not(feature = "audio"))]
fn audio_holds(
    _: &Heard,
    _: Option<u64>,
    _: u64,
    _: Option<f32>,
    _: Option<usize>,
    _: Option<usize>,
) -> (bool, String) {
    (
        false,
        "this build leaves out audio (cargo feature `audio`)".into(),
    )
}

fn run_one(agent: &mut Agent, s: &Scenario) -> Result<Outcome, Errors> {
    if s.assertions.is_empty() && s.image.is_none() {
        return Err(Diagnostic::error(
            codes::BAD_INPUT,
            "the scenario has no assertions and no image, so it cannot fail",
        )
        .fix("add an assertion, such as a `state_hash` or a `count`")
        .into());
    }
    let mut sim = crate::project::load_sim(agent, &s.scene, s.seed)?;
    // The world's own registry, so a game's declared components count (as observe_query).
    for a in &s.assertions {
        if let Assertion::Count { with, .. } = a
            && let Some(name) = with
                .iter()
                .find(|n| sim.registry().get(n).is_none() && sim.registry().game().get(n).is_none())
        {
            return Err(Diagnostic::error(
                codes::NOT_FOUND,
                format!("unknown component `{name}` in `count.with`"),
            )
            .component(name.clone())
            .fix("list component names with project_schema")
            .into());
        }
    }
    crate::engine::feed(agent, &mut sim, s.input.as_deref(), &[])?;
    // Events are counted as they happen: the log keeps only the newest, so a long run that
    // made many events could no longer show how many of one kind there were.
    let mut tally = Tally::new(sim.events(), s.assertions.len());
    // With an audio assertion the ticks run inside the mixdown (the same steps, plus sound).
    let audio = s.assertions.iter().any(|a| matches!(a, Assertion::Audio { .. }));
    let heard = if let Some(dir) = &s.saves {
        if audio {
            return Err(Diagnostic::error(
                codes::BAD_INPUT,
                "a scenario with `saves` has no audio assertions",
            )
            .fix("check the sound in a scenario without `saves`")
            .into());
        }
        let mut host = crate::save_host::Saves::open(agent, dir, &mut sim, s.input.is_none())?;
        for _ in 0..s.ticks {
            sim.step();
            host.after_step(&mut sim)?;
            tally.read(sim.events(), &s.assertions);
        }
        host.finish();
        Err(String::new())
    } else if audio {
        mixdown(&mut sim, s.ticks)
    } else {
        for _ in 0..s.ticks {
            sim.step();
            tally.read(sim.events(), &s.assertions);
        }
        Err(String::new())
    };
    // The audio path runs its ticks inside the mixdown: what the log still holds is read now.
    tally.read(sim.events(), &s.assertions);
    let hash = sim.state_hash();
    let scene = sim.snapshot();
    let mut results = Vec::new();
    for (index, a) in s.assertions.iter().enumerate() {
        let (passed, message) = match a {
            Assertion::Field {
                entity,
                path,
                op,
                value,
            } => {
                let actual = scene
                    .entities
                    .iter()
                    .find(|e| e.id == *entity)
                    .and_then(|e| lookup(&e.components, path));
                let ok = holds(actual.as_ref(), *op, value);
                let shown = actual.as_ref().map_or("missing".to_string(), Value::to_string);
                (
                    ok,
                    format!("entity {entity} {path} = {shown}; expected {op:?} {value}"),
                )
            }
            Assertion::Count {
                with,
                predicates,
                equals,
            } => {
                let n = matching(&scene, with, predicates).len();
                (n == *equals, format!("{n} matching entities; expected {equals}"))
            }
            Assertion::Event {
                kind,
                tick,
                at_least,
                at_most,
                ..
            } => {
                let n = tally.counts[index];
                let min = at_least.unwrap_or(if at_most.is_some() { 0 } else { 1 });
                // Events dropped before they were read may have matched: a count under
                // `at_most` is then unknown, unless the tick asked for came after them.
                let unsure =
                    at_most.is_some() && tally.missed_through.is_some_and(|m| tick.is_none_or(|t| t <= m));
                let ok = n >= min && at_most.is_none_or(|m| n <= m) && !unsure;
                let range = match at_most {
                    Some(m) => format!("{min} to {m}"),
                    None => format!("at least {min}"),
                };
                let note = if unsure {
                    format!(
                        " (the event log dropped {} events before they were counted, so the count is unknown)",
                        tally.missed
                    )
                } else {
                    String::new()
                };
                (
                    ok,
                    format!("{n} matching `{kind}` events; expected {range}{note}"),
                )
            }
            Assertion::StateHash(expected) => (
                &hash == expected,
                format!("state hash {hash}; expected {expected}"),
            ),
            Assertion::Audio {
                onset_tick,
                within,
                peak_at_most,
                clicks_at_most,
                clipped_at_most,
            } => match &heard {
                Ok(r) => audio_holds(
                    r,
                    *onset_tick,
                    within.unwrap_or(2),
                    *peak_at_most,
                    *clicks_at_most,
                    *clipped_at_most,
                ),
                Err(m) => (false, m.clone()),
            },
        };
        results.push(AssertionResult {
            index,
            passed,
            message,
        });
    }
    let image = match &s.image {
        None => None,
        Some(img) => {
            let size = parse_size(img.size.as_deref().unwrap_or("320x180"))?;
            let reference_path = agent.resolve(&img.reference)?;
            let bytes = std::fs::read(&reference_path).map_err(|e| {
                Errors::from(
                    Diagnostic::error(
                        codes::NOT_FOUND,
                        format!("cannot read reference {}: {e}", img.reference),
                    )
                    .file(&img.reference)
                    .fix(
                        "save one with observe_screenshot using the same scene, seed, ticks, camera and size",
                    ),
                )
            })?;
            let reference = decode_png(&bytes).map_err(|e| {
                Errors::from(
                    Diagnostic::error(codes::BAD_INPUT, format!("bad reference PNG: {e}"))
                        .file(&img.reference),
                )
            })?;
            if (reference.width, reference.height) != size {
                return Err(Diagnostic::error(
                    codes::BAD_INPUT,
                    format!(
                        "reference is {}x{}, scenario asks for {}x{}",
                        reference.width, reference.height, size.0, size.1
                    ),
                )
                .file(&img.reference)
                .into());
            }
            let (pixels, _, _) =
                render_pixels(agent, &sim, &s.scene, img.camera, size, img.msaa.unwrap_or(4))?;
            let d = diff(&pixels, &reference.rgba, REFERENCE_THRESHOLD);
            Some(ImageResult {
                passed: within_reference_tolerance(&d),
                max: d.max,
                mean: d.mean,
                over_threshold: d.over_threshold,
            })
        }
    };
    Ok((hash, results, image))
}
