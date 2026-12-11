//! Animation graphs (decisions 0451 and 0452, package ANI-2).
//!
//! A graph file (`*.animgraph.json`) is a state machine over named parameters. An entity
//! with [`AnimGraph`] gets its `Animator` (first layer) and `AnimOverlays` (other layers)
//! driven by it: each tick, in `Stage::Effects` before the pose is sampled, [`step`] sets the
//! graph's blend spaces from the parameters, tests each layer's transitions and enters at
//! most one new state per layer through the same `play` and `stop` calls an operation makes.
//!
//! Ownership: a parsed [`Graph`] is immutable and shared (`Arc`) by every entity naming the
//! same file, through the [`Graphs`] resource, which is rebuilt from files at load and is not
//! scene data. What changes per entity lives in its components ([`AnimParams`],
//! [`AnimGraphState`], the `Animator`), so it is saved, hashed and restored with the scene.
//!
//! Evaluation rules (decision 0452), in this order for every entity with a graph, each tick:
//! 1. Every graph blend space moves toward the parameters it reads.
//! 2. Per layer, in file order: if the layer has no current state (new entity, a layer
//!    added to the file) it enters the layer's `start` state with no fade. Otherwise the
//!    transitions are tested in file order, and the first that holds fires; nothing else
//!    is tested on that layer this tick. A transition holds when its `from` is the current
//!    state (or `*`, which never re-enters the current state), every condition holds, and,
//!    with `exit`, the current clip's normalized time has reached it. A transition may fire
//!    while an earlier fade is still running; the new fade starts from the weights as they
//!    are.
//! 3. Triggers go back to 0 after every layer has been tested, whether a transition used
//!    them or not: a trigger means "this tick".
//! 4. Seconds in the state grow by the step; a fade that is complete clears `from`.
//!
//! Every transition taken logs an `anim_state` event (`layer`, `from`, `to`), in scene-id
//! order; entering the start state does not.

use crate::blend::{self, BlendPoint, BlendSpaces};
use crate::{AnimLayer, AnimOverlays, Animator, Rigs, play_layers, stop_layers};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_assets::rig::Rig;
use engine_core::Diagnostic;
use engine_core::active::Off;
use engine_core::builtin::{DEFAULT_DT, FixedStep, SimClock};
use engine_core::module::EventLog;
use engine_core::spatial::Model;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

/// The `format` value of a graph file.
pub const FORMAT: &str = "marionette.animgraph";
/// The file name ending `project_validate` looks for.
pub const EXT: &str = ".animgraph.json";
/// Largest graph file read, in bytes: a graph is a few KB, so anything larger is a mistake.
const MAX_BYTES: u64 = 256 * 1024;
/// Fade of a transition that does not say.
const DEFAULT_FADE: f32 = 0.2;

pub mod codes {
    /// The graph file cannot be read, is not JSON, or is not a version 1 graph.
    pub const FILE: &str = "anim.graph_file";
    /// The graph is malformed: a duplicate or unknown name, a bad condition, a bad number.
    pub const GRAPH: &str = "anim.graph";
    /// A state or a graph blend space names a clip the entity's model does not have.
    pub const CLIP: &str = "anim.graph_clip";
    /// `AnimParams` names a parameter the graph does not have, or a script or operation does.
    pub const UNKNOWN_PARAM: &str = "anim.unknown_param";
    /// A state nothing can reach from the layer's start (a warning of `anim_graph_check`).
    pub const UNREACHABLE: &str = "anim.graph_unreachable";
    /// A transition that can never fire (a warning of `anim_graph_check`).
    pub const NEVER_FIRES: &str = "anim.graph_never_fires";
}

// ---- Components ----

/// Drives this entity's `Animator` (and `AnimOverlays`) from a graph file: states, blend
/// spaces and transitions over named parameters. Set parameters with `AnimParams`, the
/// `component_set` or a script's `setParam` / `trigger`.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
pub struct AnimGraph {
    /// `*.animgraph.json` file, relative to the scene file.
    pub file: String,
}

/// One parameter value of an [`AnimParams`].
#[derive(Reflect, Debug, Clone, Default, PartialEq)]
pub struct AnimParam {
    pub name: String,
    /// Numbers as they are; a bool or a trigger is 1 (true, set) or 0.
    pub value: f32,
}

/// Parameter values of this entity's `AnimGraph`, in the graph's order. Missing ones are
/// added with the graph's defaults at load; triggers go back to 0 after each tick's step.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
pub struct AnimParams {
    pub values: Vec<AnimParam>,
}

impl AnimParams {
    /// The value of parameter `name`, if present.
    pub fn get(&self, name: &str) -> Option<f32> {
        self.values.iter().find(|p| p.name == name).map(|p| p.value)
    }
}

/// Where one graph layer is: written by the engine.
#[derive(Reflect, Debug, Clone, Default, PartialEq)]
pub struct AnimGraphLayer {
    /// Layer name in the graph file.
    pub name: String,
    /// Current state.
    pub state: String,
    /// State being faded out of; empty once the fade is complete.
    pub from: String,
    /// Seconds in the current state.
    pub time: f32,
    /// Seconds the transition into the current state fades over.
    pub fade: f32,
}

/// Current state of each layer of this entity's `AnimGraph`. Written by the engine; read it
/// with `anim_graph_state` or a script's `animState()`.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
pub struct AnimGraphState {
    pub layers: Vec<AnimGraphLayer>,
}

impl AnimGraphLayer {
    /// 0 at the start of the fade into the current state, 1 when it is complete.
    pub fn progress(&self) -> f32 {
        if self.from.is_empty() || self.fade <= 0.0 {
            1.0
        } else {
            (self.time / self.fade).min(1.0)
        }
    }
}

// ---- The parsed graph ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind {
    Number,
    Bool,
    Trigger,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: String,
    pub kind: ParamKind,
    pub default: f32,
}

/// A blend space whose position is read from parameters (indices into `Graph::params`).
#[derive(Debug, Clone, PartialEq)]
pub struct Space {
    pub name: String,
    pub x: usize,
    pub y: Option<usize>,
    pub points: Vec<BlendPoint>,
    pub sync: bool,
    pub rate: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub name: String,
    /// A model clip or a graph space; empty: nothing (overlay layers only, fades it out).
    pub clip: String,
    pub speed: f32,
    pub looping: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Test {
    /// A trigger or bool is set; a number is not 0.
    Set,
    Gt,
    Lt,
    Ge,
    Le,
    Eq,
    Ne,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cond {
    pub param: usize,
    pub test: Test,
    pub value: f32,
}

impl Cond {
    fn holds(&self, v: f32) -> bool {
        match self.test {
            Test::Set => v != 0.0,
            Test::Gt => v > self.value,
            Test::Lt => v < self.value,
            Test::Ge => v >= self.value,
            Test::Le => v <= self.value,
            Test::Eq => v == self.value,
            Test::Ne => v != self.value,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Transition {
    /// Index of the source state; `None` for `*` (any state but `to`).
    pub from: Option<usize>,
    pub to: usize,
    pub when: Vec<Cond>,
    /// Normalized clip time (0 to 1) the current state must reach first.
    pub exit: Option<f32>,
    pub fade: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub name: String,
    pub mask: Vec<String>,
    pub additive: bool,
    pub weight: f32,
    pub start: usize,
    pub states: Vec<State>,
    pub transitions: Vec<Transition>,
}

/// A checked graph file with every name resolved to an index.
#[derive(Debug, Clone, PartialEq)]
pub struct Graph {
    pub params: Vec<Param>,
    pub spaces: Vec<Space>,
    pub layers: Vec<Layer>,
}

/// Graphs read at load, keyed by the file string as `AnimGraph.file` names it. Runtime
/// state, not scene data.
#[derive(Resource, Default)]
pub struct Graphs(pub BTreeMap<String, Arc<Graph>>);

// ---- The file as written ----

fn one() -> f32 {
    1.0
}
fn yes() -> bool {
    true
}
fn default_fade() -> f32 {
    DEFAULT_FADE
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileGraph {
    format: String,
    version: u32,
    #[serde(default)]
    params: Vec<FileParam>,
    #[serde(default)]
    spaces: Vec<FileSpace>,
    layers: Vec<FileLayer>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileParam {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    default: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileSpace {
    name: String,
    x: String,
    #[serde(default)]
    y: Option<String>,
    points: Vec<FilePoint>,
    #[serde(default)]
    sync: bool,
    #[serde(default)]
    rate: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FilePoint {
    clip: String,
    x: f32,
    #[serde(default)]
    y: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileLayer {
    name: String,
    #[serde(default)]
    mask: Vec<String>,
    #[serde(default)]
    additive: bool,
    #[serde(default = "one")]
    weight: f32,
    #[serde(default)]
    start: Option<String>,
    states: Vec<FileState>,
    #[serde(default)]
    transitions: Vec<FileTransition>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileState {
    name: String,
    #[serde(default)]
    clip: Option<String>,
    #[serde(default = "one")]
    speed: f32,
    #[serde(default = "yes", rename = "loop")]
    looping: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileTransition {
    from: String,
    to: String,
    #[serde(default)]
    when: Vec<FileCond>,
    #[serde(default)]
    exit: Option<f32>,
    #[serde(default = "default_fade")]
    fade: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileCond {
    param: String,
    #[serde(default)]
    op: Option<String>,
    #[serde(default)]
    value: Option<serde_json::Value>,
}

// ---- Reading and checking ----

/// Reads and checks the graph file `file` (relative to `dir`). Problems name `file`.
pub fn load(file: &str, dir: &Path) -> Result<Graph, Vec<Diagnostic>> {
    let path = dir.join(file);
    let file_err = |msg: String| {
        vec![
            Diagnostic::error(codes::FILE, msg)
                .file(file)
                .fix("a graph file is JSON with \"format\": \"marionette.animgraph\", \"version\": 1"),
        ]
    };
    let size = engine_host::files::size(&path)
        .map_err(|e| file_err(format!("cannot read animation graph `{file}`: {e}")))?;
    if size > MAX_BYTES {
        return Err(file_err(format!(
            "animation graph `{file}` is {size} bytes, over the {MAX_BYTES} byte limit"
        )));
    }
    let text = engine_host::files::read_to_string(&path)
        .map_err(|e| file_err(format!("cannot read animation graph `{file}`: {e}")))?;
    parse(&text).map_err(|errs| errs.into_iter().map(|d| d.file(file)).collect())
}

/// Parses and checks graph text. Diagnostics carry a JSON pointer to the bad value.
pub fn parse(text: &str) -> Result<Graph, Vec<Diagnostic>> {
    let raw: FileGraph = serde_json::from_str(text).map_err(|e| {
        vec![
            Diagnostic::error(codes::FILE, format!("not a valid animation graph: {e}"))
                .at(Some(e.line()), Some(e.column())),
        ]
    })?;
    if raw.format != FORMAT || raw.version != 1 {
        return Err(vec![
            Diagnostic::error(
                codes::FILE,
                format!(
                    "format `{}` version {} is not `{FORMAT}` version 1",
                    raw.format, raw.version
                ),
            )
            .pointer("/format"),
        ]);
    }
    compile(raw)
}

fn bad(pointer: String, msg: String) -> Diagnostic {
    Diagnostic::error(codes::GRAPH, msg).pointer(pointer)
}

fn number_of(v: &serde_json::Value) -> Option<f32> {
    match v {
        serde_json::Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        serde_json::Value::Number(n) => n.as_f64().map(|f| f as f32),
        _ => None,
    }
}

fn duplicate<'a>(names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut seen = std::collections::BTreeSet::new();
    names.into_iter().find(|n| !seen.insert(*n))
}

fn compile(raw: FileGraph) -> Result<Graph, Vec<Diagnostic>> {
    let mut errs = Vec::new();
    // Parameters.
    let mut params = Vec::with_capacity(raw.params.len());
    for (i, p) in raw.params.iter().enumerate() {
        let kind = match p.kind.as_str() {
            "number" => ParamKind::Number,
            "bool" => ParamKind::Bool,
            "trigger" => ParamKind::Trigger,
            other => {
                errs.push(bad(
                    format!("/params/{i}/type"),
                    format!(
                        "parameter `{}` has type `{other}`; use number, bool or trigger",
                        p.name
                    ),
                ));
                ParamKind::Number
            }
        };
        let default = match &p.default {
            None => 0.0,
            Some(v) => match number_of(v) {
                Some(f) if f.is_finite() => f,
                _ => {
                    errs.push(bad(
                        format!("/params/{i}/default"),
                        format!("parameter `{}` default must be a number or a bool", p.name),
                    ));
                    0.0
                }
            },
        };
        // A trigger always starts unset; a bool is 0 or 1.
        let default = match kind {
            ParamKind::Trigger => 0.0,
            ParamKind::Bool => (default != 0.0) as u8 as f32,
            ParamKind::Number => default,
        };
        params.push(Param {
            name: p.name.clone(),
            kind,
            default,
        });
    }
    if let Some(d) = duplicate(params.iter().map(|p| p.name.as_str())) {
        errs.push(bad("/params".into(), format!("two parameters are called `{d}`")));
    }
    let param_index = |name: &str| params.iter().position(|p| p.name == name);
    let number_param = |name: &str, pointer: String, errs: &mut Vec<Diagnostic>| -> usize {
        match param_index(name) {
            Some(k) if params[k].kind == ParamKind::Number => k,
            Some(_) => {
                errs.push(bad(pointer, format!("`{name}` is not a number parameter")));
                0
            }
            None => {
                errs.push(bad(pointer, format!("no parameter `{name}`")));
                0
            }
        }
    };
    // Blend spaces.
    let mut spaces = Vec::with_capacity(raw.spaces.len());
    for (i, s) in raw.spaces.iter().enumerate() {
        let x = number_param(&s.x, format!("/spaces/{i}/x"), &mut errs);
        let y =
            s.y.as_deref()
                .map(|y| number_param(y, format!("/spaces/{i}/y"), &mut errs));
        if s.points.is_empty() {
            errs.push(bad(
                format!("/spaces/{i}/points"),
                format!("space `{}` has no points", s.name),
            ));
        }
        if !(s.rate.is_finite() && s.rate >= 0.0) {
            errs.push(bad(
                format!("/spaces/{i}/rate"),
                "rate must be a number >= 0".into(),
            ));
        }
        spaces.push(Space {
            name: s.name.clone(),
            x,
            y,
            points: s
                .points
                .iter()
                .map(|p| BlendPoint {
                    clip: p.clip.clone(),
                    x: p.x,
                    y: p.y,
                })
                .collect(),
            sync: s.sync,
            rate: s.rate.max(0.0),
        });
    }
    if let Some(d) = duplicate(spaces.iter().map(|s| s.name.as_str())) {
        errs.push(bad("/spaces".into(), format!("two spaces are called `{d}`")));
    }
    // Layers.
    if raw.layers.is_empty() {
        errs.push(bad("/layers".into(), "a graph needs at least one layer".into()));
    }
    let mut layers = Vec::with_capacity(raw.layers.len());
    for (li, l) in raw.layers.iter().enumerate() {
        let at = format!("/layers/{li}");
        if l.states.is_empty() {
            errs.push(bad(
                format!("{at}/states"),
                format!("layer `{}` has no states", l.name),
            ));
            continue;
        }
        if li == 0 && (!l.mask.is_empty() || l.additive) {
            errs.push(bad(
                at.clone(),
                "the first layer drives the Animator: it takes no mask and is not additive".into(),
            ));
        }
        if !(0.0..=1.0).contains(&l.weight) {
            errs.push(bad(
                format!("{at}/weight"),
                "weight must be between 0 and 1".into(),
            ));
        }
        let mut states = Vec::with_capacity(l.states.len());
        for (si, s) in l.states.iter().enumerate() {
            let clip = s.clip.clone().unwrap_or_default();
            if clip.is_empty() && li == 0 {
                errs.push(bad(
                    format!("{at}/states/{si}/clip"),
                    format!("state `{}` of the first layer needs a clip or a space", s.name),
                ));
            }
            if !s.speed.is_finite() {
                errs.push(bad(
                    format!("{at}/states/{si}/speed"),
                    "speed must be a number".into(),
                ));
            }
            states.push(State {
                name: s.name.clone(),
                clip,
                speed: s.speed,
                looping: s.looping,
            });
        }
        if let Some(d) = duplicate(states.iter().map(|s| s.name.as_str())) {
            errs.push(bad(
                format!("{at}/states"),
                format!("two states of layer `{}` are called `{d}`", l.name),
            ));
        }
        let state_index = |name: &str| states.iter().position(|s| s.name == name);
        let start = match l.start.as_deref() {
            None => 0,
            Some(name) => state_index(name).unwrap_or_else(|| {
                errs.push(bad(
                    format!("{at}/start"),
                    format!("no state `{name}` in layer `{}`", l.name),
                ));
                0
            }),
        };
        let mut transitions = Vec::with_capacity(l.transitions.len());
        for (ti, t) in l.transitions.iter().enumerate() {
            let tat = format!("{at}/transitions/{ti}");
            let from = if t.from == "*" {
                None
            } else {
                match state_index(&t.from) {
                    Some(k) => Some(k),
                    None => {
                        errs.push(bad(
                            format!("{tat}/from"),
                            format!("no state `{}` in layer `{}`", t.from, l.name),
                        ));
                        continue;
                    }
                }
            };
            let Some(to) = state_index(&t.to) else {
                errs.push(bad(
                    format!("{tat}/to"),
                    format!("no state `{}` in layer `{}`", t.to, l.name),
                ));
                continue;
            };
            if !(t.fade.is_finite() && t.fade >= 0.0) {
                errs.push(bad(
                    format!("{tat}/fade"),
                    "fade must be a number of seconds >= 0".into(),
                ));
            }
            if let Some(e) = t.exit
                && !(e.is_finite() && e >= 0.0)
            {
                errs.push(bad(
                    format!("{tat}/exit"),
                    "exit must be a normalized time >= 0".into(),
                ));
            }
            let mut when = Vec::with_capacity(t.when.len());
            for (ci, c) in t.when.iter().enumerate() {
                let cat = format!("{tat}/when/{ci}");
                let Some(param) = param_index(&c.param) else {
                    errs.push(bad(format!("{cat}/param"), format!("no parameter `{}`", c.param)));
                    continue;
                };
                let test = match c.op.as_deref() {
                    None => Test::Set,
                    Some(">") => Test::Gt,
                    Some("<") => Test::Lt,
                    Some(">=") => Test::Ge,
                    Some("<=") => Test::Le,
                    Some("==") => Test::Eq,
                    Some("!=") => Test::Ne,
                    Some(other) => {
                        errs.push(bad(
                            format!("{cat}/op"),
                            format!(
                                "op `{other}`; use >, <, >=, <=, == or !=, or leave it out for \"is set\""
                            ),
                        ));
                        continue;
                    }
                };
                if params[param].kind == ParamKind::Trigger && test != Test::Set {
                    errs.push(bad(
                        format!("{cat}/op"),
                        format!("`{}` is a trigger: test it with no op", c.param),
                    ));
                }
                let value = match (&c.value, test) {
                    (None, Test::Set) => 0.0,
                    (Some(v), t) if t != Test::Set => match number_of(v) {
                        Some(f) if f.is_finite() => f,
                        _ => {
                            errs.push(bad(
                                format!("{cat}/value"),
                                "value must be a number or a bool".into(),
                            ));
                            0.0
                        }
                    },
                    (None, _) => {
                        errs.push(bad(format!("{cat}/value"), "this op needs a value".into()));
                        0.0
                    }
                    (Some(_), _) => {
                        errs.push(bad(
                            format!("{cat}/value"),
                            "a condition with no op takes no value".into(),
                        ));
                        0.0
                    }
                };
                when.push(Cond { param, test, value });
            }
            transitions.push(Transition {
                from,
                to,
                when,
                exit: t.exit,
                fade: t.fade.max(0.0),
            });
        }
        layers.push(Layer {
            name: l.name.clone(),
            mask: l.mask.clone(),
            additive: l.additive,
            weight: l.weight.clamp(0.0, 1.0),
            start,
            states,
            transitions,
        });
    }
    if let Some(d) = duplicate(raw.layers.iter().map(|l| l.name.as_str())) {
        errs.push(bad("/layers".into(), format!("two layers are called `{d}`")));
    }
    if errs.is_empty() {
        Ok(Graph {
            params,
            spaces,
            layers,
        })
    } else {
        Err(errs)
    }
}

impl Graph {
    /// Index of the parameter `name`.
    pub fn param(&self, name: &str) -> Option<usize> {
        self.params.iter().position(|p| p.name == name)
    }

    /// Every clip the graph names that `rig` lacks, as (pointer, layer, state or space, clip).
    pub fn missing_clips(&self, rig: &Rig) -> Vec<(String, String, String, String)> {
        let mut out = Vec::new();
        for (i, s) in self.spaces.iter().enumerate() {
            for (k, p) in s.points.iter().enumerate() {
                if rig.clip(&p.clip).is_none() {
                    out.push((
                        format!("/spaces/{i}/points/{k}/clip"),
                        String::new(),
                        s.name.clone(),
                        p.clip.clone(),
                    ));
                }
            }
        }
        for (li, l) in self.layers.iter().enumerate() {
            for (si, s) in l.states.iter().enumerate() {
                if s.clip.is_empty() || self.spaces.iter().any(|sp| sp.name == s.clip) {
                    continue;
                }
                if rig.clip(&s.clip).is_none() {
                    out.push((
                        format!("/layers/{li}/states/{si}/clip"),
                        l.name.clone(),
                        s.name.clone(),
                        s.clip.clone(),
                    ));
                }
            }
        }
        out
    }

    /// What loads but is probably wrong (warnings): states nothing reaches from the layer's
    /// start, transitions that can never fire.
    pub fn lint(&self) -> Vec<Diagnostic> {
        let mut out = Vec::new();
        for (li, l) in self.layers.iter().enumerate() {
            // Reachable states: from start, through transitions (any-state ones reach their
            // target from anywhere).
            let n = l.states.len();
            let mut reach = vec![false; n];
            reach[l.start] = true;
            let mut grew = true;
            while grew {
                grew = false;
                for t in &l.transitions {
                    let from_ok = t.from.is_none_or(|f| reach[f]);
                    if from_ok && !reach[t.to] && Self::can_fire(self, l, t) {
                        reach[t.to] = true;
                        grew = true;
                    }
                }
            }
            for (si, s) in l.states.iter().enumerate() {
                if !reach[si] {
                    out.push(
                        Diagnostic::warning(
                            codes::UNREACHABLE,
                            format!(
                                "layer `{}`: no transition reaches state `{}` from `{}`",
                                l.name, s.name, l.states[l.start].name
                            ),
                        )
                        .pointer(format!("/layers/{li}/states/{si}")),
                    );
                }
            }
            for (ti, t) in l.transitions.iter().enumerate() {
                let why = if let Some(f) = t.from.filter(|f| !reach[*f]) {
                    Some(format!("its state `{}` is never reached", l.states[f].name))
                } else if !Self::can_fire(self, l, t) {
                    Some(self.never_reason(l, t))
                } else {
                    // Shadowed: an earlier transition that always fires from the same state.
                    l.transitions[..ti]
                        .iter()
                        .position(|e| {
                            e.when.is_empty()
                                && e.exit.is_none()
                                && match (e.from, t.from) {
                                    (Some(a), Some(b)) => a == b,
                                    (None, Some(b)) => e.to != b,
                                    (Some(_), None) => false,
                                    (None, None) => e.to != t.to,
                                }
                        })
                        .map(|k| format!("transition {k} before it always fires first"))
                };
                if let Some(why) = why {
                    out.push(
                        Diagnostic::warning(
                            codes::NEVER_FIRES,
                            format!(
                                "layer `{}`: transition {ti} to `{}` never fires: {why}",
                                l.name, l.states[t.to].name
                            ),
                        )
                        .pointer(format!("/layers/{li}/transitions/{ti}")),
                    );
                }
            }
        }
        out
    }

    /// False when the transition's own conditions or exit time can never hold.
    fn can_fire(&self, l: &Layer, t: &Transition) -> bool {
        self.contradiction(t).is_none() && self.exit_problem(l, t).is_none()
    }

    fn never_reason(&self, l: &Layer, t: &Transition) -> String {
        self.contradiction(t)
            .or_else(|| self.exit_problem(l, t))
            .unwrap_or_default()
    }

    /// The range of each tested parameter, narrowed by every condition; an empty range means
    /// the conditions contradict each other (or a bool is compared with something but 0, 1).
    fn contradiction(&self, t: &Transition) -> Option<String> {
        for c in &t.when {
            let p = &self.params[c.param];
            let (mut lo, mut hi, mut lo_open, mut hi_open) = match p.kind {
                ParamKind::Number => (f32::NEG_INFINITY, f32::INFINITY, false, false),
                _ => (0.0, 1.0, false, false),
            };
            for d in t.when.iter().filter(|d| d.param == c.param) {
                let v = d.value;
                match d.test {
                    Test::Set if p.kind != ParamKind::Number => (lo, lo_open) = (lo.max(1.0), false),
                    Test::Gt if v >= lo => (lo, lo_open) = (v, true),
                    Test::Ge if v > lo => (lo, lo_open) = (v, false),
                    Test::Lt if v <= hi => (hi, hi_open) = (v, true),
                    Test::Le if v < hi => (hi, hi_open) = (v, false),
                    Test::Eq => {
                        if v < lo || v > hi {
                            (lo, hi) = (1.0, 0.0);
                        } else {
                            (lo, hi, lo_open, hi_open) = (v, v, false, false);
                        }
                    }
                    _ => {}
                }
            }
            let empty = lo > hi || (lo == hi && (lo_open || hi_open));
            let bool_off = p.kind != ParamKind::Number
                && t.when
                    .iter()
                    .any(|d| d.param == c.param && d.test == Test::Eq && d.value != 0.0 && d.value != 1.0);
            if empty || bool_off {
                return Some(format!("its conditions on `{}` cannot all hold", p.name));
            }
        }
        None
    }

    /// A looping clip's normalized time wraps before 1, a held one stops at 1.
    fn exit_problem(&self, l: &Layer, t: &Transition) -> Option<String> {
        let e = t.exit?;
        let from = t.from.map(|f| &l.states[f])?;
        if (from.looping && e >= 1.0) || e > 1.0 {
            return Some(format!(
                "exit {e} is never reached by {} state `{}`",
                if from.looping { "looping" } else { "one-shot" },
                from.name
            ));
        }
        None
    }
}

/// Reads every graph that an entity of the world names (relative to `dir`) into `graphs`,
/// checking it against the entity's rig. Problems go to `errors`; a graph that fails to
/// parse is left out. Also adds what a graph-driven entity needs (`Animator`, `AnimParams`
/// with defaults, `BlendSpaces` when the graph has spaces, `AnimOverlays` when it has more
/// than one layer) and refuses unknown parameters.
pub(crate) fn load_for(
    world: &mut World,
    only: Option<&[u64]>,
    graphs: &mut BTreeMap<String, Arc<Graph>>,
    rigs: &BTreeMap<String, Arc<Rig>>,
    dir: &Path,
    errors: &mut Vec<Diagnostic>,
) {
    use engine_core::scene::SceneId;
    let mut q = world.query::<(Entity, &SceneId, &AnimGraph, Option<&Model>)>();
    let mut found: Vec<(u64, Entity, String, Option<String>)> = q
        .iter(world)
        .filter(|(_, id, _, _)| only.is_none_or(|ids| ids.contains(&id.0)))
        .map(|(e, id, g, m)| (id.0, e, g.file.clone(), m.map(|m| m.asset.clone())))
        .collect();
    found.sort_by_key(|f| f.0);
    let mut failed = std::collections::BTreeSet::new();
    for (id, entity, file, asset) in found {
        if !graphs.contains_key(&file) && !failed.contains(&file) {
            match load(&file, dir) {
                Ok(g) => {
                    graphs.insert(file.clone(), Arc::new(g));
                }
                Err(e) => {
                    errors.extend(e.into_iter().map(|d| d.entity(id).component("AnimGraph")));
                    failed.insert(file.clone());
                }
            }
        }
        let Some(graph) = graphs.get(&file).map(Arc::clone) else {
            continue;
        };
        if let Some(rig) = asset.as_ref().and_then(|a| rigs.get(a)) {
            for (pointer, layer, state, clip) in graph.missing_clips(rig) {
                let whose = if layer.is_empty() {
                    format!("space `{state}`")
                } else {
                    format!("layer `{layer}` state `{state}`")
                };
                errors.push(
                    Diagnostic::error(
                        codes::CLIP,
                        format!("{whose} names clip `{clip}`, which the model of entity {id} does not have"),
                    )
                    .file(file.as_str())
                    .pointer(pointer)
                    .entity(id)
                    .component("AnimGraph")
                    .fix(crate::clip_names_fix(rig)),
                );
            }
        }
        if let Some(p) = world.get::<AnimParams>(entity) {
            for (i, v) in p.values.iter().enumerate() {
                if graph.param(&v.name).is_none() {
                    errors.push(
                        Diagnostic::error(
                            codes::UNKNOWN_PARAM,
                            format!("`{file}` has no parameter `{}`", v.name),
                        )
                        .entity(id)
                        .component("AnimParams")
                        .field(format!("values/{i}/name"))
                        .fix(param_names_fix(&graph)),
                    );
                }
            }
        }
        prepare(world, entity, &graph);
    }
}

/// The fix text listing a graph's parameters.
pub fn param_names_fix(graph: &Graph) -> String {
    let names: Vec<&str> = graph.params.iter().map(|p| p.name.as_str()).collect();
    format!("parameters of this graph: {}", names.join(", "))
}

/// Adds the components a graph-driven entity needs, and puts its parameters in the graph's
/// order (missing ones at their defaults). The `AnimGraphState` is written by the first step.
fn prepare(world: &mut World, entity: Entity, graph: &Graph) {
    let mut e = world.entity_mut(entity);
    if !e.contains::<Animator>() {
        e.insert(Animator::default());
    }
    if !e.contains::<AnimGraphState>() {
        e.insert(AnimGraphState::default());
    }
    if !graph.spaces.is_empty() && !e.contains::<BlendSpaces>() {
        e.insert(BlendSpaces::default());
    }
    if graph.layers.len() > 1 && !e.contains::<AnimOverlays>() {
        e.insert(AnimOverlays::default());
    }
    let now = e.get::<AnimParams>();
    if now.is_none_or(|p| !params_in_order(graph, p)) {
        let ordered = ordered_params(graph, now);
        e.insert(ordered);
    }
}

fn params_in_order(graph: &Graph, p: &AnimParams) -> bool {
    p.values.len() == graph.params.len() && p.values.iter().zip(&graph.params).all(|(v, d)| v.name == d.name)
}

fn ordered_params(graph: &Graph, now: Option<&AnimParams>) -> AnimParams {
    AnimParams {
        values: graph
            .params
            .iter()
            .map(|d| AnimParam {
                name: d.name.clone(),
                value: now.and_then(|p| p.get(&d.name)).unwrap_or(d.default),
            })
            .collect(),
    }
}

/// Sets parameter `name` of an entity's graph. Bools and triggers take any non-zero value
/// as 1. Used by scripts' `setParam` and `trigger`.
pub fn set_param(graph: &Graph, params: &mut AnimParams, name: &str, value: f32) -> Result<(), String> {
    let Some(k) = graph.param(name) else {
        return Err(format!(
            "{}: no parameter `{name}` ({})",
            codes::UNKNOWN_PARAM,
            param_names_fix(graph)
        ));
    };
    if !value.is_finite() {
        return Err(format!(
            "anim.bad_value: parameter `{name}` must be a finite number"
        ));
    }
    if !params_in_order(graph, params) {
        *params = ordered_params(graph, Some(params));
    }
    params.values[k].value = match graph.params[k].kind {
        ParamKind::Number => value,
        ParamKind::Bool | ParamKind::Trigger => (value != 0.0) as u8 as f32,
    };
    Ok(())
}

// ---- The tick ----

type GraphItem = (
    &'static engine_core::scene::SceneId,
    &'static AnimGraph,
    &'static Model,
    &'static mut AnimParams,
    &'static mut AnimGraphState,
    &'static mut Animator,
    Option<&'static mut BlendSpaces>,
    Option<&'static mut AnimOverlays>,
    Has<engine_core::time::WhilePaused>,
);

/// Graph entities still missing a component that `prepare` adds.
type MissingQuery = QueryState<
    (Entity, &'static AnimGraph),
    Or<(Without<AnimParams>, Without<AnimGraphState>, Without<Animator>)>,
>;

/// The graph entities that are on, with everything `drive` reads and writes.
type GraphQuery = QueryState<GraphItem, Without<Off>>;

/// The graph step: runs before the pose is sampled (see the module docs for the order).
/// Entities are independent of each other, so query order does not affect results.
/// Both queries are kept in `Local`s: building a `QueryState` allocates its access sets and
/// archetype lists, and doing that every tick cost 64 allocations per tick in a proof game.
pub(crate) fn step(
    world: &mut World,
    mut missing_q: Local<Option<MissingQuery>>,
    mut graph_q: Local<Option<GraphQuery>>,
) {
    let dt = world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt);
    // In a paused tick only `WhilePaused` entities move on (decision 0357).
    let live_only = engine_core::time::LiveOnly::of(world).0;
    // Graph-driven entities added since load (a script, an operation) get their components.
    let q = missing_q.get_or_insert_with(|| world.query_filtered());
    // The file name is cloned because `prepare` needs `&mut World` while the query borrows it;
    // the list is empty (no allocation) on every tick that adds no graph entity.
    let missing: Vec<(Entity, String)> = q.iter(world).map(|(e, g)| (e, g.file.clone())).collect();
    for (entity, file) in missing {
        if let Some(g) = world
            .get_resource::<Graphs>()
            .and_then(|g| g.0.get(&file))
            .map(Arc::clone)
        {
            prepare(world, entity, &g);
        }
    }
    let mut entered: Vec<Entered> = Vec::new();
    world.resource_scope::<Graphs, _>(|world, graphs| {
        world.resource_scope::<Rigs, _>(|world, rigs| {
            let q = graph_q.get_or_insert_with(|| world.query_filtered());
            for (id, g, model, mut params, mut state, mut animator, mut spaces, mut overlays, live) in
                q.iter_mut(world)
            {
                if live_only && !live {
                    continue;
                }
                let (Some(graph), Some(rig)) = (graphs.0.get(&g.file), rigs.0.get(&model.asset)) else {
                    continue;
                };
                drive(
                    id.0,
                    &mut entered,
                    graph,
                    rig,
                    dt,
                    &mut params,
                    &mut state,
                    &mut animator,
                    spaces.as_deref_mut(),
                    overlays.as_deref_mut(),
                );
            }
        });
    });
    // One `anim_state` event per transition, in scene-id order (query order is not stable).
    if entered.is_empty() {
        return;
    }
    entered.sort_by_key(|e| e.0);
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
        for (id, layer, from, to) in entered {
            log.push(
                tick,
                "anim_state",
                Some(id),
                None,
                serde_json::json!({ "layer": layer, "from": from, "to": to }),
            );
        }
    }
}

/// A transition taken this tick: (scene id, layer, from, to).
type Entered = (u64, String, String, String);

/// One entity's step (the module docs give the order).
#[allow(clippy::too_many_arguments)]
fn drive(
    id: u64,
    entered: &mut Vec<Entered>,
    graph: &Graph,
    rig: &Rig,
    dt: f32,
    params: &mut AnimParams,
    state: &mut AnimGraphState,
    animator: &mut Animator,
    mut spaces: Option<&mut BlendSpaces>,
    mut overlays: Option<&mut AnimOverlays>,
) {
    if !params_in_order(graph, params) {
        *params = ordered_params(graph, Some(params));
    }
    let value = |k: usize| params.values[k].value;
    // 1. Spaces follow their parameters.
    if let Some(s) = spaces.as_deref_mut() {
        for sp in &graph.spaces {
            if s.get(&sp.name)
                .is_none_or(|have| have.points != sp.points || have.sync != sp.sync)
            {
                // The space's points are copied into the entity's (scene) component once.
                s.define(&sp.name, sp.points.clone(), sp.sync).rate = sp.rate;
            }
            let y = sp.y.map_or(0.0, value);
            s.set_param(&sp.name, value(sp.x), y, Some(sp.rate));
        }
    }
    let spaces_ref = spaces.as_deref();
    // The state list follows the file's layers (one entry each, same order).
    if state.layers.len() != graph.layers.len()
        || state
            .layers
            .iter()
            .zip(&graph.layers)
            .any(|(s, l)| s.name != l.name)
    {
        let old = std::mem::take(&mut state.layers);
        state.layers = graph
            .layers
            .iter()
            .map(|l| {
                old.iter()
                    .find(|s| s.name == l.name)
                    .cloned()
                    .unwrap_or_else(|| AnimGraphLayer {
                        name: l.name.clone(),
                        ..Default::default()
                    })
            })
            .collect();
    }
    // 2. Transitions, at most one per layer.
    for (li, layer) in graph.layers.iter().enumerate() {
        let ls = &mut state.layers[li];
        let current = layer.states.iter().position(|s| s.name == ls.state);
        let next = match current {
            None => Some((layer.start, 0.0)),
            Some(cur) => {
                let norm = || {
                    let st = &layer.states[cur];
                    let playing = if li == 0 {
                        Some(animator.layers.as_slice())
                    } else {
                        overlays
                            .as_deref()
                            .and_then(|o| o.overlays.iter().find(|ov| ov.name == layer.name))
                            .map(|ov| ov.layers.as_slice())
                    };
                    normalized_time(rig, spaces_ref, playing.unwrap_or(&[]), &st.clip)
                };
                layer
                    .transitions
                    .iter()
                    .find(|t| {
                        let from_ok = match t.from {
                            Some(f) => f == cur,
                            None => t.to != cur,
                        };
                        from_ok
                            && t.when.iter().all(|c| c.holds(value(c.param)))
                            && t.exit.is_none_or(|e| norm() >= e)
                    })
                    .map(|t| (t.to, t.fade))
            }
        };
        if let Some((to, fade)) = next {
            let st = &layer.states[to];
            if let Some(c) = current {
                entered.push((
                    id,
                    layer.name.clone(),
                    layer.states[c].name.clone(),
                    st.name.clone(),
                ));
            }
            ls.from = match current {
                Some(c) if fade > 0.0 => layer.states[c].name.clone(),
                _ => String::new(),
            };
            ls.state.clone_from(&st.name);
            ls.time = 0.0;
            ls.fade = fade;
            enter(
                rig,
                spaces_ref,
                li,
                layer,
                st,
                fade,
                animator,
                overlays.as_deref_mut(),
            );
        }
        // 4. Time in the state; a complete fade forgets where it came from.
        ls.time += dt;
        if !ls.from.is_empty() && ls.time >= ls.fade {
            ls.from.clear();
        }
    }
    // 3. Triggers mean "this tick".
    for (v, d) in params.values.iter_mut().zip(&graph.params) {
        if d.kind == ParamKind::Trigger {
            v.value = 0.0;
        }
    }
}

/// Normalized time (0 to 1) of `clip` among `layers`, 0 when it is not playing.
fn normalized_time(rig: &Rig, spaces: Option<&BlendSpaces>, layers: &[AnimLayer], clip: &str) -> f32 {
    let Some(l) = layers.iter().find(|l| l.clip == clip) else {
        return 0.0;
    };
    let (duration, _) = blend::resolve(rig, spaces, clip).map_or((0.0, 1.0), |s| blend::timing(&s));
    if duration > 0.0 { l.time / duration } else { 1.0 }
}

/// Starts state `st` of layer `li`: the first layer plays on the `Animator`, the others on
/// the overlay named after the layer. The clip starts from its beginning (its end when it
/// plays backwards), also when it was still fading out.
#[allow(clippy::too_many_arguments)]
fn enter(
    rig: &Rig,
    spaces: Option<&BlendSpaces>,
    li: usize,
    layer: &Layer,
    st: &State,
    fade: f32,
    animator: &mut Animator,
    overlays: Option<&mut AnimOverlays>,
) {
    let layers: &mut Vec<AnimLayer> = if li == 0 {
        &mut animator.layers
    } else {
        let Some(o) = overlays else {
            return;
        };
        let ov = o.entry(&layer.name);
        if ov.mask != layer.mask {
            // The overlay is scene data and owns its copy of the mask.
            ov.mask = layer.mask.clone();
        }
        ov.additive = layer.additive;
        if st.clip.is_empty() {
            ov.set_weight(0.0, fade);
            stop_layers(&mut ov.layers, None, fade);
            return;
        }
        ov.set_weight(layer.weight, fade);
        &mut ov.layers
    };
    play_layers(layers, &st.clip, fade, st.speed, st.looping);
    if let Some(l) = layers.iter_mut().find(|l| l.clip == st.clip) {
        l.time = if st.speed < 0.0 {
            blend::resolve(rig, spaces, &st.clip).map_or(0.0, |s| blend::timing(&s).0)
        } else {
            0.0
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCO: &str = r#"{
      "format": "marionette.animgraph", "version": 1,
      "params": [
        { "name": "speed", "type": "number" },
        { "name": "grounded", "type": "bool", "default": true },
        { "name": "jump", "type": "trigger" }
      ],
      "spaces": [ { "name": "move", "x": "speed", "sync": true,
        "points": [ { "clip": "idle", "x": 0 }, { "clip": "walk", "x": 1.5 } ] } ],
      "layers": [ { "name": "base", "states": [
          { "name": "move", "clip": "move" },
          { "name": "jump", "clip": "jump", "loop": false },
          { "name": "fall", "clip": "fall" }
        ], "transitions": [
          { "from": "move", "to": "jump", "when": [ { "param": "jump" } ], "fade": 0.1 },
          { "from": "jump", "to": "fall", "exit": 1 },
          { "from": "*", "to": "move", "when": [ { "param": "grounded" } ] }
        ] } ]
    }"#;

    #[test]
    fn a_locomotion_graph_parses_to_indices() {
        let g = parse(LOCO).unwrap();
        assert_eq!(g.params.len(), 3);
        assert_eq!(g.params[1].default, 1.0);
        assert_eq!(g.spaces[0].x, 0);
        let l = &g.layers[0];
        assert_eq!(l.start, 0);
        assert_eq!(l.transitions[0].when[0].test, Test::Set);
        assert_eq!(l.transitions[1].exit, Some(1.0));
        assert_eq!(l.transitions[2].from, None);
        assert_eq!(l.transitions[1].fade, DEFAULT_FADE);
        assert!(g.lint().is_empty(), "{:?}", g.lint());
    }

    #[test]
    fn bad_names_are_refused_with_a_pointer() {
        let text = LOCO.replace(r#""to": "fall", "exit""#, r#""to": "fly", "exit""#);
        let e = parse(&text).unwrap_err();
        assert_eq!(e[0].code, codes::GRAPH);
        assert_eq!(e[0].pointer.as_deref(), Some("/layers/0/transitions/1/to"));
        let e = parse(&LOCO.replace(r#""param": "jump""#, r#""param": "jump", "op": ">", "value": 1"#))
            .unwrap_err();
        assert!(e[0].message.contains("trigger"), "{e:?}");
        let e = parse(&LOCO.replace("animgraph", "scene")).unwrap_err();
        assert_eq!(e[0].code, codes::FILE);
        let e = parse(&LOCO.replace(r#""sync": true"#, r#""sync": true, "speed": 2"#)).unwrap_err();
        assert_eq!(e[0].code, codes::FILE, "unknown fields are refused");
    }

    #[test]
    fn lint_finds_unreachable_states_and_dead_transitions() {
        let text = LOCO
            .replace(
                r#"{ "name": "fall", "clip": "fall" }"#,
                r#"{ "name": "fall", "clip": "fall" }, { "name": "swim", "clip": "swim" }"#,
            )
            .replace(
                r#"{ "from": "jump", "to": "fall", "exit": 1 },"#,
                r#"{ "from": "jump", "to": "fall", "exit": 1 },
                   { "from": "move", "to": "fall", "when": [ { "param": "speed", "op": ">", "value": 3 }, { "param": "speed", "op": "<", "value": 2 } ] },
                   { "from": "swim", "to": "move" },"#,
            );
        let g = parse(&text).unwrap();
        let lint = g.lint();
        let codes: Vec<(&str, &str)> = lint
            .iter()
            .map(|d| (d.code, d.pointer.as_deref().unwrap_or("")))
            .collect();
        assert!(
            codes.contains(&(codes::UNREACHABLE, "/layers/0/states/3")),
            "{lint:?}"
        );
        assert!(
            codes.contains(&(codes::NEVER_FIRES, "/layers/0/transitions/2")),
            "{lint:?}"
        );
        assert!(
            codes.contains(&(codes::NEVER_FIRES, "/layers/0/transitions/3")),
            "{lint:?}"
        );
        // A looping state never reaches exit 1.
        let g = parse(&LOCO.replace(r#""loop": false"#, r#""loop": true"#)).unwrap();
        assert!(
            g.lint().iter().any(|d| d.message.contains("exit 1")),
            "{:?}",
            g.lint()
        );
    }

    #[test]
    fn set_param_orders_and_clamps_bools() {
        let g = parse(LOCO).unwrap();
        let mut p = AnimParams::default();
        set_param(&g, &mut p, "grounded", 5.0).unwrap();
        assert_eq!(p.values.len(), 3);
        assert_eq!(p.get("grounded"), Some(1.0));
        set_param(&g, &mut p, "speed", 2.5).unwrap();
        assert_eq!(p.get("speed"), Some(2.5));
        assert!(
            set_param(&g, &mut p, "sped", 1.0)
                .unwrap_err()
                .starts_with(codes::UNKNOWN_PARAM)
        );
    }
}
