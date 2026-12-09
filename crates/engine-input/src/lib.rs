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
//! `double_tap_ticks` (decision 0511). An action's optional `set` scopes rebind conflicts.
//! A player's own bindings, rebinding and `{bind:<action>}` prompts: [`bindings`] and
//! [`host`] (decision 0510).
//! Input names: `key:<KeyCode>` (winit names such as `KeyW`, `Space`, `ArrowLeft`),
//! `mouse:Left|Right|Middle`, `pad:<Button>`, `axis:<Axis>`. The window feeds mouse movement as
//! `axis:MouseX` (right +) and `axis:MouseY` (down +): pixels moved / 100, clamped to -1..1,
//! for the one tick after the movement, then 0 (scripted tests use the same two axes).
//! `window:Focus` is 1 while the window has focus and 0 after it lost it (decision 0174), so
//! a game can pause or show a "click to play" card; it changes only on a focus change.
//! The cursor's place is not a device input: the window sets the directly set actions
//! `pointer.x`, `pointer.y`, `pointer.inside`, `pointer.hover` and `window.aspect`
//! (`engine_core::pointer`, decision 0512), so every recording carries them.
//!
//! Headset controllers (fed by `engine-openxr`, decision 0190) are `xr:<hand>/<input>`
//! with hand `left` or `right` and input one of [`XR_INPUTS`]: `trigger`, `squeeze` (grip)
//! and `pinch` (hand tracking: thumb to index) are 0..1, `thumbstick_x` / `thumbstick_y` are
//! -1..1 (right and forward are +), the buttons are 0 or 1. Tracked poses are not inputs but
//! directly set actions (`xr.head.px`, ...; see `engine-xr`).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::actions::{ActionState, PRESSED};
use engine_core::builtin::SimClock;
use engine_core::module::{Module, SceneDir, Stage};
use engine_core::{Diagnostic, Errors, Registry, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub mod bindings;
pub mod host;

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

/// The controller inputs every headset feeds, per hand (`xr:left/trigger`, ...). A runtime
/// maps each to whatever the controller in hand has (decision 0190).
pub const XR_INPUTS: [&str; 9] = [
    "trigger",
    "squeeze",
    "thumbstick_x",
    "thumbstick_y",
    "thumbstick_click",
    "primary",
    "secondary",
    "menu",
    "pinch",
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
}

impl Binding {
    /// A plain binding: the input alone, scale 1.
    pub fn new(input: &str) -> Self {
        Self {
            input: input.to_string(),
            scale: 1.0,
            modifiers: Vec::new(),
            hold_ticks: 0,
            double_tap_ticks: 0,
        }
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

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct ActionDef {
    pub bindings: Vec<Binding>,
    /// Action set for rebinding conflicts (decision 0510): two actions conflict only when
    /// their sets are equal. Empty: the one default set.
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

/// One input change at a tick: either a device input (`input`) or an action set directly
/// (`action`). Exactly one of the two.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InputEvent {
    pub tick: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    pub value: f32,
}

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

/// Every action change so far; written out as a replayable events file.
#[derive(Resource, Serialize, Deserialize, Debug, Clone, Default)]
pub struct InputRecording {
    pub events: Vec<InputEvent>,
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
        if e.input.is_some() == e.action.is_some() {
            return Err(Diagnostic::error(
                codes::EVENTS,
                format!("event {i}: needs exactly one of `input` and `action`"),
            )
            .pointer(format!("/events/{i}"))
            .into());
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

#[derive(Serialize, Deserialize)]
struct Saved {
    queue: InputQueue,
    devices: DeviceState,
    recording: InputRecording,
}

impl Module for InputModule {
    fn name(&self) -> &'static str {
        "input"
    }

    fn register(&self, r: &mut Registry) {
        r.register_resource::<InputConfig>();
        r.register_resource::<ActionState>();
        r.register_resource::<RebindRequest>();
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(apply_input.in_set(Stage::Input).in_set(InputApplied));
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
        };
        Some(serde_json::to_vec(&saved).unwrap_or_default())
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
    let map = world.get_resource::<ActionMap>();
    let mut answered = false;
    for e in &due {
        match (&e.input, &e.action) {
            (Some(i), _) => {
                let was = dev.devices.get(i).copied().unwrap_or(0.0);
                if was <= PRESSED
                    && e.value > PRESSED
                    && map.is_some_and(|m| timed_input(m, i))
                    && let Some(start) = dev.pressed_at.insert(i.clone(), tick)
                {
                    dev.previous_press.insert(i.clone(), start);
                }
                dev.devices.insert(i.clone(), e.value);
            }
            (_, Some(a)) => {
                answered |= a == REBIND_ACTION && e.value != 0.0;
                dev.direct.insert(a.clone(), e.value);
            }
            _ => {}
        }
    }
    let mut values = BTreeMap::new();
    if let Some(map) = map {
        for (name, def) in &map.actions {
            let sum: f32 = def.bindings.iter().map(|b| binding_value(b, &dev, tick)).sum();
            values.insert(name.clone(), sum.clamp(-1.0, 1.0));
        }
    }
    if answered && let Some(mut request) = world.get_resource_mut::<RebindRequest>() {
        request.action.clear();
    }
    for (a, v) in &dev.direct {
        values.insert(a.clone(), *v);
    }
    let mut state = world.resource_mut::<ActionState>();
    let old = std::mem::take(&mut state.values);
    let mut changes = Vec::new();
    for (a, v) in &values {
        // A directly set action first set to 0 is recorded too: the action then exists in
        // the hashed `ActionState`, and a replay must make it exist as well (decision 0518).
        let first_direct = !old.contains_key(a) && dev.direct.contains_key(a);
        if first_direct || old.get(a).copied().unwrap_or(0.0) != *v {
            changes.push(InputEvent {
                tick,
                input: None,
                action: Some(a.clone()),
                value: *v,
            });
        }
    }
    state.previous = old;
    state.values = values;
    world.insert_resource(dev);
    if !changes.is_empty() {
        world
            .get_resource_or_insert_with(InputRecording::default)
            .events
            .extend(changes);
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
/// modifiers are held and its hold or double tap is met (decision 0511).
fn binding_value(b: &Binding, dev: &DeviceState, tick: u64) -> f32 {
    let value = dev.devices.get(&b.input).copied().unwrap_or(0.0);
    if value == 0.0 {
        return 0.0;
    }
    let held = |i: &String| dev.devices.get(i).copied().unwrap_or(0.0) > PRESSED;
    if !b.modifiers.iter().all(held) {
        return 0.0;
    }
    if b.timed() {
        let Some(start) = dev.pressed_at.get(&b.input).copied().filter(|_| value > PRESSED) else {
            return 0.0;
        };
        if b.hold_ticks > 0 && tick.saturating_sub(start) < u64::from(b.hold_ticks) {
            return 0.0;
        }
        if b.double_tap_ticks > 0 {
            let tapped = dev
                .previous_press
                .get(&b.input)
                .is_some_and(|p| start.saturating_sub(*p) <= u64::from(b.double_tap_ticks));
            if !tapped {
                return 0.0;
            }
        }
    }
    value * b.scale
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
        };
        feed(&mut w, &[answer(2, rebind_result::BOUND), answer(3, 0.0)]).unwrap();
        apply_input(&mut w);
        assert!(w.resource::<RebindRequest>().action.is_empty());
        assert_eq!(w.resource::<ActionState>().value(REBIND_ACTION), 1.0);
    }

    #[test]
    fn events_need_exactly_one_target_and_a_finite_value() {
        let both = InputEvent {
            tick: 0,
            input: Some("key:KeyA".into()),
            action: Some("left".into()),
            value: 1.0,
        };
        let e = check_events(&[both]).unwrap_err();
        assert_eq!(e.0[0].pointer.as_deref(), Some("/events/0"));
        let nan = InputEvent {
            tick: 0,
            input: Some("key:KeyA".into()),
            action: None,
            value: f32::NAN,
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
}
