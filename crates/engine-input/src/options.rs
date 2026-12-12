//! A player's input options (decision 0689, roadmap A11Y-3): on top of rebinding, how devices
//! become actions on one player's machine.
//!
//! [`InputOptions`] is filled by the host from the player's settings (`input.*` keys) and is
//! never registered: it is not saved with the scene, never enters the state hash, and no system
//! but the input stage reads it. It works before recording: what it changes is the action
//! values the input stage computes from devices, and those values are what the recording
//! keeps. A replay sets actions directly, so it gives the same run whatever options the
//! replaying machine has. Without the resource the input stage computes what it did before.
//!
//! - `toggle`: these actions are held by a tap and released by the next tap (`*`: every
//!   action). The action reads 1 while toggled on, 0 otherwise.
//! - `press_for_hold`: a binding that needs the input held `hold_ticks` counts at once.
//! - `dead_zone`: a stick's dead zone (0: each binding's own), `sensitivity`: sticks and the
//!   mouse are multiplied by this (1: as they are), then clamped to -1..1.
//! - `swap_sticks`: bindings on one stick read the other.
//! - `one_hand`: a preset for one hand on a pad. `left`: bindings on the face buttons read the
//!   D-pad. `right`: bindings on the D-pad read the face buttons and bindings on the left stick
//!   read the right stick. An input whose bindings moved away reads 0 for its own bindings, so
//!   one press never drives two places. A preset takes the place of `swap_sticks`.
//!
//! Game speed is the one option that changes play (area rule): [`GameSpeedSetting`] says a
//! game allows it, and the host sends the player's speed as the direct action
//! [`GAME_SPEED_ACTION`], recorded like any other. On a tick it changes, [`apply_game_speed`]
//! writes it, within the game's range, to `TimeControl.scale` (decision 0340).

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::actions::{ActionState, PRESSED};
use engine_core::time::{SCALE_MAX, SCALE_MIN, TimeControl};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeSet;

/// The direct action that carries the player's game speed (ticks per real second, 1 normal).
pub const GAME_SPEED_ACTION: &str = "time.speed";

/// A preset for one hand on a pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OneHand {
    #[default]
    Off,
    /// Everything within reach of the left hand: the face buttons are read from the D-pad.
    Left,
    /// Everything within reach of the right hand: the D-pad is read from the face buttons and
    /// the left stick from the right stick.
    Right,
}

impl OneHand {
    /// The words of the `input.one_hand` setting, in the order of the variants.
    pub const NAMES: [&'static str; 3] = ["off", "left", "right"];

    pub fn parse(word: &str) -> Self {
        match word {
            "left" => Self::Left,
            "right" => Self::Right,
            _ => Self::Off,
        }
    }
}

/// One player's input options (see the module documentation). Filled by the host; never
/// registered, saved or hashed.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct InputOptions {
    /// Actions held by toggle; `*` is every action.
    pub toggle: Vec<String>,
    /// A binding with `hold_ticks` counts on the press.
    pub press_for_hold: bool,
    /// Dead zone of the sticks, 0 to under 1; 0 keeps each binding's own.
    pub dead_zone: f32,
    /// Factor on stick and mouse values; 1 keeps them.
    pub sensitivity: f32,
    pub swap_sticks: bool,
    pub one_hand: OneHand,
}

impl Default for InputOptions {
    fn default() -> Self {
        Self {
            toggle: Vec::new(),
            press_for_hold: false,
            dead_zone: 0.0,
            sensitivity: 1.0,
            swap_sticks: false,
            one_hand: OneHand::Off,
        }
    }
}

/// Pairs of (input a binding names, input it reads instead).
const SWAP_STICKS: [(&str, &str); 6] = [
    ("axis:LeftStickX", "axis:RightStickX"),
    ("axis:LeftStickY", "axis:RightStickY"),
    ("pad:LeftThumb", "pad:RightThumb"),
    ("axis:RightStickX", "axis:LeftStickX"),
    ("axis:RightStickY", "axis:LeftStickY"),
    ("pad:RightThumb", "pad:LeftThumb"),
];
const LEFT_HAND: [(&str, &str); 4] = [
    ("pad:South", "pad:DPadDown"),
    ("pad:East", "pad:DPadRight"),
    ("pad:West", "pad:DPadLeft"),
    ("pad:North", "pad:DPadUp"),
];
const RIGHT_HAND: [(&str, &str); 7] = [
    ("pad:DPadDown", "pad:South"),
    ("pad:DPadRight", "pad:East"),
    ("pad:DPadLeft", "pad:West"),
    ("pad:DPadUp", "pad:North"),
    ("axis:LeftStickX", "axis:RightStickX"),
    ("axis:LeftStickY", "axis:RightStickY"),
    ("pad:LeftThumb", "pad:RightThumb"),
];

impl InputOptions {
    /// Changes nothing: the input stage then computes what it computes without the resource.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Whether `action` (or the action of a local player's copy `p<slot>.<action>`) toggles.
    pub fn toggles(&self, action: &str) -> bool {
        let base = crate::sets::player_action(action).unwrap_or(action);
        self.toggle.iter().any(|t| t == "*" || t == base)
    }

    /// Whether some binding reads another input than the one it names.
    pub fn remaps(&self) -> bool {
        self.swap_sticks || self.one_hand != OneHand::Off
    }

    fn table(&self) -> &'static [(&'static str, &'static str)] {
        match self.one_hand {
            OneHand::Left => &LEFT_HAND,
            OneHand::Right => &RIGHT_HAND,
            OneHand::Off if self.swap_sticks => &SWAP_STICKS,
            OneHand::Off => &[],
        }
    }

    /// The device input a binding on `input` reads (a `p<slot>:` prefix is kept), or `None`
    /// when a preset moved that input to other bindings, so it reads 0 here. Borrowed when
    /// nothing changes, so the shared path allocates nothing.
    pub fn source<'a>(&self, input: &'a str) -> Option<Cow<'a, str>> {
        let table = self.table();
        if table.is_empty() {
            return Some(Cow::Borrowed(input));
        }
        let (slot, base) = crate::split_player(input);
        let with_slot = |name: &'static str| match slot {
            Some(s) => Cow::Owned(format!("p{s}:{name}")),
            None => Cow::Borrowed(name),
        };
        if let Some((_, to)) = table.iter().find(|(from, _)| *from == base) {
            return Some(with_slot(to));
        }
        // A preset moves its inputs: their own bindings no longer read them. A swap keeps
        // both sticks in use, so it never hides one.
        if self.one_hand != OneHand::Off && table.iter().any(|(_, to)| *to == base) {
            return None;
        }
        Some(Cow::Borrowed(input))
    }

    /// The dead zone a binding on `input` uses.
    pub fn dead_zone_of(&self, input: &str, own: f32) -> f32 {
        if self.dead_zone > 0.0 && is_stick(input) {
            self.dead_zone
        } else {
            own
        }
    }

    /// `value` of `input` with the sensitivity applied.
    pub fn sensitive(&self, input: &str, value: f32) -> f32 {
        if self.sensitivity != 1.0 && crate::split_player(input).1.starts_with("axis:") {
            (value * self.sensitivity).clamp(-1.0, 1.0)
        } else {
            value
        }
    }
}

/// A stick axis (not a trigger or the mouse).
fn is_stick(input: &str) -> bool {
    let base = crate::split_player(input).1;
    base.starts_with("axis:") && base.contains("Stick")
}

/// Toggle state of the actions [`InputOptions::toggle`] names: the actions toggled on, and those
/// whose bindings were pressed on the last tick. Unregistered (never hashed); saved with the
/// input module's state only when not empty, so other saves keep their bytes.
#[derive(Resource, Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct ToggleLatch {
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub on: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub down: BTreeSet<String>,
}

impl ToggleLatch {
    pub fn is_empty(&self) -> bool {
        self.on.is_empty() && self.down.is_empty()
    }

    /// Turns the value of a toggled action from its bindings into its held value: a new press
    /// flips it, and it reads 1 while on.
    pub fn apply(&mut self, action: &str, value: &mut f32) {
        let pressed = *value > PRESSED;
        let was = self.down.contains(action);
        if pressed && !was {
            self.down.insert(action.to_string());
            if !self.on.remove(action) {
                self.on.insert(action.to_string());
            }
        } else if !pressed && was {
            self.down.remove(action);
        }
        *value = if self.on.contains(action) { 1.0 } else { 0.0 };
    }
}

/// A game allows the player's game speed setting (decision 0689). Simulation state: with it,
/// a change of the direct action `time.speed` (the player's `game_speed` setting, sent by the
/// host and recorded) sets `TimeControl.scale`, clamped to `min`..`max` (and to 0.05..8).
/// Absent: the action changes nothing.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct GameSpeedSetting {
    /// Slowest speed the game allows (0.25 is a quarter of normal speed).
    pub min: f32,
    /// Fastest speed the game allows (1 keeps the game from running faster than normal).
    pub max: f32,
}

impl Default for GameSpeedSetting {
    fn default() -> Self {
        Self { min: 0.25, max: 1.0 }
    }
}

impl GameSpeedSetting {
    /// `speed` within the game's range and CORE-1's; `None` for a value that is not a speed.
    pub fn clamp(&self, speed: f32) -> Option<f32> {
        if !speed.is_finite() || speed <= 0.0 {
            return None;
        }
        let lo = if self.min.is_finite() {
            self.min.max(SCALE_MIN)
        } else {
            SCALE_MIN
        };
        let hi = if self.max.is_finite() {
            self.max.min(SCALE_MAX)
        } else {
            SCALE_MAX
        };
        Some(speed.clamp(lo, hi.max(lo)))
    }
}

/// On a tick the player's speed action changed, writes it to `TimeControl.scale` when the game
/// allows it ([`GameSpeedSetting`]). Runs in the input stage after the actions are applied.
pub(crate) fn apply_game_speed(
    allowed: Option<Res<GameSpeedSetting>>,
    state: Option<Res<ActionState>>,
    time: Option<ResMut<TimeControl>>,
) {
    let (Some(allowed), Some(state), Some(mut time)) = (allowed, state, time) else {
        return;
    };
    let Some(&now) = state.values.get(GAME_SPEED_ACTION) else {
        return;
    };
    if state.previous.get(GAME_SPEED_ACTION) == Some(&now) {
        return;
    }
    if let Some(speed) = allowed.clamp(now)
        && time.scale != speed
    {
        time.scale = speed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InputEvent, apply_input, feed, parse_map, recording};
    use engine_core::builtin::SimClock;

    const MAP: &str = r#"{"format":"marionette.input-map","version":1,"actions":{
        "crouch":{"bindings":[{"input":"key:KeyC"},{"input":"pad:East"}]},
        "jump":{"bindings":[{"input":"pad:South"}]},
        "up":{"bindings":[{"input":"pad:DPadUp"}]},
        "use":{"bindings":[{"input":"key:KeyE","hold_ticks":10}]},
        "move_x":{"bindings":[{"input":"axis:LeftStickX","dead_zone":0.1}]},
        "look_x":{"bindings":[{"input":"axis:RightStickX"},{"input":"axis:MouseX"}]}}}"#;

    fn key(tick: u64, input: &str, value: f32) -> InputEvent {
        InputEvent {
            tick,
            input: Some(input.into()),
            value,
            ..InputEvent::default()
        }
    }

    /// Runs `ticks` input stages over `events` with `options` and returns the recording.
    fn run(options: Option<InputOptions>, events: &[InputEvent], ticks: u64) -> Vec<InputEvent> {
        let mut w = World::new();
        w.insert_resource(parse_map(MAP, "t").unwrap());
        w.insert_resource(ActionState::default());
        w.insert_resource(SimClock { tick: 0 });
        if let Some(o) = options {
            w.insert_resource(o);
        }
        feed(&mut w, events).unwrap();
        for t in 0..ticks {
            w.resource_mut::<SimClock>().tick = t;
            apply_input(&mut w);
        }
        recording(&w).events
    }

    fn changes(rec: &[InputEvent], action: &str) -> Vec<(u64, f32)> {
        rec.iter()
            .filter(|e| e.action.as_deref() == Some(action))
            .map(|e| (e.tick, e.value))
            .collect()
    }

    fn taps() -> Vec<InputEvent> {
        vec![
            key(2, "key:KeyC", 1.0),
            key(3, "key:KeyC", 0.0),
            key(8, "key:KeyC", 1.0),
            key(9, "key:KeyC", 0.0),
        ]
    }

    #[test]
    fn with_toggle_one_tap_holds_the_action_until_the_next() {
        let plain = run(None, &taps(), 12);
        assert_eq!(
            changes(&plain, "crouch"),
            [(2, 1.0), (3, 0.0), (8, 1.0), (9, 0.0)]
        );
        let toggle = InputOptions {
            toggle: vec!["crouch".into()],
            ..InputOptions::default()
        };
        let held = run(Some(toggle), &taps(), 12);
        assert_eq!(changes(&held, "crouch"), [(2, 1.0), (8, 0.0)]);
        let every = InputOptions {
            toggle: vec!["*".into()],
            ..InputOptions::default()
        };
        assert_eq!(
            changes(&run(Some(every), &taps(), 12), "crouch"),
            [(2, 1.0), (8, 0.0)]
        );
    }

    #[test]
    fn default_options_record_what_no_options_record() {
        let events = vec![
            key(1, "key:KeyC", 1.0),
            key(2, "axis:LeftStickX", 0.05),
            key(3, "axis:LeftStickX", 0.6),
            key(4, "key:KeyE", 1.0),
            key(6, "axis:MouseX", 0.3),
            key(7, "pad:South", 1.0),
            key(9, "pad:DPadUp", 1.0),
            key(20, "key:KeyE", 0.0),
        ];
        let none = run(None, &events, 24);
        assert!(!none.is_empty());
        assert_eq!(run(Some(InputOptions::default()), &events, 24), none);
    }

    #[test]
    fn a_hold_is_replaced_by_one_press() {
        let events = [key(2, "key:KeyE", 1.0), key(4, "key:KeyE", 0.0)];
        assert!(
            changes(&run(None, &events, 8), "use").is_empty(),
            "too short a hold"
        );
        let press = InputOptions {
            press_for_hold: true,
            ..InputOptions::default()
        };
        assert_eq!(
            changes(&run(Some(press), &events, 8), "use"),
            [(2, 1.0), (4, 0.0)]
        );
    }

    #[test]
    fn dead_zone_and_sensitivity_shape_sticks_and_mouse() {
        let events = [key(1, "axis:LeftStickX", 0.2), key(1, "axis:MouseX", 0.3)];
        let plain = run(None, &events, 3);
        assert_eq!(changes(&plain, "look_x"), [(1, 0.3)]);
        assert!(changes(&plain, "move_x")[0].1 > 0.0, "past the binding's 0.1");
        let opts = InputOptions {
            dead_zone: 0.25,
            sensitivity: 2.0,
            ..InputOptions::default()
        };
        let shaped = run(Some(opts), &events, 3);
        assert!(changes(&shaped, "move_x").is_empty(), "inside the player's 0.25");
        assert_eq!(changes(&shaped, "look_x"), [(1, 0.6)]);
    }

    #[test]
    fn swapped_sticks_and_one_hand_presets_move_inputs() {
        let stick = [key(1, "axis:LeftStickX", 0.5)];
        let swap = InputOptions {
            swap_sticks: true,
            ..InputOptions::default()
        };
        let rec = run(Some(swap), &stick, 3);
        assert_eq!(changes(&rec, "look_x"), [(1, 0.5)]);
        assert!(changes(&rec, "move_x").is_empty());

        let dpad = [key(1, "pad:DPadUp", 1.0), key(1, "pad:DPadDown", 1.0)];
        let left = InputOptions {
            one_hand: OneHand::Left,
            ..InputOptions::default()
        };
        let rec = run(Some(left), &dpad, 3);
        assert_eq!(changes(&rec, "jump"), [(1, 1.0)], "South read from DPadDown");
        assert!(changes(&rec, "up").is_empty(), "DPadUp moved to North");

        let face = [key(1, "pad:North", 1.0), key(1, "axis:RightStickX", 0.5)];
        let right = InputOptions {
            one_hand: OneHand::Right,
            ..InputOptions::default()
        };
        let rec = run(Some(right), &face, 3);
        assert_eq!(changes(&rec, "up"), [(1, 1.0)]);
        assert!(
            changes(&rec, "move_x")[0].1 > 0.0,
            "left stick read from the right"
        );
        assert!(
            changes(&rec, "look_x").is_empty(),
            "the right stick moved to movement"
        );
        // A local player's pad keeps its slot.
        assert_eq!(
            InputOptions {
                one_hand: OneHand::Right,
                ..InputOptions::default()
            }
            .source("p2:pad:DPadUp")
            .as_deref(),
            Some("p2:pad:North")
        );
    }

    #[test]
    fn the_game_speed_action_drives_time_control_only_when_allowed() {
        let mut schedule = Schedule::default();
        schedule.add_systems(apply_game_speed);
        let mut w = World::new();
        let mut state = ActionState::default();
        state.values.insert(GAME_SPEED_ACTION.into(), 0.5);
        w.insert_resource(state);
        w.insert_resource(TimeControl::default());
        schedule.run(&mut w);
        assert_eq!(
            w.resource::<TimeControl>().scale,
            1.0,
            "the game did not allow it"
        );
        w.insert_resource(GameSpeedSetting { min: 0.5, max: 1.0 });
        schedule.run(&mut w);
        assert_eq!(w.resource::<TimeControl>().scale, 0.5);
        // The game's own change stays until the player's speed changes again.
        w.resource_mut::<TimeControl>().scale = 2.0;
        let mut state = w.resource_mut::<ActionState>();
        state.previous.insert(GAME_SPEED_ACTION.into(), 0.5);
        schedule.run(&mut w);
        assert_eq!(w.resource::<TimeControl>().scale, 2.0);
        let mut state = w.resource_mut::<ActionState>();
        state.values.insert(GAME_SPEED_ACTION.into(), 0.1);
        schedule.run(&mut w);
        assert_eq!(
            w.resource::<TimeControl>().scale,
            0.5,
            "clamped to the game's range"
        );
        assert_eq!(GameSpeedSetting::default().clamp(f32::NAN), None);
    }
}
