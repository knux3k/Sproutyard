//! Sproutyard input: named actions bound to devices in a text file, applied once per tick
//! in [`Stage::Input`] into the `ActionState` resource.
//!
//! Three sources feed one queue of [`InputEvent`]s keyed by tick:
//! - live devices (the window pushes key/mouse events at the current tick),
//! - a scripted event file (`*.inputs.json`),
//! - a recording, which is the same file format: every change of an action's value, at the
//!   tick it happened. Replaying a recording reproduces the run exactly, whatever produced it.
//!
//! Action map file (`*.actions.json`, path set by the `InputConfig` scene resource):
//! ```json
//! { "format": "marionette.input-map", "version": 1, "actions": {
//!     "move_x": { "bindings": [ { "input": "key:KeyD", "scale": 1 }, { "input": "key:KeyA", "scale": -1 },
//!                               { "input": "axis:LeftStickX", "scale": 1 } ] },
//!     "jump":   { "bindings": [ { "input": "key:Space", "scale": 1 }, { "input": "pad:South", "scale": 1 } ] } } }
//! ```
//! An action's value is the sum of `device value * scale` over its bindings, clamped to -1..1.
//! A binding may also need `modifiers` held, `hold_ticks` of holding or a double tap within
//! `double_tap_ticks` (decision 0511), and may shape an analog input with a `dead_zone` and a
//! `curve` ([`shape`], decision 0515). A pad that joined as a local player feeds the device
//! names `p<slot>:pad:<Button>` and `p<slot>:axis:<Axis>`, which drive the actions
//! `p<slot>.<action>` of every action that has a pad binding ([`split_player`]).
//! An action's optional `set` names its action set: rebind conflicts are checked inside a set,
//! and the optional resource [`ActionSets`] says which sets are active, so one key can mean
//! `jump` while playing and `confirm` in a menu ([`sets`], decision 0516).
//! A player's own bindings, rebinding and `{bind:<action>}` prompts: [`bindings`] and
//! [`host`] (decision 0510). A player's input options (toggle, a hold as one press, dead zone,
//! sensitivity, swapped sticks, one-hand presets) and the game speed setting: [`options`]
//! (decision 0689).
//! Input names: `key:<KeyCode>` (winit names such as `KeyW`, `Space`, `ArrowLeft`),
//! `mouse:Left|Right|Middle`, `pad:<Button>`, `axis:<Axis>`. The window feeds mouse movement as
//! `axis:MouseX` (right +) and `axis:MouseY` (down +): pixels moved / 100, clamped to -1..1,
//! for the one tick after the movement, then 0 (scripted tests use the same two axes).
//! `window:Focus` is 1 while the window has focus and 0 after it lost it (decision 0174), so
//! a game can pause or show a "click to play" card; it changes only on a focus change.
//! The cursor's place is not a device input: the window sets the directly set actions
//! `pointer.x`, `pointer.y`, `pointer.inside`, `pointer.hover` and `window.aspect`
//! (`engine_core::pointer`, decision 0512), so every recording carries them.
//! With `CloseNotice` in the scene, a close asked of the window or the headset sets the
//! directly set action `window.close` to 1 (decision 0917).
//!
//! Headset controllers (fed by `engine-openxr`, decision 0190) are `xr:<hand>/<input>`
//! with hand `left` or `right` and input one of [`XR_INPUTS`]: `trigger`, `squeeze` (grip)
//! and `pinch` (hand tracking: thumb to index) are 0..1, `thumbstick_x` / `thumbstick_y` are
//! -1..1 (right and forward are +), the buttons are 0 or 1. Tracked poses are not inputs but
//! directly set actions (`xr.head.px`, ...; see `engine-xr`), and so is the controller in
//! each hand (`xr.left.controller`, decision 0912).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::actions::{ActionState, PRESSED};
use engine_core::builtin::SimClock;
use engine_core::module::{Module, SceneDir};
use engine_core::text_entry::{Edit, MAX_TEXT_BYTES, MAX_TYPED_PER_TICK, Typed, TypedText};
use engine_core::{Diagnostic, Errors, Registry, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub mod bindings;
pub mod host;
pub mod local;
pub mod options;
pub mod sets;

pub use local::LocalInput;
pub use options::{GAME_SPEED_ACTION, GameSpeedSetting, InputOptions};
pub use sets::ActionSets;

pub mod codes {
    pub const MAP: &str = "input.map";
    pub const EVENTS: &str = "input.events";
    /// A player's bindings file cannot be read, parsed or written (decision 0510).
    pub const BINDINGS: &str = "input.bindings";
    /// A rebind was refused: the input is bound to another action in the same set.
    pub const BIND_CONFLICT: &str = "input.bind_conflict";
    /// A rebind or reset named an action the action map does not have.
    pub const BIND_UNKNOWN_ACTION: &str = "input.bind_unknown_action";
}

/// The event-log kind of a [`RumbleRequest`] (decision 0515).
pub const RUMBLE_EVENT: &str = "rumble";

/// The controller inputs every headset feeds, per hand (`xr:left/trigger`, ...). A runtime
/// maps each to whatever the controller in hand has (decision 0190).
/// `bumper`, `button_x`, `button_y`, `dpad_left` and `dpad_right` are fed only by controllers
/// that have them (the Steam Frame's, decision 0914); elsewhere they stay 0.
pub const XR_INPUTS: [&str; 14] = [
    "trigger",
    "squeeze",
    "thumbstick_x",
    "thumbstick_y",
    "thumbstick_click",
    "primary",
    "secondary",
    "menu",
    "pinch",
    "bumper",
    "button_x",
    "button_y",
    "dpad_left",
    "dpad_right",
];

pub const MAP_FORMAT: &str = "marionette.input-map";
pub const EVENTS_FORMAT: &str = "marionette.input-events";

/// Turns input on for a scene: the action map file, relative to the scene file.
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
pub struct InputConfig {
    pub action_map: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub input: String,
    #[serde(default = "one")]
    pub scale: f32,
    /// Inputs that must be held for this binding to count (`key:ControlLeft` for Ctrl+S).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modifiers: Vec<String>,
    /// Counts only after the input was held this many ticks (0: at once).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub hold_ticks: u32,
    /// Counts only while the second press of a double tap is held: the press started at most
    /// this many ticks after the previous press started (0: any press).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub double_tap_ticks: u32,
    /// Analog inputs read 0 until their size passes this (0 to under 1), then rise from 0 to
    /// 1 over the rest of the range. A stick axis uses the size of the whole stick (radial).
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub dead_zone: f32,
    /// Response of an analog input after the dead zone: the size to this power. One of
    /// [`CURVES`]; 1 is a straight line, 2 gives fine control near the middle.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub curve: f32,
}

/// The curves a binding may name (`curve`): 0.5 is a square root, the others whole powers.
/// Only these, so the shaped value is computed with products and one square root, which every
/// machine rounds the same way (a power function would not).
pub const CURVES: [f32; 5] = [0.5, 1.0, 2.0, 3.0, 4.0];

impl Binding {
    /// A plain binding: the input alone, scale 1.
    pub fn new(input: &str) -> Self {
        Self {
            input: input.to_string(),
            scale: 1.0,
            modifiers: Vec::new(),
            hold_ticks: 0,
            double_tap_ticks: 0,
            dead_zone: 0.0,
            curve: 1.0,
        }
    }
    /// Shapes the value with a dead zone or a curve.
    pub fn shaped(&self) -> bool {
        self.dead_zone != 0.0 || self.curve != 1.0
    }
    /// Needs the press times of its input (hold or double tap).
    pub fn timed(&self) -> bool {
        self.hold_ticks > 0 || self.double_tap_ticks > 0
    }
}

fn one() -> f32 {
    1.0
}

fn is_zero(v: &u32) -> bool {
    *v == 0
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

fn is_one(v: &f32) -> bool {
    *v == 1.0
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct ActionDef {
    pub bindings: Vec<Binding>,
    /// Action set (decisions 0510, 0516): two actions conflict on a rebind only when their
    /// sets are equal, and [`ActionSets`] says which sets are active. Empty: the default set,
    /// which is always active.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub set: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Resource)]
#[serde(deny_unknown_fields)]
pub struct ActionMap {
    pub format: String,
    pub version: u32,
    pub actions: BTreeMap<String, ActionDef>,
}

/// One input change at a tick: one of a device `input`, a set `action`, typed `text`, an `edit` key.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InputEvent {
    pub tick: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<String>,
    /// A host's answer to a game's request, as JSON text (decision 0665: a model's answer
    /// to an `ask` event). Left out of the schema: hosts write it, agents never need to, and
    /// the tool listing has a pinned size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub answer: Option<String>,
    #[serde(default)]
    pub value: f32,
}

impl InputEvent {
    /// Committed text at `tick` (a typed letter, a composed character, a paste).
    pub fn text(tick: u64, text: &str) -> Self {
        Self {
            tick,
            text: Some(text.to_string()),
            ..Self::default()
        }
    }
    /// A caret or selection key at `tick`.
    pub fn edit(tick: u64, edit: Edit) -> Self {
        Self {
            tick,
            edit: Some(edit.name().to_string()),
            ..Self::default()
        }
    }
    /// A text or edit event (it changes no action and no device).
    pub fn typed(&self) -> bool {
        self.text.is_some() || self.edit.is_some()
    }
    /// A host's answer (decision 0665) at `tick`.
    pub fn answer(tick: u64, json: String) -> Self {
        Self {
            tick,
            answer: Some(json),
            ..Self::default()
        }
    }
    /// An event the recording keeps as it came: text, an edit key or an answer. None of them
    /// is an action value, so a replay must carry them itself.
    pub fn kept_as_is(&self) -> bool {
        self.typed() || self.answer.is_some()
    }
}

/// Longest answer an `answer` event may carry, in bytes.
pub const MAX_ANSWER_BYTES: usize = 8 * 1024;

/// The answers that arrived this tick, in queue order (decision 0665): filled by the input
/// stage from `answer` events and emptied at the start of the next tick. Not registered,
/// hashed or saved, like [`TypedText`]: it is rebuilt from the queue, and the module that
/// reads it turns each answer into an event of the log. A world that never had an answer
/// never gets one.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct Answers(pub Vec<String>);

/// The scripted/recorded event file.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EventsFile {
    pub format: String,
    pub version: u32,
    pub events: Vec<InputEvent>,
}

impl EventsFile {
    pub fn new(events: Vec<InputEvent>) -> Self {
        Self {
            format: EVENTS_FORMAT.into(),
            version: 1,
            events,
        }
    }
    /// Canonical text: one event per line, stable order (by tick, then as recorded).
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "{{\n  \"format\": \"{}\",\n  \"version\": {},\n  \"events\": [\n",
            self.format, self.version
        );
        for (i, e) in self.events.iter().enumerate() {
            let line = serde_json::to_string(e).unwrap_or_default();
            out.push_str("    ");
            out.push_str(&line);
            out.push_str(if i + 1 < self.events.len() { ",\n" } else { "\n" });
        }
        out.push_str("  ]\n}\n");
        out
    }
}

/// Pending events, by tick. Future events survive snapshots.
#[derive(Resource, Serialize, Deserialize, Debug, Clone, Default)]
pub struct InputQueue {
    pub events: BTreeMap<u64, Vec<InputEvent>>,
}

/// Raw device values and directly set actions (not part of the hash: a replay sets actions
/// directly where the original run pressed keys, and both must hash the same).
#[derive(Resource, Serialize, Deserialize, Debug, Clone, Default)]
pub struct DeviceState {
    pub devices: BTreeMap<String, f32>,
    pub direct: BTreeMap<String, f32>,
    /// Tick the current press of an input started, kept only for inputs a hold or double-tap
    /// binding reads (decision 0511), so other games' saved input state stays the same.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pressed_at: BTreeMap<String, u64>,
    /// Tick the press before the current one started (double taps).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub previous_press: BTreeMap<String, u64>,
}

/// The direct action that answers a [`RebindRequest`] for one tick (decision 0510).
pub const REBIND_ACTION: &str = "input.rebind";

/// Values of [`REBIND_ACTION`]: stable, never reused for another meaning.
pub mod rebind_result {
    pub const BOUND: f32 = 1.0;
    pub const SWAPPED: f32 = 2.0;
    pub const RESET: f32 = 3.0;
    pub const CONFLICT: f32 = -1.0;
    pub const CANCELLED: f32 = -2.0;
    pub const UNKNOWN_ACTION: f32 = -3.0;
    pub const NOT_SAVED: f32 = -4.0;
}

/// A game asks the host to rebind an action (decision 0510). The host takes the next key,
/// button or axis, writes the player's bindings file and answers with the direct action
/// `input.rebind`; the input stage then empties `action`. With `reset`, the action's
/// bindings (all actions when `action` is `*`) go back to the shipped map without waiting for
/// a device. Headless runs without a host never answer.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct RebindRequest {
    /// The action to rebind; empty means no request.
    pub action: String,
    /// Which binding of the action: an index into its list; past the end adds one.
    pub slot: u32,
    /// On a conflict inside the action set, give the other action this slot's old binding
    /// instead of refusing.
    pub swap: bool,
    /// Reset to the shipped bindings instead of taking a device input.
    pub reset: bool,
}

/// A game asks the host to shake a pad (decision 0515): each new value of `serial` is one
/// request, as with `ReportRequest`. The input stage logs it as an `EventLog` event of kind
/// [`RUMBLE_EVENT`] (so headless runs and replays show it); the window host reads that event
/// and drives the pad's motors. It is never an input, so it changes nothing a tick computes.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct RumbleRequest {
    /// Raised by one for every request.
    pub serial: u64,
    /// The local player's slot; with players off, any value shakes every pad.
    pub player: u32,
    /// Strength of the heavy, low-frequency motor, 0 to 1.
    pub low: f32,
    /// Strength of the light, high-frequency motor, 0 to 1.
    pub high: f32,
    /// How long it lasts, in seconds (at most [`RumbleRequest::MAX_SECONDS`]).
    pub seconds: f32,
}

impl RumbleRequest {
    pub const MAX_SECONDS: f32 = 10.0;
    /// A strength or duration made safe: not a number is 0, then clamped to `0..=max`.
    pub fn clean(v: f32, max: f32) -> f32 {
        if v.is_finite() { v.clamp(0.0, max) } else { 0.0 }
    }
}

/// Every action change so far, unless the host keeps none ([`keep_recording`]); written out as
/// a replayable events file.
#[derive(Resource, Serialize, Deserialize, Debug, Clone, Default)]
pub struct InputRecording {
    pub events: Vec<InputEvent>,
    /// The host's choice, not state: no save holds it.
    #[serde(skip)]
    off: bool,
}

/// Turns the recording on (as every world starts) or off for a host nobody will ask for it, such
/// as a player's game: axes and poses change every tick, which came to tens of megabytes an hour
/// in memory and again in every save (decision 0774). Off also empties it. Call it every frame:
/// a loaded save brings a recording of its own.
pub fn keep_recording(world: &mut World, keep: bool) {
    match world.get_resource_mut::<InputRecording>() {
        Some(r) if r.off != keep && (keep || r.events.is_empty()) => {}
        Some(mut r) => {
            r.off = !keep;
            if !keep {
                r.events = Vec::new();
            }
        }
        None if keep => {}
        None => world.insert_resource(InputRecording {
            events: Vec::new(),
            off: true,
        }),
    }
}

fn bad(code: &'static str, file: &str, msg: String, fix: &str) -> Errors {
    Diagnostic::error(code, msg)
        .file(file)
        .fix(fix.to_string())
        .into()
}

pub fn parse_map(text: &str, file: &str) -> Result<ActionMap> {
    let invalid = |e: serde_json::Error| {
        Errors::from(
            Diagnostic::error(codes::MAP, format!("invalid action map: {e}"))
                .file(file)
                .at(Some(e.line()), Some(e.column()))
                .fix("see the action map format in engine-input's documentation"),
        )
    };
    let mut doc: serde_json::Value = serde_json::from_str(text).map_err(invalid)?;
    // The engine's migration steps for action maps (decision 0696); none exist yet.
    engine_core::migrate::apply(
        engine_core::migrate::FileKind::InputMap,
        &mut doc,
        engine_core::migrate::ENGINE,
        false,
    );
    let map: ActionMap = serde_json::from_value(doc).map_err(invalid)?;
    if map.format != MAP_FORMAT || map.version != 1 {
        return Err(bad(
            codes::MAP,
            file,
            "not a version 1 action map".into(),
            "set \"format\": \"marionette.input-map\", \"version\": 1",
        ));
    }
    for (name, def) in &map.actions {
        for b in &def.bindings {
            check_input(name, &b.input).map_err(|e| e.with_file(file))?;
            for m in &b.modifiers {
                check_input(name, m).map_err(|e| e.with_file(file))?;
            }
            if !(0.0..1.0).contains(&b.dead_zone) {
                return Err(bad(
                    codes::MAP,
                    file,
                    format!(
                        "action `{name}`: `{}` has dead_zone {}, outside 0 up to 1",
                        b.input, b.dead_zone
                    ),
                    "use a dead_zone from 0 up to (not including) 1, such as 0.15",
                ));
            }
            if !CURVES.contains(&b.curve) {
                return Err(bad(
                    codes::MAP,
                    file,
                    format!("action `{name}`: `{}` has curve {}", b.input, b.curve),
                    "curve is one of 0.5, 1, 2, 3, 4",
                ));
            }
            if b.hold_ticks > 0 && b.double_tap_ticks > 0 {
                return Err(bad(
                    codes::MAP,
                    file,
                    format!(
                        "action `{name}`: `{}` has both hold_ticks and double_tap_ticks",
                        b.input
                    ),
                    "use one of the two per binding; add a second binding for the other",
                ));
            }
        }
    }
    Ok(map)
}

/// Checks one input name of a binding (`key:`, `mouse:`, `pad:`, `axis:`, `xr:`, `window:`).
pub fn check_input(action: &str, input: &str) -> Result<()> {
    let refuse = |msg: String, fix: String| -> Errors { Diagnostic::error(codes::MAP, msg).fix(fix).into() };
    if !["key:", "mouse:", "pad:", "axis:", "xr:", "window:"]
        .iter()
        .any(|p| input.starts_with(p))
    {
        return Err(refuse(
            format!("action `{action}`: unknown input `{input}`"),
            "inputs start with key:, mouse:, pad:, axis:, xr: or window:".into(),
        ));
    }
    if let Some(rest) = input.strip_prefix("xr:") {
        let ok = rest
            .split_once('/')
            .is_some_and(|(hand, name)| (hand == "left" || hand == "right") && XR_INPUTS.contains(&name));
        if !ok {
            return Err(refuse(
                format!("action `{action}`: unknown headset input `{input}`"),
                format!(
                    "use xr:left/<input> or xr:right/<input> with <input> one of {}",
                    XR_INPUTS.join(", ")
                ),
            ));
        }
    }
    Ok(())
}

/// Reads and checks an events file (script or recording).
pub fn parse_events(text: &str, file: &str) -> Result<Vec<InputEvent>> {
    let f: EventsFile = serde_json::from_str(text).map_err(|e| {
        Errors::from(
            Diagnostic::error(codes::EVENTS, format!("invalid input events: {e}"))
                .file(file)
                .at(Some(e.line()), Some(e.column())),
        )
    })?;
    if f.format != EVENTS_FORMAT || f.version != 1 {
        return Err(bad(
            codes::EVENTS,
            file,
            "not a version 1 events file".into(),
            "set \"format\": \"marionette.input-events\", \"version\": 1",
        ));
    }
    check_events(&f.events).map_err(|e| e.with_file(file))?;
    Ok(f.events)
}

pub fn check_events(events: &[InputEvent]) -> Result<()> {
    for (i, e) in events.iter().enumerate() {
        let kinds = [
            e.input.is_some(),
            e.action.is_some(),
            e.text.is_some(),
            e.edit.is_some(),
            e.answer.is_some(),
        ];
        if kinds.iter().filter(|k| **k).count() != 1 {
            return Err(Diagnostic::error(
                codes::EVENTS,
                format!("event {i}: needs exactly one of `input`, `action`, `text`, `edit` and `answer`"),
            )
            .pointer(format!("/events/{i}"))
            .into());
        }
        if let Some(a) = &e.answer
            && (a.is_empty() || a.len() > MAX_ANSWER_BYTES)
        {
            return Err(Diagnostic::error(
                codes::EVENTS,
                format!(
                    "event {i}: answer must be 1 to {MAX_ANSWER_BYTES} bytes, not {}",
                    a.len()
                ),
            )
            .pointer(format!("/events/{i}/answer"))
            .into());
        }
        if let Some(t) = &e.text
            && (t.is_empty() || t.len() > MAX_TEXT_BYTES)
        {
            return Err(Diagnostic::error(
                codes::EVENTS,
                format!(
                    "event {i}: text must be 1 to {MAX_TEXT_BYTES} bytes, not {}",
                    t.len()
                ),
            )
            .pointer(format!("/events/{i}/text"))
            .fix("split a long paste over several events")
            .into());
        }
        if let Some(name) = &e.edit
            && Edit::parse(name).is_none()
        {
            let names: Vec<&str> = Edit::ALL.iter().map(|e| e.name()).collect();
            return Err(
                Diagnostic::error(codes::EVENTS, format!("event {i}: unknown edit `{name}`"))
                    .pointer(format!("/events/{i}/edit"))
                    .fix(format!("edit is one of {}", names.join(", ")))
                    .into(),
            );
        }
        if !e.value.is_finite() {
            return Err(Diagnostic::error(
                codes::EVENTS,
                format!("event {i}: value must be a finite number"),
            )
            .pointer(format!("/events/{i}/value"))
            .into());
        }
    }
    Ok(())
}

/// Queues events to be applied at their ticks. Events for ticks already simulated are an error.
pub fn feed(world: &mut World, events: &[InputEvent]) -> Result<()> {
    check_events(events)?;
    let now = world.resource::<SimClock>().tick;
    if let Some(late) = events.iter().find(|e| e.tick < now) {
        return Err(Diagnostic::error(
            codes::EVENTS,
            format!("event for tick {} but the simulation is at tick {now}", late.tick),
        )
        .fix("events must be at the current tick or later")
        .into());
    }
    let mut q = world.get_resource_or_insert_with(InputQueue::default);
    for e in events {
        q.events.entry(e.tick).or_default().push(e.clone());
    }
    if world.get_resource::<ActionState>().is_none() {
        world.insert_resource(ActionState::default());
    }
    Ok(())
}

/// Every action change so far, as a replayable events file.
pub fn recording(world: &World) -> EventsFile {
    EventsFile::new(
        world
            .get_resource::<InputRecording>()
            .map(|r| r.events.clone())
            .unwrap_or_default(),
    )
}

pub struct InputModule;

/// [`Saved`] for a rollback checkpoint: the recording by its length only.
#[derive(Serialize, Deserialize)]
struct Checkpoint {
    queue: InputQueue,
    devices: DeviceState,
    recorded: usize,
    #[serde(default, skip_serializing_if = "options::ToggleLatch::is_empty")]
    toggles: options::ToggleLatch,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    queue: InputQueue,
    devices: DeviceState,
    recording: InputRecording,
    /// Toggled actions (decision 0689); left out when empty, so other saves keep their bytes.
    #[serde(default, skip_serializing_if = "options::ToggleLatch::is_empty")]
    toggles: options::ToggleLatch,
}

impl Module for InputModule {
    fn name(&self) -> &'static str {
        "input"
    }

    fn register(&self, r: &mut Registry) {
        r.register_resource::<InputConfig>();
        r.register_resource::<ActionState>();
        r.register_resource::<RebindRequest>();
        r.register_resource::<RumbleRequest>();
        r.register_resource::<ActionSets>();
        r.register_resource::<GameSpeedSetting>();
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        use engine_core::sets::InputSet;
        schedule.add_systems(apply_input.in_set(InputSet::Devices).in_set(InputApplied));
        schedule.add_systems(
            log_rumble
                .in_set(InputSet::Devices)
                .after(InputApplied)
                .before(options::apply_game_speed),
        );
        schedule.add_systems(
            options::apply_game_speed
                .in_set(InputSet::Devices)
                .after(InputApplied),
        );
    }

    /// The action map file `InputConfig` names is read when the world is built (decision 0351).
    fn reload_on_edit(&self) -> &'static [&'static str] {
        &["InputConfig"]
    }

    fn init(&self, world: &mut World) -> Result<()> {
        let Some(cfg) = world.get_resource::<InputConfig>().cloned() else {
            return Ok(());
        };
        let dir = world
            .get_resource::<SceneDir>()
            .map(|d| d.0.clone())
            .unwrap_or_default();
        let path = dir.join(&cfg.action_map);
        let text = engine_host::files::read_to_string(&path).map_err(|e| {
            bad(
                codes::MAP,
                &cfg.action_map,
                format!("cannot read action map {}: {e}", cfg.action_map),
                "the path is relative to the scene file",
            )
        })?;
        let map = parse_map(&text, &cfg.action_map)?;
        world.insert_resource(map);
        if world.get_resource::<ActionState>().is_none() {
            world.insert_resource(ActionState::default());
        }
        Ok(())
    }

    /// The action map file is read again when it changed (decision 0540); a map that fails
    /// to read or parse keeps the old one.
    fn reload_assets(&self, world: &mut World, changed: &engine_core::reload::AssetChanges) -> Result<()> {
        let Some(cfg) = world.get_resource::<InputConfig>() else {
            return Ok(());
        };
        if !changed.touches(&cfg.action_map) {
            return Ok(());
        }
        let shown = cfg.action_map.clone();
        let dir = world
            .get_resource::<SceneDir>()
            .map(|d| d.0.clone())
            .unwrap_or_default();
        let text = engine_host::files::read_to_string(&dir.join(&shown)).map_err(|e| {
            bad(
                codes::MAP,
                &shown,
                format!("cannot read action map {shown}: {e}"),
                "the old action map stays in use",
            )
        })?;
        world.insert_resource(parse_map(&text, &shown)?);
        Ok(())
    }

    /// Queued events, held devices and the recording are the play session's input, not the
    /// scene's: they move into the next scene (decision 0348), so scripted input, a replay or
    /// a held key goes on across a scene change. Action values move too when the new scene
    /// has an action map, so a key held through the change is not pressed again.
    fn carry_over(&self, old: &mut World, new: &mut World) {
        if let Some(q) = old.remove_resource::<InputQueue>() {
            new.insert_resource(q);
        }
        if let Some(d) = old.remove_resource::<DeviceState>() {
            new.insert_resource(d);
        }
        if let Some(r) = old.remove_resource::<InputRecording>() {
            new.insert_resource(r);
        }
        if let Some(t) = old.remove_resource::<options::ToggleLatch>() {
            new.insert_resource(t);
        }
        if new.contains_resource::<ActionState>()
            && let Some(a) = old.remove_resource::<ActionState>()
        {
            new.insert_resource(a);
        }
    }

    fn save(&self, world: &World) -> Option<Vec<u8>> {
        let saved = Saved {
            queue: world.get_resource::<InputQueue>().cloned().unwrap_or_default(),
            devices: world.get_resource::<DeviceState>().cloned().unwrap_or_default(),
            recording: world
                .get_resource::<InputRecording>()
                .cloned()
                .unwrap_or_default(),
            toggles: world
                .get_resource::<options::ToggleLatch>()
                .cloned()
                .unwrap_or_default(),
        };
        Some(serde_json::to_vec(&saved).unwrap_or_default())
    }

    /// Like `save`, but the recording only by its length: it only grows during a run, so a
    /// rewind cuts the one of the world being left back to it (decision 0567). Copying the whole
    /// recording every tick made a ten-minute rollback match slower by the minute.
    fn checkpoint(&self, world: &World) -> Option<Vec<u8>> {
        let c = Checkpoint {
            queue: world.get_resource::<InputQueue>().cloned().unwrap_or_default(),
            devices: world.get_resource::<DeviceState>().cloned().unwrap_or_default(),
            recorded: world
                .get_resource::<InputRecording>()
                .map_or(0, |r| r.events.len()),
            toggles: world
                .get_resource::<options::ToggleLatch>()
                .cloned()
                .unwrap_or_default(),
        };
        Some(serde_json::to_vec(&c).unwrap_or_default())
    }

    fn rewind(&self, old: &mut World, new: &mut World, bytes: &[u8]) -> Result<()> {
        let c: Checkpoint = serde_json::from_slice(bytes).map_err(|e| {
            Errors::from(Diagnostic::error(
                codes::EVENTS,
                format!("cannot restore input state: {e}"),
            ))
        })?;
        let mut recording = old
            .get_resource_mut::<InputRecording>()
            .map(|mut r| std::mem::take(&mut *r))
            .unwrap_or_default();
        recording.events.truncate(c.recorded);
        new.insert_resource(c.queue);
        new.insert_resource(c.devices);
        new.insert_resource(recording);
        if c.toggles.is_empty() {
            new.remove_resource::<options::ToggleLatch>();
        } else {
            new.insert_resource(c.toggles);
        }
        Ok(())
    }

    fn load(&self, world: &mut World, bytes: &[u8]) -> Result<()> {
        let s: Saved = serde_json::from_slice(bytes).map_err(|e| {
            Errors::from(Diagnostic::error(
                codes::EVENTS,
                format!("cannot restore input state: {e}"),
            ))
        })?;
        world.insert_resource(s.queue);
        world.insert_resource(s.devices);
        world.insert_resource(s.recording);
        if s.toggles.is_empty() {
            world.remove_resource::<options::ToggleLatch>();
        } else {
            world.insert_resource(s.toggles);
        }
        Ok(())
    }
}

/// The system that recomputes `ActionState` each tick. Systems that add their own presses for
/// the tick (a world UI canvas's clicks) run `.after(InputApplied)` in `Stage::Input`.
#[derive(bevy_ecs::schedule::SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct InputApplied;

/// Applies this tick's events and recomputes every action value.
fn apply_input(world: &mut World) {
    if world.get_resource::<ActionState>().is_none() {
        return;
    }
    let tick = world.resource::<SimClock>().tick;
    let due = world
        .get_resource_mut::<InputQueue>()
        .and_then(|mut q| q.events.remove(&tick))
        .unwrap_or_default();
    let mut dev = world.remove_resource::<DeviceState>().unwrap_or_default();
    typed_text(world, &due);
    answers(world, &due);
    // A player's input options (decision 0689); a toggle's state is taken out like the devices.
    let mut latch = world.remove_resource::<options::ToggleLatch>();
    let opts = world.get_resource::<InputOptions>().filter(|o| !o.is_default());
    let map = world.get_resource::<ActionMap>();
    for e in &due {
        match (&e.input, &e.action) {
            (Some(i), _) => {
                let was = dev.devices.get(i).copied().unwrap_or(0.0);
                // With inputs read from others, any press may start a hold or a double tap.
                if was <= PRESSED
                    && e.value > PRESSED
                    && map.is_some_and(|m| {
                        timed_input(m, split_player(i).1) || opts.is_some_and(InputOptions::remaps)
                    })
                    && let Some(start) = dev.pressed_at.insert(i.clone(), tick)
                {
                    dev.previous_press.insert(i.clone(), start);
                }
                dev.devices.insert(i.clone(), e.value);
            }
            (_, Some(a)) => {
                dev.direct.insert(a.clone(), e.value);
            }
            _ => {}
        }
    }
    let mut values = BTreeMap::new();
    if let Some(map) = map {
        for (name, def) in &map.actions {
            let sum: f32 = def
                .bindings
                .iter()
                .map(|b| binding_value(b, &dev, tick, "", opts))
                .sum();
            values.insert(name.clone(), sum.clamp(-1.0, 1.0));
        }
        // Local players (decision 0515): each slot that fed a pad gets its own copy of every
        // action that has a pad binding, `p<slot>.<action>`, from that slot's pad alone.
        for slot in pad_slots(&dev) {
            let prefix = format!("p{slot}:");
            for (name, def) in &map.actions {
                if !def.bindings.iter().any(|b| is_pad(&b.input)) {
                    continue;
                }
                let sum: f32 = def
                    .bindings
                    .iter()
                    .filter(|b| is_pad(&b.input))
                    .map(|b| binding_value(b, &dev, tick, &prefix, opts))
                    .sum();
                values.insert(format!("p{slot}.{name}"), sum.clamp(-1.0, 1.0));
            }
        }
    }
    // Toggled actions (decision 0689): a press flips them, before directly set actions, so a
    // replay, which sets every action directly, gives the same values whatever the options.
    if let Some(o) = opts.filter(|o| !o.toggle.is_empty()) {
        let latch = latch.get_or_insert_with(options::ToggleLatch::default);
        for (name, v) in values.iter_mut() {
            if o.toggles(name) {
                latch.apply(name, v);
            }
        }
    }
    // The held value, not this tick's events: two equal answers in a row are one change, so
    // a recording holds only the first.
    if dev.direct.get(REBIND_ACTION).is_some_and(|v| *v != 0.0)
        && let Some(mut request) = world.get_resource_mut::<RebindRequest>()
    {
        request.action.clear();
    }
    for (a, v) in &dev.direct {
        values.insert(a.clone(), *v);
    }
    // Action sets (decision 0516): actions of a set that is not active read 0.
    sets::gate(world, &mut values);
    let mut state = world.resource_mut::<ActionState>();
    let old = std::mem::take(&mut state.values);
    // Text, edit and answer events are recorded as they came (decisions 0513, 0665): they
    // are not action values, so a replay must carry them itself.
    let mut changes: Vec<InputEvent> = due.iter().filter(|e| e.kept_as_is()).cloned().collect();
    for (a, v) in &values {
        // A directly set action first set to 0 is recorded too: the action then exists in
        // the hashed `ActionState`, and a replay must make it exist as well (decision 0518).
        let first_direct = !old.contains_key(a) && dev.direct.contains_key(a);
        if first_direct || old.get(a).copied().unwrap_or(0.0) != *v {
            changes.push(InputEvent {
                tick,
                action: Some(a.clone()),
                value: *v,
                ..InputEvent::default()
            });
        }
    }
    state.previous = old;
    state.values = values;
    world.insert_resource(dev);
    if let Some(latch) = latch {
        world.insert_resource(latch);
    }
    if !changes.is_empty() {
        let mut recording = world.get_resource_or_insert_with(InputRecording::default);
        if !recording.off {
            recording.events.extend(changes);
        }
    }
}

/// This tick's answers into [`Answers`] (decision 0665). A world that never had an answer
/// gets no resource, so every other scene holds nothing new.
fn answers(world: &mut World, due: &[InputEvent]) {
    let mut arrived = due.iter().filter_map(|e| e.answer.as_deref()).peekable();
    match world.get_resource_mut::<Answers>() {
        Some(mut a) => {
            if !a.0.is_empty() {
                a.0.clear();
            }
            a.0.extend(arrived.map(str::to_string));
        }
        None => {
            if arrived.peek().is_some() {
                let list = arrived.map(str::to_string).collect();
                world.insert_resource(Answers(list));
            }
        }
    }
}

/// This tick's text and edit events into [`TypedText`] (decision 0513), at most
/// [`MAX_TYPED_PER_TICK`]. A world that never had one gets no resource, so scenes without text
/// entry hold nothing new.
fn typed_text(world: &mut World, due: &[InputEvent]) {
    let typed = due.iter().filter_map(|e| match (&e.text, &e.edit) {
        (Some(t), _) => Some(Typed::Text(t.clone())),
        (_, Some(name)) => Edit::parse(name).map(Typed::Edit),
        _ => None,
    });
    match world.get_resource_mut::<TypedText>() {
        Some(mut t) => {
            if !t.0.is_empty() {
                t.0.clear();
            }
            t.0.extend(typed.take(MAX_TYPED_PER_TICK));
        }
        None => {
            let list: Vec<Typed> = typed.take(MAX_TYPED_PER_TICK).collect();
            if !list.is_empty() {
                world.insert_resource(TypedText(list));
            }
        }
    }
}

/// Whether a hold or double-tap binding reads `input`'s press times.
fn timed_input(map: &ActionMap, input: &str) -> bool {
    map.actions
        .values()
        .flat_map(|d| &d.bindings)
        .any(|b| b.timed() && b.input == input)
}

/// One binding's contribution this tick: the device value times the scale, when its
/// modifiers are held and its hold or double tap is met (decision 0511). With a `prefix`
/// (`p1:`) a pad input is read from that local player's pad; keys and the rest are read as
/// they are.
fn binding_value(
    b: &Binding,
    dev: &DeviceState,
    tick: u64,
    prefix: &str,
    opts: Option<&InputOptions>,
) -> f32 {
    let named = device_name(prefix, &b.input);
    // The input the player's options read for this binding (decision 0689).
    let source = match opts.map(|o| o.source(named.as_ref())) {
        Some(None) => return 0.0,
        Some(Some(src)) => Some(src),
        None => None,
    };
    let own: &str = source.as_deref().unwrap_or(named.as_ref());
    let raw = dev.devices.get(own).copied().unwrap_or(0.0);
    if raw == 0.0 {
        return 0.0;
    }
    let held = |i: &String| {
        let name = device_name(prefix, i);
        let value = match opts {
            Some(o) => o
                .source(name.as_ref())
                .and_then(|src| dev.devices.get(src.as_ref()).copied()),
            None => dev.devices.get(name.as_ref()).copied(),
        };
        value.unwrap_or(0.0) > PRESSED
    };
    if !b.modifiers.iter().all(held) {
        return 0.0;
    }
    let hold_ticks = if opts.is_some_and(|o| o.press_for_hold) {
        0
    } else {
        b.hold_ticks
    };
    if hold_ticks > 0 || b.double_tap_ticks > 0 {
        let Some(start) = dev.pressed_at.get(own).copied().filter(|_| raw > PRESSED) else {
            return 0.0;
        };
        if hold_ticks > 0 && tick.saturating_sub(start) < u64::from(hold_ticks) {
            return 0.0;
        }
        if b.double_tap_ticks > 0 {
            let tapped = dev
                .previous_press
                .get(own)
                .is_some_and(|p| start.saturating_sub(*p) <= u64::from(b.double_tap_ticks));
            if !tapped {
                return 0.0;
            }
        }
    }
    let dead_zone = opts.map_or(b.dead_zone, |o| o.dead_zone_of(own, b.dead_zone));
    let value = if dead_zone != 0.0 || b.curve != 1.0 {
        let partner = stick_partner(own).map_or(0.0, |p| dev.devices.get(&p).copied().unwrap_or(0.0));
        shape(raw, partner, dead_zone, b.curve)
    } else {
        raw
    };
    let value = opts.map_or(value, |o| o.sensitive(own, value));
    value * b.scale
}

/// The device input a binding reads: the input itself, or a local player's copy of a pad
/// input (`p<slot>:` prefix). Borrowed unless prefixed, so the shared path allocates nothing
/// per binding per tick (allocation budget, decision 0363).
fn device_name<'a>(prefix: &str, input: &'a str) -> std::borrow::Cow<'a, str> {
    if !prefix.is_empty() && is_pad(input) {
        std::borrow::Cow::Owned(format!("{prefix}{input}"))
    } else {
        std::borrow::Cow::Borrowed(input)
    }
}

/// Whether a device input comes from a pad (not the mouse, whose axes are not sticks).
fn is_pad(input: &str) -> bool {
    input.starts_with("pad:") || (input.starts_with("axis:") && !input.starts_with("axis:Mouse"))
}

/// Splits `p<slot>:<input>` (a local player's pad) into the slot and the input; any other
/// name comes back whole with no slot.
pub fn split_player(input: &str) -> (Option<u8>, &str) {
    let Some(rest) = input.strip_prefix('p') else {
        return (None, input);
    };
    let Some((digits, base)) = rest.split_once(':') else {
        return (None, input);
    };
    match digits.parse::<u8>() {
        Ok(slot) if !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit()) => (Some(slot), base),
        _ => (None, input),
    }
}

/// The local-player slots that have fed any pad input so far, ascending.
fn pad_slots(dev: &DeviceState) -> Vec<u8> {
    let mut slots: Vec<u8> = dev.devices.keys().filter_map(|k| split_player(k).0).collect();
    slots.sort_unstable();
    slots.dedup();
    slots
}

/// The other axis of a stick: `LeftStickX` with `LeftStickY` and back (keeping a `p<slot>:`).
fn stick_partner(input: &str) -> Option<String> {
    let swap = |from: &str, to: &str| input.strip_suffix(from).map(|head| format!("{head}{to}"));
    if !input.contains("axis:") {
        return None;
    }
    swap("StickX", "StickY").or_else(|| swap("StickY", "StickX"))
}

/// A stick or trigger value after the dead zone and the curve (decision 0515). `partner` is
/// the other axis of the same stick (0 for a lone axis or a button): the dead zone is round,
/// judged on the size of the whole stick, and this axis keeps its share of the direction.
/// Inside the dead zone the result is 0; past it the size rises from 0 to 1 over the rest of
/// the range, then follows `curve`. Plain products, one division and one square root, so the
/// result is the same on every machine.
pub fn shape(value: f32, partner: f32, dead_zone: f32, curve: f32) -> f32 {
    let size = (value * value + partner * partner).sqrt();
    if size == 0.0 || size <= dead_zone {
        return 0.0;
    }
    let t = ((size - dead_zone) / (1.0 - dead_zone)).min(1.0);
    let curved = if curve == 0.5 {
        t.sqrt()
    } else if curve == 2.0 {
        t * t
    } else if curve == 3.0 {
        t * t * t
    } else if curve == 4.0 {
        (t * t) * (t * t)
    } else {
        t
    };
    value / size * curved
}

/// Puts each new [`RumbleRequest`] in the event log (decision 0515). The first look only
/// remembers the serial, so a scene that starts with a request already counted asks for
/// nothing.
fn log_rumble(
    request: Option<Res<RumbleRequest>>,
    clock: Res<SimClock>,
    mut seen: Local<Option<u64>>,
    mut log: Option<ResMut<engine_core::module::EventLog>>,
) {
    let Some(r) = request else {
        return;
    };
    let before = seen.replace(r.serial);
    if before.is_some_and(|b| r.serial > b)
        && let Some(log) = log.as_mut()
    {
        log.push(
            clock.tick,
            RUMBLE_EVENT,
            None,
            None,
            serde_json::json!({
                "player": r.player,
                "low": RumbleRequest::clean(r.low, 1.0),
                "high": RumbleRequest::clean(r.high, 1.0),
                "seconds": RumbleRequest::clean(r.seconds, RumbleRequest::MAX_SECONDS),
            }),
        );
    }
}

/// Reads an events file from disk.
pub fn load_events(path: &Path, shown: &str) -> Result<Vec<InputEvent>> {
    let text = engine_host::files::read_to_string(path).map_err(|e| {
        bad(
            codes::EVENTS,
            shown,
            format!("cannot read {shown}: {e}"),
            "check the path",
        )
    })?;
    parse_events(&text, shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map_error(text: &str) -> engine_core::Diagnostic {
        let e = parse_map(text, "a.actions.json").expect_err("must be refused");
        assert_eq!(e.0.len(), 1);
        e.0[0].clone()
    }

    #[test]
    fn a_valid_map_parses_with_default_scale() {
        let m = parse_map(
            r#"{"format":"marionette.input-map","version":1,"actions":{"jump":{"bindings":[{"input":"key:Space"}]}}}"#,
            "a.actions.json",
        )
        .unwrap();
        assert_eq!(m.actions["jump"].bindings[0].scale, 1.0);
    }

    #[test]
    fn broken_json_reports_its_position() {
        let d =
            map_error("{\n  \"format\": \"marionette.input-map\",\n  \"version\": 1,\n  \"actions\": {,}\n}");
        assert_eq!(d.code, codes::MAP);
        assert_eq!(d.file.as_deref(), Some("a.actions.json"));
        assert_eq!(d.line, Some(4));
    }

    #[test]
    fn wrong_format_or_version_is_refused() {
        let d = map_error(r#"{"format":"something-else","version":1,"actions":{}}"#);
        assert!(d.message.contains("not a version 1 action map"), "{}", d.message);
        let d = map_error(r#"{"format":"marionette.input-map","version":2,"actions":{}}"#);
        assert!(d.message.contains("not a version 1 action map"), "{}", d.message);
    }

    #[test]
    fn unknown_fields_and_inputs_are_refused() {
        let d = map_error(r#"{"format":"marionette.input-map","version":1,"actions":{},"extra":1}"#);
        assert!(d.message.contains("unknown field"), "{}", d.message);
        let d = map_error(
            r#"{"format":"marionette.input-map","version":1,"actions":{"fire":{"bindings":[{"input":"joystick:Trigger"}]}}}"#,
        );
        assert!(
            d.message
                .contains("action `fire`: unknown input `joystick:Trigger`"),
            "{}",
            d.message
        );
    }

    #[test]
    fn window_focus_is_a_bindable_input() {
        let map = parse_map(
            r#"{"format":"marionette.input-map","version":1,"actions":{"focused":{"bindings":[{"input":"window:Focus"}]}}}"#,
            "t",
        );
        assert!(map.is_ok());
    }

    /// Runs the input stage over `presses` (tick, input, value) and returns `action`'s value
    /// on each tick up to `ticks`.
    fn values(map: &str, presses: &[(u64, &str, f32)], action: &str, ticks: u64) -> Vec<f32> {
        let mut w = World::new();
        w.insert_resource(parse_map(map, "t").unwrap());
        w.insert_resource(ActionState::default());
        w.insert_resource(SimClock { tick: 0 });
        let events: Vec<InputEvent> = presses
            .iter()
            .map(|(tick, i, v)| InputEvent {
                tick: *tick,
                input: Some((*i).into()),
                action: None,
                value: *v,
                ..InputEvent::default()
            })
            .collect();
        feed(&mut w, &events).unwrap();
        (0..ticks)
            .map(|t| {
                w.resource_mut::<SimClock>().tick = t;
                apply_input(&mut w);
                w.resource::<ActionState>().value(action)
            })
            .collect()
    }

    #[test]
    fn modifiers_hold_and_double_tap_gate_a_binding() {
        let ctrl_s = r#"{"format":"marionette.input-map","version":1,"actions":{"save":{"bindings":[
            {"input":"key:KeyS","modifiers":["key:ControlLeft"]}]}}}"#;
        let v = values(
            ctrl_s,
            &[
                (1, "key:KeyS", 1.0),
                (2, "key:ControlLeft", 1.0),
                (3, "key:KeyS", 0.0),
            ],
            "save",
            4,
        );
        assert_eq!(v, [0.0, 0.0, 1.0, 0.0]);
        let hold = r#"{"format":"marionette.input-map","version":1,"actions":{"use":{"bindings":[
            {"input":"key:KeyE","hold_ticks":3}]}}}"#;
        let v = values(hold, &[(1, "key:KeyE", 1.0), (6, "key:KeyE", 0.0)], "use", 7);
        assert_eq!(v, [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0]);
        let tap = r#"{"format":"marionette.input-map","version":1,"actions":{"dash":{"bindings":[
            {"input":"key:KeyW","double_tap_ticks":4}]}}}"#;
        let quick = [
            (1, "key:KeyW", 1.0),
            (2, "key:KeyW", 0.0),
            (4, "key:KeyW", 1.0),
            (6, "key:KeyW", 0.0),
        ];
        assert_eq!(
            values(tap, &quick, "dash", 7),
            [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0]
        );
        let slow = [(1, "key:KeyW", 1.0), (2, "key:KeyW", 0.0), (8, "key:KeyW", 1.0)];
        assert_eq!(values(tap, &slow, "dash", 9)[8], 0.0);
        let both = r#"{"format":"marionette.input-map","version":1,"actions":{"x":{"bindings":[
            {"input":"key:KeyW","double_tap_ticks":4,"hold_ticks":2}]}}}"#;
        assert!(
            map_error(both)
                .message
                .contains("both hold_ticks and double_tap_ticks")
        );
    }

    /// Decision 0774: a player's game keeps no recording, not in memory and not in its saves,
    /// also after a save that holds one is loaded and after a rewind.
    #[test]
    fn a_host_can_keep_no_recording() {
        let press = |tick| InputEvent {
            tick,
            action: Some("jump".into()),
            value: (tick % 2) as f32,
            ..InputEvent::default()
        };
        let play = |w: &mut World, ticks: std::ops::Range<u64>| {
            for t in ticks {
                w.resource_mut::<SimClock>().tick = t;
                feed(w, &[press(t)]).unwrap();
                apply_input(w);
            }
        };
        let mut w = World::new();
        w.insert_resource(ActionState::default());
        w.insert_resource(SimClock { tick: 0 });
        play(&mut w, 0..10);
        let recorded = InputModule.save(&w).unwrap();
        assert_eq!(recording(&w).events.len(), 10, "on unless a host says otherwise");

        keep_recording(&mut w, false);
        play(&mut w, 10..20);
        assert!(recording(&w).events.is_empty());
        assert!(InputModule.save(&w).unwrap().len() < recorded.len());

        InputModule.load(&mut w, &recorded).unwrap();
        keep_recording(&mut w, false);
        play(&mut w, 20..30);
        assert!(recording(&w).events.is_empty());

        let point = InputModule.checkpoint(&w).unwrap();
        let mut back = World::new();
        back.insert_resource(ActionState::default());
        back.insert_resource(SimClock { tick: 30 });
        InputModule.rewind(&mut w, &mut back, &point).unwrap();
        play(&mut back, 30..40);
        assert!(recording(&back).events.is_empty(), "off outlives a rewind");

        keep_recording(&mut back, true);
        play(&mut back, 40..50);
        assert_eq!(recording(&back).events.len(), 10);
    }

    #[test]
    fn a_nonzero_rebind_answer_empties_the_request() {
        let mut w = World::new();
        w.insert_resource(ActionState::default());
        w.insert_resource(SimClock { tick: 2 });
        w.insert_resource(RebindRequest {
            action: "jump".into(),
            ..Default::default()
        });
        let answer = |tick, value| InputEvent {
            tick,
            input: None,
            action: Some(REBIND_ACTION.into()),
            value,
            ..InputEvent::default()
        };
        feed(&mut w, &[answer(2, rebind_result::BOUND), answer(3, 0.0)]).unwrap();
        apply_input(&mut w);
        assert!(w.resource::<RebindRequest>().action.is_empty());
        assert_eq!(w.resource::<ActionState>().value(REBIND_ACTION), 1.0);

        // Asked again and answered the same on the next tick: a recording holds one change
        // for both, and its replay has to empty the second request too.
        w.resource_mut::<RebindRequest>().action = "save".into();
        w.resource_mut::<SimClock>().tick = 3;
        feed(&mut w, &[answer(3, rebind_result::BOUND), answer(4, 0.0)]).unwrap();
        let replay = w.resource::<DeviceState>().clone();
        apply_input(&mut w);
        assert!(w.resource::<RebindRequest>().action.is_empty());
        assert_eq!(
            recording(&w).events.iter().filter(|e| e.tick == 3).count(),
            0,
            "nothing changed for the recording"
        );
        w.insert_resource(replay);
        w.insert_resource(InputQueue::default());
        w.resource_mut::<RebindRequest>().action = "save".into();
        apply_input(&mut w);
        assert!(w.resource::<RebindRequest>().action.is_empty(), "replayed");
    }

    #[test]
    fn events_need_exactly_one_target_and_a_finite_value() {
        let both = InputEvent {
            tick: 0,
            input: Some("key:KeyA".into()),
            action: Some("left".into()),
            value: 1.0,
            ..InputEvent::default()
        };
        let e = check_events(&[both]).unwrap_err();
        assert_eq!(e.0[0].pointer.as_deref(), Some("/events/0"));
        let nan = InputEvent {
            tick: 0,
            input: Some("key:KeyA".into()),
            action: None,
            value: f32::NAN,
            ..InputEvent::default()
        };
        let e = check_events(&[nan]).unwrap_err();
        assert_eq!(e.0[0].pointer.as_deref(), Some("/events/0/value"));
        let e = parse_events(
            r#"{"format":"marionette.input-events","version":3,"events":[]}"#,
            "x.inputs.json",
        )
        .unwrap_err();
        assert_eq!(e.0[0].code, codes::EVENTS);
    }

    #[test]
    fn shaping_has_pinned_values() {
        // Dead zone 0.25, straight line: 0.25 and under is 0, 0.625 is halfway, 1 is 1.
        assert_eq!(shape(0.25, 0.0, 0.25, 1.0), 0.0);
        assert_eq!(shape(0.625, 0.0, 0.25, 1.0), 0.5);
        assert_eq!(shape(1.0, 0.0, 0.25, 1.0), 1.0);
        assert_eq!(shape(-0.625, 0.0, 0.25, 1.0), -0.5);
        // Curves on the full range.
        assert_eq!(shape(0.5, 0.0, 0.0, 2.0), 0.25);
        assert_eq!(shape(0.5, 0.0, 0.0, 3.0), 0.125);
        assert_eq!(shape(0.5, 0.0, 0.0, 4.0), 0.0625);
        assert_eq!(shape(0.25, 0.0, 0.0, 0.5), 0.5);
        assert_eq!(shape(-0.25, 0.0, 0.0, 0.5), -0.5);
        // Radial: a stick pushed 0.2 right and 0.2 up has size 0.2828, inside a 0.3 zone, though
        // each axis alone is under it too; 0.3 right and 0.3 up is outside and keeps its angle.
        assert_eq!(shape(0.2, 0.2, 0.3, 1.0), 0.0);
        let x = shape(0.3, 0.3, 0.2, 1.0);
        assert_eq!(x, shape(0.3, 0.3, 0.2, 1.0), "both axes keep the same share");
        assert!(x > 0.0 && x < 0.3_f32.hypot(0.3));
        // Past full tilt (a square-gate pad in a corner) the size stays 1: each axis is 1/sqrt 2.
        assert_eq!(
            shape(1.0, 1.0, 0.1, 1.0).to_bits(),
            (1.0_f32 / 2.0_f32.sqrt()).to_bits()
        );
    }

    #[test]
    fn a_dead_zone_and_curve_shape_an_axis_binding() {
        let map = r#"{"format":"marionette.input-map","version":1,"actions":{"move_x":{"bindings":[
            {"input":"axis:LeftStickX","dead_zone":0.25},
            {"input":"key:KeyD"}]}}}"#;
        let v = values(
            map,
            &[
                (1, "axis:LeftStickX", 0.2),
                (2, "axis:LeftStickX", 0.625),
                (3, "axis:LeftStickX", 0.0),
                (3, "key:KeyD", 1.0),
            ],
            "move_x",
            4,
        );
        // A key is not an analog input; its binding has no dead zone.
        assert_eq!(v, [0.0, 0.0, 0.5, 1.0]);
        // The other axis of the stick counts for the radial zone.
        let both = r#"{"format":"marionette.input-map","version":1,"actions":{"move_x":{"bindings":[
            {"input":"axis:LeftStickX","dead_zone":0.3}]}}}"#;
        let v = values(
            both,
            &[
                (1, "axis:LeftStickX", 0.25),
                (2, "axis:LeftStickY", 0.25),
                (3, "axis:LeftStickY", 0.0),
            ],
            "move_x",
            4,
        );
        assert_eq!(v[1], shape(0.25, 0.0, 0.3, 1.0));
        assert_eq!(v[1], 0.0);
        // 0.25 right and 0.25 up is size 0.354, outside the zone though each axis is not.
        assert_eq!(v[2], shape(0.25, 0.25, 0.3, 1.0));
        assert!(v[2] > 0.0, "{v:?}");
    }

    #[test]
    fn dead_zone_and_curve_are_checked() {
        let m = |b: &str| {
            format!(
                r#"{{"format":"marionette.input-map","version":1,"actions":{{"a":{{"bindings":[{{"input":"axis:LeftStickX",{b}}}]}}}}}}"#
            )
        };
        assert!(parse_map(&m(r#""dead_zone":0.2,"curve":2"#), "t").is_ok());
        assert!(map_error(&m(r#""dead_zone":1"#)).message.contains("dead_zone"));
        assert!(map_error(&m(r#""dead_zone":-0.1"#)).message.contains("dead_zone"));
        assert!(map_error(&m(r#""curve":1.5"#)).message.contains("curve"));
        // Written out only when set, so shipped maps stay as they are.
        let plain = parse_map(&m(r#""scale":1"#), "t").unwrap();
        let text = serde_json::to_string(&plain).unwrap();
        assert!(!text.contains("dead_zone") && !text.contains("curve"), "{text}");
    }

    #[test]
    fn player_names_split_into_slot_and_input() {
        assert_eq!(split_player("p1:pad:South"), (Some(1), "pad:South"));
        assert_eq!(split_player("p12:axis:LeftStickX"), (Some(12), "axis:LeftStickX"));
        assert_eq!(split_player("pad:South"), (None, "pad:South"));
        assert_eq!(split_player("p:pad:South"), (None, "p:pad:South"));
        assert_eq!(split_player("pa1:x"), (None, "pa1:x"));
    }

    #[test]
    fn two_pads_drive_two_players_and_the_plain_action_stays_apart() {
        let map = r#"{"format":"marionette.input-map","version":1,"actions":{
            "move_x":{"bindings":[{"input":"axis:LeftStickX","dead_zone":0.2},{"input":"key:KeyD"}]},
            "jump":{"bindings":[{"input":"pad:South"},{"input":"key:Space"}]},
            "pause":{"bindings":[{"input":"key:Escape"}]}}}"#;
        let mut w = World::new();
        w.insert_resource(parse_map(map, "t").unwrap());
        w.insert_resource(ActionState::default());
        w.insert_resource(SimClock { tick: 0 });
        let ev = |tick, input: &str, value| InputEvent {
            tick,
            input: Some(input.into()),
            action: None,
            value,
            ..InputEvent::default()
        };
        feed(
            &mut w,
            &[
                ev(1, "p0:axis:LeftStickX", 1.0),
                ev(1, "p1:axis:LeftStickX", -0.5),
                ev(1, "p1:pad:South", 1.0),
                ev(2, "p1:pad:South", 0.0),
                ev(2, "p1:axis:LeftStickX", 0.1),
                ev(3, "key:KeyD", 1.0),
            ],
        )
        .unwrap();
        let mut seen = Vec::new();
        for t in 0..4 {
            w.resource_mut::<SimClock>().tick = t;
            apply_input(&mut w);
            let a = w.resource::<ActionState>();
            seen.push([
                a.value("p0.move_x"),
                a.value("p1.move_x"),
                a.value("p1.jump"),
                a.value("move_x"),
            ]);
        }
        assert_eq!(seen[0], [0.0; 4], "nobody joined yet");
        assert_eq!(seen[1], [1.0, -0.375, 1.0, 0.0]);
        assert_eq!(seen[2], [1.0, 0.0, 0.0, 0.0], "0.1 is inside the dead zone");
        // The keyboard drives the plain action only; slots read pads only; no `pause` copies.
        assert_eq!(seen[3], [1.0, 0.0, 0.0, 1.0]);
        let a = w.resource::<ActionState>();
        assert!(!a.values.contains_key("p0.pause") && !a.values.contains_key("p1.pause"));
    }

    #[test]
    fn a_rumble_request_reaches_the_event_log_once() {
        let mut w = World::new();
        w.insert_resource(SimClock { tick: 0 });
        w.insert_resource(engine_core::module::EventLog::default());
        w.insert_resource(RumbleRequest::default());
        let mut sched = Schedule::default();
        sched.add_systems(log_rumble);
        sched.run(&mut w);
        let log = |w: &World| w.resource::<engine_core::module::EventLog>().events.len();
        assert_eq!(log(&w), 0, "the first look only remembers the serial");
        *w.resource_mut::<RumbleRequest>() = RumbleRequest {
            serial: 1,
            player: 1,
            low: 2.0,
            high: f32::NAN,
            seconds: 0.5,
        };
        w.resource_mut::<SimClock>().tick = 5;
        sched.run(&mut w);
        sched.run(&mut w);
        let events = &w.resource::<engine_core::module::EventLog>().events;
        assert_eq!(events.len(), 1, "one request is one event");
        assert_eq!(events[0].kind, RUMBLE_EVENT);
        assert_eq!(events[0].tick, 5);
        assert_eq!(
            events[0].detail,
            serde_json::json!({"player": 1, "low": 1.0, "high": 0.0, "seconds": 0.5})
        );
    }
}
