//! Finding what differs between two runs (decision 0637, package TLS-5): `state_hashes` (a
//! hash per component type), `state_diff` (the first differences between two snapshots) and
//! `state_bisect` (the first tick where two runs differ, with the diff at that tick and the
//! module that owns each differing type).
//!
//! These read states; they never change a live session. `state_bisect` runs its own fresh
//! simulations, so a session it starts from keeps its tick and hash.

use crate::determinism::{self, TraceRun};
use crate::{Agent, Op, codes, op};
use marionette_core::state_diff::{self, StateDiff};
use marionette_core::{Diagnostic, Errors, Sim, SimSnapshot};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "state_hashes",
            "A hash per component and resource type of a state (live session, session snapshot, save slot or scene file), so a diff can start from the types that differ.",
            false,
            hashes,
        ),
        op(
            "state_diff",
            "The first differences between two states (entity, component, field, both values, in a stable order, with counts per type) and the module that owns each differing type.",
            false,
            diff,
        ),
        op(
            "state_bisect",
            "Run two runs that should agree and find the first tick where their states differ; returns the diff at that tick and the owning module. Starts from a scene or from a live session's current state.",
            false,
            bisect,
        ),
    ]
}

/// Where a state comes from. Give exactly one of `session`, `save` or `scene`.
#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// A live session. Its current state, or the snapshot named by `snapshot`.
    pub session: Option<String>,
    /// With `session`: a name given to `session_snapshot`.
    pub snapshot: Option<String>,
    /// A save slot name (needs the `save` feature), read from `dir`.
    pub save: Option<String>,
    /// With `save`: the saves folder (default `saves`).
    pub dir: Option<String>,
    /// A scene file, compared as it is written (tick 0, no module state).
    pub scene: Option<String>,
}

fn bad(message: impl Into<String>, fix: &str) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, message).fix(fix).into()
}

/// The snapshot a source names.
fn snapshot_of(agent: &mut Agent, src: &Source) -> Result<SimSnapshot, Errors> {
    let given = [src.session.is_some(), src.save.is_some(), src.scene.is_some()]
        .iter()
        .filter(|g| **g)
        .count();
    if given != 1 {
        return Err(bad(
            "a state source needs exactly one of `session`, `save` or `scene`",
            "name one, for example {\"session\": \"s1\"}",
        ));
    }
    if let Some(id) = &src.session {
        let s = crate::session::get_mut(agent, id)?;
        let Some(name) = &src.snapshot else {
            return Ok(s.sim.save_state());
        };
        let Some(snap) = s.snapshots.get(name) else {
            let names: Vec<&str> = s.snapshots.keys().map(String::as_str).collect();
            return Err(
                Diagnostic::error(codes::NOT_FOUND, format!("no snapshot `{name}`"))
                    .fix(format!("snapshots: {}", names.join(", ")))
                    .into(),
            );
        };
        return Ok(snap.clone()); // the session keeps its copy
    }
    if let Some(slot) = &src.save {
        return from_save(agent, slot, src.dir.as_deref().unwrap_or("saves"));
    }
    let scene = src.scene.as_deref().unwrap_or_default();
    let text = crate::read_text(&agent.resolve(scene)?, scene)?;
    Ok(SimSnapshot {
        scene: text,
        tick: 0,
        rng: 0,
        modules: BTreeMap::new(),
    })
}

#[cfg(feature = "save")]
fn from_save(agent: &Agent, slot: &str, dir: &str) -> Result<SimSnapshot, Errors> {
    let store = marionette_save::SaveStore::open(agent.resolve(dir)?)?;
    let (file, _) = store.read(slot)?;
    let names: Vec<&'static str> = agent.engine.modules().iter().map(|m| m.name()).collect();
    Ok(file.into_snapshot(&names)?.0)
}

#[cfg(not(feature = "save"))]
fn from_save(_: &Agent, _: &str, _: &str) -> Result<SimSnapshot, Errors> {
    Err(bad(
        "this build has no save files",
        "build marionette-agent with the `save` feature, or use `session` or `scene`",
    ))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HashesInput {
    #[serde(flatten)]
    pub source: Source,
}

#[derive(Serialize, JsonSchema)]
pub struct HashesOutput {
    pub tick: u64,
    /// One entry per type: `name`, `kind`, `count`, `hash`.
    pub types: serde_json::Value,
}

fn hashes(agent: &mut Agent, input: HashesInput) -> Result<HashesOutput, Errors> {
    let snap = snapshot_of(agent, &input.source)?;
    Ok(HashesOutput {
        tick: snap.tick,
        types: to_json(&state_diff::type_hashes(&snap)?)?,
    })
}

fn default_limit() -> usize {
    8
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiffInput {
    pub a: Source,
    pub b: Source,
    /// Differences to list (default 8). Counts cover all of them.
    #[serde(default = "default_limit")]
    pub limit: usize,
}

#[derive(Serialize, JsonSchema)]
pub struct DiffOutput {
    /// `equal`, `tick_a`, `tick_b`, `total`, `differences` (entity, name, component, field, a,
    /// b), `per_type` (instances and fields per type) and `modules` (module state that differs).
    pub diff: serde_json::Value,
    /// Module that registers each differing type (`core` for built-in types).
    pub owners: BTreeMap<String, String>,
}

/// The module that owns each type in `diff.per_type`.
fn owners_of(agent: &Agent, diff: &StateDiff) -> BTreeMap<String, String> {
    let all = state_diff::owners(&agent.engine.modules());
    diff.per_type
        .keys()
        .filter_map(|t| all.get(t).map(|m| (t.clone(), (*m).to_string())))
        .collect()
}

fn diff(agent: &mut Agent, input: DiffInput) -> Result<DiffOutput, Errors> {
    let a = snapshot_of(agent, &input.a)?;
    let b = snapshot_of(agent, &input.b)?;
    let d = state_diff::diff(&a, &b, input.limit)?;
    diff_output(agent, d)
}

fn diff_output(agent: &Agent, d: StateDiff) -> Result<DiffOutput, Errors> {
    Ok(DiffOutput {
        owners: owners_of(agent, &d),
        diff: to_json(&d)?,
    })
}

fn to_json<T: Serialize>(v: &T) -> Result<serde_json::Value, Errors> {
    serde_json::to_value(v).map_err(|e| {
        Diagnostic::error(codes::INTERNAL, format!("cannot serialize a state report: {e}")).into()
    })
}

/// One of the two runs. Give `scene` (a fresh run) or `session` (start from that session's
/// current state, which the search does not change). As `b` only: `trace` and `name`, a run
/// another build or machine recorded with `state_hashset` (decision 0647).
#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub scene: Option<String>,
    #[serde(default)]
    pub seed: u64,
    /// Scripted input or a recording, as for `session_start`.
    pub input: Option<String>,
    pub session: Option<String>,
    /// A hash trace file written by `state_hashset` with `out`.
    pub trace: Option<String>,
    /// With `trace`: the run in it.
    pub name: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BisectInput {
    pub a: Run,
    pub b: Run,
    /// Ticks to run past the start. The runs are compared at the end and at the start.
    pub ticks: u64,
    /// Differences to list at the first different tick (default 8).
    #[serde(default = "default_limit")]
    pub limit: usize,
}

#[derive(Serialize, JsonSchema)]
pub struct BisectOutput {
    /// False when the runs agree after `ticks`.
    pub differ: bool,
    /// The tick count after the first step whose result differs (the start tick when the runs
    /// already differ there).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_tick: Option<u64>,
    /// The last tick count at which they agreed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_equal_tick: Option<u64>,
    /// Ticks simulated in all, per run (the search cost).
    pub ticks_run: u64,
    /// Against a trace that records every N ticks (N above 1): N. The first different tick
    /// then lies after `last_equal_tick` and at or before `first_tick`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recorded_every: Option<u64>,
    /// The differences at `first_tick`, with the owning module of each type.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff: Option<DiffOutput>,
}

/// A fresh simulation for a run, at the run's start tick.
fn start(agent: &mut Agent, run: &Run) -> Result<Sim, Errors> {
    match (&run.scene, &run.session) {
        (Some(scene), None) => {
            let mut sim = agent.load_sim(scene, run.seed)?;
            crate::engine::feed(agent, &mut sim, run.input.as_deref(), &[])?;
            Ok(sim)
        }
        (None, Some(id)) => {
            let s = crate::session::get_mut(agent, id)?;
            let (scene, seed, snap) = (s.scene.clone(), s.seed, s.sim.save_state());
            let mut sim = agent.load_sim(&scene, seed)?;
            sim.restore(&snap)?;
            Ok(sim)
        }
        _ => Err(bad(
            "a run needs exactly one of `scene` or `session`",
            "for example {\"scene\": \"drift.scene.json\", \"seed\": 1}",
        )),
    }
}

/// True when both simulations hash the same.
fn agree(a: &mut Sim, b: &mut Sim) -> bool {
    a.state_hash() == b.state_hash()
}

fn bisect(agent: &mut Agent, input: BisectInput) -> Result<BisectOutput, Errors> {
    if input.a.trace.is_some() {
        return Err(bad(
            "a recorded run can only be `b`",
            "give this build's run as `a` (scene or session) and the trace as `b`",
        ));
    }
    if let Some(file) = &input.b.trace {
        let Some(name) = &input.b.name else {
            return Err(bad(
                "`trace` needs `name`, the run in the trace",
                "for example {\"trace\": \"other.json\", \"name\": \"drift\"}",
            ));
        };
        let rec = determinism::run_of(determinism::load_trace(agent, file)?, file, name)?;
        return bisect_recorded(agent, &input.a, &rec, input.ticks, input.limit);
    }
    let mut a = start(agent, &input.a)?;
    let mut b = start(agent, &input.b)?;
    if a.tick() != b.tick() {
        return Err(bad(
            format!("the runs start at ticks {} and {}", a.tick(), b.tick()),
            "start both from the same tick",
        ));
    }
    let mut lo = a.tick();
    let mut hi = lo + input.ticks;
    let finish = |agent: &Agent,
                  a: &mut Sim,
                  b: &mut Sim,
                  first: u64,
                  last: Option<u64>,
                  ran: u64|
     -> Result<BisectOutput, Errors> {
        let d = state_diff::diff(&a.save_state(), &b.save_state(), input.limit)?;
        Ok(BisectOutput {
            differ: true,
            first_tick: Some(first),
            last_equal_tick: last,
            ticks_run: ran,
            recorded_every: None,
            diff: Some(diff_output(agent, d)?),
        })
    };
    if !agree(&mut a, &mut b) {
        return finish(agent, &mut a, &mut b, lo, None, 0);
    }
    let (mut lo_a, mut lo_b) = (a.save_state(), b.save_state());
    a.run(input.ticks);
    b.run(input.ticks);
    let mut ran = input.ticks;
    if agree(&mut a, &mut b) {
        return Ok(BisectOutput {
            differ: false,
            first_tick: None,
            last_equal_tick: Some(hi),
            ticks_run: ran,
            recorded_every: None,
            diff: None,
        });
    }
    // Invariant: the runs agree at `lo` and differ at `hi`. It assumes a difference, once
    // made, stays visible, which holds for state that keeps growing apart.
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        a.restore(&lo_a)?;
        b.restore(&lo_b)?;
        a.run(mid - lo);
        b.run(mid - lo);
        ran += mid - lo;
        if agree(&mut a, &mut b) {
            lo = mid;
            lo_a = a.save_state();
            lo_b = b.save_state();
        } else {
            hi = mid;
        }
    }
    a.restore(&lo_a)?;
    b.restore(&lo_b)?;
    a.run(1);
    b.run(1);
    ran += 1;
    finish(agent, &mut a, &mut b, hi, Some(lo), ran)
}

/// `state_bisect` of a live run against a run another build recorded (decision 0647). The
/// trace holds a hash prefix every `every` ticks, so the search compares this run's state with
/// the recorded hash at each probe instead of running a second simulation, and probes only
/// recorded ticks. The diff needs the other build's state at the first different tick: it is
/// there when that build kept it (`explain`). Module state is left out on both sides, as a
/// trace does not carry it.
pub(crate) fn bisect_recorded(
    agent: &mut Agent,
    run: &Run,
    rec: &TraceRun,
    ticks: u64,
    limit: usize,
) -> Result<BisectOutput, Errors> {
    let mut a = start(agent, run)?;
    if a.tick() != rec.start {
        return Err(bad(
            format!(
                "the run starts at tick {} and the trace at {}",
                a.tick(),
                rec.start
            ),
            "start both from the same tick",
        ));
    }
    let step = rec.every.max(1);
    let mut lo = a.tick();
    let mut hi = lo + ticks.min(rec.ticks);
    let every = (step > 1).then_some(step);
    let finish = |agent: &Agent, a: &mut Sim, first: u64, last: Option<u64>, ran: u64| {
        let diff = match rec.snapshot_at(first) {
            Some(s) => {
                let mut mine = a.save_state();
                mine.modules.clear(); // the other side carries none
                let theirs = SimSnapshot {
                    scene: s.scene.clone(), // the trace keeps its copy
                    tick: s.tick,
                    rng: s.rng,
                    modules: BTreeMap::new(),
                };
                Some(diff_output(agent, state_diff::diff(&mine, &theirs, limit)?)?)
            }
            None => None,
        };
        Ok::<_, Errors>(BisectOutput {
            differ: true,
            first_tick: Some(first),
            last_equal_tick: last,
            ticks_run: ran,
            recorded_every: every,
            diff,
        })
    };
    if !determinism::same_hash(&a.state_hash(), rec.hash_at(lo)) {
        return finish(agent, &mut a, lo, None, 0);
    }
    let mut lo_a = a.save_state();
    a.run(hi - lo);
    let mut ran = hi - lo;
    if determinism::same_hash(&a.state_hash(), rec.hash_at(hi)) {
        return Ok(BisectOutput {
            differ: false,
            first_tick: None,
            last_equal_tick: Some(hi),
            ticks_run: ran,
            recorded_every: every,
            diff: None,
        });
    }
    // Invariant: this run matches the trace at `lo` and not at `hi`, both recorded ticks
    // (`hi` is the run's last tick, which a trace always records).
    while hi - lo > step {
        let mid = lo + (hi - lo) / step / 2 * step;
        a.restore(&lo_a)?;
        a.run(mid - lo);
        ran += mid - lo;
        if determinism::same_hash(&a.state_hash(), rec.hash_at(mid)) {
            lo = mid;
            lo_a = a.save_state();
        } else {
            hi = mid;
        }
    }
    a.restore(&lo_a)?;
    a.run(hi - lo);
    ran += hi - lo;
    finish(agent, &mut a, hi, Some(lo), ran)
}
