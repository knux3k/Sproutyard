//! `observe_profile` (TLS-3, decisions 0633 and 0634): where a tick's time goes, as data.
//!
//! The recording itself lives in the simulation (`engine_core::profile`); this file turns it
//! on for a session or a scene run and answers with the costliest systems, the slowest ticks,
//! stage shares, allocations, hitches and the last screenshot's render passes. With `trace`
//! it also writes a trace-event JSON file for people (Perfetto, `chrome://tracing`).

use crate::observe::WorldTarget;
use crate::{Agent, Op, op};
use engine_core::profile::{HitchKind, ProfileSettings, Profiler, STAGE_NAMES};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub(crate) fn op_profile() -> Op {
    op(
        "observe_profile",
        "Where tick time goes (decision 0633): costliest systems, slowest ticks with what was slow, \
         stage shares, allocations per tick, hitches, render passes. A session records after \
         `start: true` (`false` stops); a `scene` records its `ticks`. `trace` writes a trace file.",
        false,
        profile,
    )
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    /// Session: start a new recording (true) or stop (false).
    pub start: Option<bool>,
    /// Ticks kept (default 600, at most 3600).
    pub ring: Option<u32>,
    /// Tick budget in ms (default: the tick length); ticks over twice it are hitches.
    pub budget_ms: Option<f64>,
    /// Ticks to report (default: all kept).
    pub from_tick: Option<u64>,
    pub to_tick: Option<u64>,
    /// Systems listed (default 5, at most 12).
    pub top: Option<usize>,
    /// Trace file to write (`.json`, under the project).
    pub trace: Option<String>,
}

#[derive(Serialize, JsonSchema, Default)]
pub struct ProfileOutput {
    pub recording: bool,
    pub ticks: u32,
    pub from_tick: u64,
    pub to_tick: u64,
    pub tick_ms_avg: f64,
    pub tick_ms_max: f64,
    pub tick_budget_ms: f64,
    /// Stages with time, in tick order: ms per tick and share of the measured time.
    pub stages: Vec<StageOut>,
    /// Costliest systems, named `module:stage#n`.
    pub top_systems: Vec<SystemOut>,
    /// Slowest ticks, with their three slowest systems.
    pub worst_ticks: Vec<WorstOut>,
    /// Absent when the binary does not count allocations.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allocs_per_tick: Option<AllocsOut>,
    /// Newest kept ticks or frames past twice their budget, at most 4.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hitches: Vec<HitchOut>,
    /// GPU ms per pass of the session's last screenshot (where the device times passes).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub render_passes: Vec<PassOut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct StageOut {
    pub stage: &'static str,
    pub ms: f64,
    pub share: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct SystemOut {
    pub name: String,
    pub ms_avg: f64,
    pub ms_max: f64,
    pub share: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct WorstOut {
    pub tick: u64,
    pub ms: f64,
    pub allocs: u64,
    pub slow: Vec<SlowOut>,
}

#[derive(Serialize, JsonSchema)]
pub struct SlowOut {
    pub name: String,
    pub ms: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct AllocsOut {
    pub avg: f64,
    pub max: u64,
}

#[derive(Serialize, JsonSchema)]
pub struct HitchOut {
    /// `tick` or `frame`.
    pub kind: &'static str,
    pub tick: u64,
    pub ms: f64,
    /// Slowest systems of a tick hitch.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub slow: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct PassOut {
    pub pass: &'static str,
    pub ms: f64,
}

/// Longest system name in an answer; names are `module:stage#n`, so this cuts only long
/// module names or bevy's own names.
const NAME_CHARS: usize = 48;
const TOP_DEFAULT: usize = 5;
const TOP_MAX: usize = 12;
const WORST: usize = 3;
const HITCHES: usize = 4;

fn settings(input: &ProfileInput) -> ProfileSettings {
    ProfileSettings {
        ring: input.ring.unwrap_or(engine_core::profile::RING_DEFAULT),
        tick_budget_ms: input.budget_ms.filter(|b| *b > 0.0),
        ..ProfileSettings::default()
    }
}

fn profile(agent: &mut Agent, input: ProfileInput) -> Result<ProfileOutput, Errors> {
    let trace = trace_path(agent, &input)?;
    match (&input.target.session, &input.target.scene) {
        (Some(id), None) => {
            let s = crate::session::get_mut(agent, id)?;
            match input.start {
                Some(true) => {
                    s.sim.profile_start(settings(&input));
                    // Screenshots from now on time their passes (render_passes).
                    if let Some(view) = s.view.as_mut() {
                        view.set_pass_timing(true);
                    }
                    s.log("profile", "recording started".into());
                }
                Some(false) => s.sim.profile_stop(),
                None => {}
            }
            let passes = s
                .view
                .as_ref()
                .map(|v| v.last_passes.clone())
                .unwrap_or_default();
            let mut out = answer(s.sim.profile(), &input, passes);
            // The trace is built before the file path is resolved: both need the agent.
            let text = trace.as_ref().and(s.sim.profile()).map(Profiler::trace_json);
            if let (Some(path), Some(text)) = (&trace, text) {
                write_text(agent, path, &text)?;
                out.trace = Some(path.clone());
            }
            Ok(out)
        }
        (None, Some(scene)) => {
            let mut sim = crate::project::load_sim(agent, scene, input.target.seed)?;
            crate::engine::feed(agent, &mut sim, input.target.input.as_deref(), &[])?;
            sim.profile_start(settings(&input));
            sim.run(input.target.ticks);
            let mut out = answer(sim.profile(), &input, Vec::new());
            if let (Some(path), Some(p)) = (&trace, sim.profile()) {
                write_trace(agent, path, p)?;
                out.trace = Some(path.clone());
            }
            Ok(out)
        }
        _ => Err(Diagnostic::error(
            crate::codes::TARGET,
            "observe_profile needs exactly one of `session` and `scene`",
        )
        .fix("pass `session` (with `start: true` first), or `scene` with `ticks`")
        .into()),
    }
}

fn trace_path(agent: &Agent, input: &ProfileInput) -> Result<Option<String>, Errors> {
    let Some(path) = &input.trace else { return Ok(None) };
    let inside = !Path::new(path).is_absolute() && path.replace('\\', "/").starts_with(".sproutyard/");
    if agent.read_only() && !inside {
        return Err(Diagnostic::error(
            crate::codes::READ_ONLY,
            "in read-only mode trace files may only be written under .sproutyard/",
        )
        .fix("write the trace under .sproutyard/, e.g. .sproutyard/traces/run.json")
        .into());
    }
    Ok(Some(path.clone()))
}

/// Writes `p` as a trace-event file at `shown` (relative to the project root).
pub(crate) fn write_trace(agent: &Agent, shown: &str, p: &Profiler) -> Result<(), Errors> {
    write_text(agent, shown, &p.trace_json())
}

fn write_text(agent: &Agent, shown: &str, text: &str) -> Result<(), Errors> {
    let path = agent.resolve(shown)?;
    crate::write_atomic(&path, shown, text.as_bytes())
}

fn cut(name: &str) -> String {
    match name.char_indices().nth(NAME_CHARS) {
        Some((i, _)) => format!("{}~", &name[..i]),
        None => name.to_string(),
    }
}

fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn answer(p: Option<&Profiler>, input: &ProfileInput, passes: Vec<(&'static str, f64)>) -> ProfileOutput {
    let Some(p) = p else {
        return ProfileOutput::default();
    };
    let top = input.top.unwrap_or(TOP_DEFAULT).min(TOP_MAX);
    let r = p.report(input.from_tick, input.to_tick, top, WORST);
    let name = |i: u32| cut(p.names().get(i as usize).map_or("?", String::as_str));
    let counted = engine_host::alloc::stats().total_allocs > 0;
    ProfileOutput {
        recording: p.is_on(),
        ticks: r.ticks,
        from_tick: r.from_tick,
        to_tick: r.to_tick,
        tick_ms_avg: r3(r.tick_ms_avg),
        tick_ms_max: r3(r.tick_ms_max),
        tick_budget_ms: r3(r.tick_budget_ms),
        stages: STAGE_NAMES
            .iter()
            .enumerate()
            .filter(|(i, _)| r.stages_ms[*i] > 0.0)
            .map(|(i, s)| StageOut {
                stage: s,
                ms: r3(r.stages_ms[i]),
                share: r3(r.stage_share[i]),
            })
            .collect(),
        top_systems: r
            .top_systems
            .iter()
            .map(|s| SystemOut {
                name: name(s.index),
                ms_avg: r3(s.ms_avg),
                ms_max: r3(s.ms_max),
                share: r3(s.share),
            })
            .collect(),
        worst_ticks: r
            .worst_ticks
            .iter()
            .map(|w| WorstOut {
                tick: w.tick,
                ms: r3(w.ms),
                allocs: w.allocs,
                slow: w
                    .top
                    .iter()
                    .map(|(i, ms)| SlowOut { name: name(*i), ms: r3(*ms) })
                    .collect(),
            })
            .collect(),
        allocs_per_tick: counted.then(|| AllocsOut {
            avg: (r.allocs_avg * 10.0).round() / 10.0,
            max: r.allocs_max,
        }),
        hitches: {
            let all: Vec<_> = p.hitches().collect();
            all[all.len().saturating_sub(HITCHES)..]
                .iter()
                .map(|h| HitchOut {
                    kind: match h.kind {
                        HitchKind::Tick => "tick",
                        HitchKind::Frame => "frame",
                    },
                    tick: h.tick,
                    ms: r3(h.ms),
                    slow: h.top.iter().map(|(i, _)| name(*i)).collect(),
                })
                .collect()
        },
        render_passes: passes
            .into_iter()
            .map(|(pass, ms)| PassOut { pass, ms: r3(ms) })
            .collect(),
        trace: None,
    }
}
