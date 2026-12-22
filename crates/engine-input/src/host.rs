//! The host side of player bindings (decision 0510): what a window, a headless run asked with
//! `--bindings`, or an operation does between ticks. [`HostBindings`] owns the shipped action
//! map (for resets), the player's file, a capture in progress and the device used last. It
//! writes only the unhashed `ActionMap` and `BindingLabels` resources; everything the
//! simulation must see goes back as queued input events, so recordings replay without it.

use crate::bindings::{self, BindingsFile, DeviceKind};
use crate::{ActionMap, Binding, InputEvent, REBIND_ACTION, RebindRequest, rebind_result};
use bevy_ecs::change_detection::Tick;
use bevy_ecs::world::World;
use engine_core::tokens::BindingLabels;
use std::path::PathBuf;

/// Keys that become a binding's modifiers when held while another input is pressed.
pub const MODIFIER_KEYS: [&str; 6] = [
    "key:ControlLeft",
    "key:ControlRight",
    "key:ShiftLeft",
    "key:ShiftRight",
    "key:AltLeft",
    "key:AltRight",
];

/// The key that cancels a capture.
pub const CANCEL_KEY: &str = "key:Escape";

/// A device input counts as pressed for a capture past this value (either sign for axes).
const CAPTURE_AT: f32 = 0.5;

/// Most problems kept for the host's report.
const MAX_PROBLEMS: usize = 20;

#[derive(Debug, Clone, PartialEq)]
enum Capture {
    Idle,
    /// Waiting for an input for `action`'s binding `slot`; `alone` is a modifier pressed
    /// with nothing else yet (bound by itself when released first).
    Waiting {
        action: String,
        slot: usize,
        swap: bool,
        alone: Option<String>,
    },
    /// Answered at `at`; waits until the simulation empties the request. One `written` later,
    /// once that tick has run, is a new request (the game may ask again on the answer's tick).
    Answered {
        at: u64,
        written: Tick,
    },
}

/// The outcome of the last rebind or reset, for a host's report.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub action: String,
    /// The answer value (`rebind_result`).
    pub answer: f32,
    /// The input bound, or empty for a reset, cancel or refusal.
    pub input: String,
    /// The other action involved (swap or conflict), if any.
    pub other: Option<String>,
}

pub struct HostBindings {
    /// The player's file on disk; `None` keeps changes for this run only.
    path: Option<PathBuf>,
    shown: String,
    /// The action map as the game shipped it. A copy: the live map in the world changes with
    /// every rebind and a reset needs the original.
    shipped: Option<ActionMap>,
    /// The live map as this host last left it. Compared once a frame: a scene change or an
    /// action map reload puts a new shipped map in the world, which then gets the player's
    /// file laid over it again. Tens of actions, so the compare is cheap.
    live: Option<ActionMap>,
    file: BindingsFile,
    capture: Capture,
    held: Vec<String>,
    device: DeviceKind,
    pub problems: Vec<String>,
    pub last: Option<Report>,
}

/// Whether the scene's text fonts include a prompt set (a `*.prompts.json` name in
/// `UiFontDefault` or `UiFontsReady`, decision 0757): only then do pad prompts become
/// picture characters, so a game without a set keeps its text.
fn uses_prompt_pictures(world: &World) -> bool {
    use engine_core::ui::{UiFontDefault, UiFontsReady};
    let named = |list: &str| list.split(',').any(|n| n.trim().ends_with(".prompts.json"));
    world
        .get_resource::<UiFontDefault>()
        .is_some_and(|d| named(&d.font))
        || world
            .get_resource::<UiFontsReady>()
            .is_some_and(|r| r.fonts.iter().any(|f| named(f)))
}

impl HostBindings {
    /// A host for the player's file at `path` (`None`: changes last for this run only).
    pub fn new(path: Option<PathBuf>) -> Self {
        let shown = path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        Self {
            path,
            shown,
            shipped: None,
            live: None,
            file: BindingsFile::default(),
            capture: Capture::Idle,
            held: Vec::new(),
            device: DeviceKind::KeyboardMouse,
            problems: Vec::new(),
            last: None,
        }
    }

    fn note(&mut self, m: String) {
        if self.problems.len() < MAX_PROBLEMS && !self.problems.contains(&m) {
            self.problems.push(m);
        }
    }

    /// Takes over a freshly loaded simulation: remembers its shipped map, lays the player's
    /// file over it and fills the prompt labels. A file that cannot be read is reported and
    /// the shipped map stays. Call again after a scene change.
    pub fn attach(&mut self, world: &mut World) {
        let Some(map) = world.get_resource::<ActionMap>() else {
            return;
        };
        self.shipped = Some(map.clone());
        if let Some(path) = &self.path {
            match bindings::read(path, &self.shown) {
                Ok(f) => self.file = f,
                Err(e) => {
                    self.note(e.to_string());
                    self.file = BindingsFile::default();
                }
            }
        }
        if let Some(mut map) = world.get_resource_mut::<ActionMap>() {
            // Names the game no longer has stay in the file for when it has them again.
            let _unknown = bindings::apply(&mut map, &self.file);
        }
        self.relabel(world);
    }

    /// Recomputes `BindingLabels` from the live map and the device used last, and remembers
    /// the live map.
    fn relabel(&mut self, world: &mut World) {
        let pictures = uses_prompt_pictures(world);
        let Some(map) = world.get_resource::<ActionMap>() else {
            return;
        };
        let labels = bindings::labels_with(map, self.device, pictures);
        if self.live.as_ref() != Some(map) {
            self.live = Some(map.clone());
        }
        world.insert_resource(BindingLabels { labels });
    }

    /// One device change from the window (or a script asked to act as one) at `tick`.
    /// Returns the events to queue: the change itself, or, while a rebind waits, nothing
    /// (the press is taken) and the answer once there is one.
    pub fn device(&mut self, world: &mut World, tick: u64, input: &str, value: f32) -> Vec<InputEvent> {
        // A local player's pad (`p1:pad:South`) is captured, and counts for the prompt labels,
        // as the pad input it is (decision 0515); the event keeps the player's name.
        let full = input;
        let input = crate::split_player(input).1;
        let pressed = value.abs() > CAPTURE_AT;
        if pressed
            && let Some(kind) = DeviceKind::of(input)
            && kind != self.device
            && !input.starts_with("axis:Mouse")
        {
            self.device = kind;
            self.relabel(world);
        }
        let modifier = MODIFIER_KEYS.contains(&input);
        if modifier {
            if pressed {
                if !self.held.iter().any(|h| h == input) {
                    self.held.push(input.to_string());
                }
            } else {
                self.held.retain(|h| h != input);
            }
        }
        let pass = vec![InputEvent {
            tick,
            input: Some(full.to_string()),
            action: None,
            value,
            ..InputEvent::default()
        }];
        let Capture::Waiting {
            action,
            slot,
            swap,
            alone,
        } = &mut self.capture
        else {
            return pass;
        };
        if input.starts_with("window:") || input.starts_with("axis:Mouse") {
            return pass;
        }
        let (action, slot, swap) = (action.clone(), *slot, *swap);
        if modifier {
            if pressed {
                *alone = Some(input.to_string());
                return Vec::new();
            }
            // Released before any other input: the modifier itself is the binding.
            if alone.as_deref() == Some(input) {
                return self.bind(world, tick, &action, slot, swap, Binding::new(input));
            }
            return pass;
        }
        if !pressed {
            return pass;
        }
        if input == CANCEL_KEY {
            self.capture = answered(world, tick);
            self.last = Some(Report {
                action,
                answer: rebind_result::CANCELLED,
                input: String::new(),
                other: None,
            });
            return answer(tick, rebind_result::CANCELLED);
        }
        let mut b = Binding::new(input);
        b.scale = if value < 0.0 { -1.0 } else { 1.0 };
        b.modifiers = self.held.clone();
        self.bind(world, tick, &action, slot, swap, b)
    }

    /// Looks at the game's `RebindRequest` after the ticks of a frame: starts a capture, or
    /// does a reset at once. Returns answer events to queue at `tick`.
    pub fn poll(&mut self, world: &mut World, tick: u64) -> Vec<InputEvent> {
        let map = world.get_resource::<ActionMap>();
        if map.is_some() && (map != self.live.as_ref() || world.get_resource::<BindingLabels>().is_none()) {
            self.attach(world);
        }
        // A copy of the (small) request, so the world can be changed while acting on it.
        let request = world
            .get_resource::<RebindRequest>()
            .filter(|r| !r.action.is_empty())
            .cloned();
        let Some(request) = request else {
            self.capture = Capture::Idle;
            return Vec::new();
        };
        match self.capture {
            Capture::Idle => {}
            Capture::Answered { at, written } if tick > at && written != request_written(world) => {}
            _ => return Vec::new(),
        }
        if request.reset {
            return self.reset(world, tick, &request.action);
        }
        self.capture = Capture::Waiting {
            action: request.action,
            slot: request.slot as usize,
            swap: request.swap,
            alone: None,
        };
        Vec::new()
    }

    /// Rebinds without a device (operations, tests): the same rules and answer as a capture.
    pub fn bind(
        &mut self,
        world: &mut World,
        tick: u64,
        action: &str,
        slot: usize,
        swap: bool,
        pressed: Binding,
    ) -> Vec<InputEvent> {
        self.capture = answered(world, tick);
        let input = pressed.input.clone();
        let Some(mut map) = world.get_resource_mut::<ActionMap>() else {
            return answer(tick, rebind_result::UNKNOWN_ACTION);
        };
        let result = bindings::assign(&mut map, action, slot, pressed, swap);
        let (value, other) = match result {
            Ok((assigned, changed)) => {
                bindings::remember(&mut self.file, &map, &changed);
                let value = if assigned.swapped_with.is_some() {
                    rebind_result::SWAPPED
                } else {
                    rebind_result::BOUND
                };
                (self.save().unwrap_or(value), assigned.swapped_with)
            }
            Err(refused) => {
                let other = match &refused {
                    bindings::Refused::Conflict { with, .. } => Some(with.clone()),
                    bindings::Refused::UnknownAction => None,
                };
                (refused.answer(), other)
            }
        };
        self.relabel(world);
        self.last = Some(Report {
            action: action.to_string(),
            answer: value,
            input: if value > 0.0 || value == rebind_result::NOT_SAVED {
                input
            } else {
                String::new()
            },
            other,
        });
        answer(tick, value)
    }

    /// Resets `action` (`*`: all) to the shipped bindings; the answer events.
    pub fn reset(&mut self, world: &mut World, tick: u64, action: &str) -> Vec<InputEvent> {
        self.capture = answered(world, tick);
        let done = match (&self.shipped, world.get_resource_mut::<ActionMap>()) {
            (Some(shipped), Some(mut map)) => bindings::reset(&mut map, shipped, &mut self.file, action),
            _ => Err(bindings::Refused::UnknownAction),
        };
        let value = match done {
            Ok(()) => self.save().unwrap_or(rebind_result::RESET),
            Err(r) => r.answer(),
        };
        self.relabel(world);
        self.last = Some(Report {
            action: action.to_string(),
            answer: value,
            input: String::new(),
            other: None,
        });
        answer(tick, value)
    }

    /// Writes the player's file; `Some(NOT_SAVED)` when that failed (the change stays for
    /// this run).
    fn save(&mut self) -> Option<f32> {
        let path = self.path.clone()?;
        match bindings::write(&path, &self.shown, &self.file) {
            Ok(()) => None,
            Err(e) => {
                self.note(e.to_string());
                Some(rebind_result::NOT_SAVED)
            }
        }
    }
}

/// When the game's request was last written.
fn request_written(world: &World) -> Tick {
    world
        .get_resource_change_ticks::<RebindRequest>()
        .map_or(Tick::new(0), |t| t.changed)
}

fn answered(world: &World, at: u64) -> Capture {
    Capture::Answered {
        at,
        written: request_written(world),
    }
}

/// The answer: `value` for one tick, then 0, as direct actions (recorded and replayed).
fn answer(tick: u64, value: f32) -> Vec<InputEvent> {
    let event = |tick, value| InputEvent {
        tick,
        input: None,
        action: Some(REBIND_ACTION.to_string()),
        value,
        ..InputEvent::default()
    };
    vec![event(tick, value), event(tick + 1, 0.0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world() -> World {
        let mut w = World::new();
        w.insert_resource(
            crate::parse_map(
                r#"{"format":"marionette.input-map","version":1,"actions":{
                    "jump":{"bindings":[{"input":"key:Space"},{"input":"pad:South"}]},
                    "save":{"bindings":[{"input":"key:F5"}]}}}"#,
                "t",
            )
            .unwrap(),
        );
        w
    }

    fn ask(w: &mut World, action: &str, slot: u32) {
        w.insert_resource(RebindRequest {
            action: action.into(),
            slot,
            swap: false,
            reset: false,
        });
    }

    #[test]
    fn a_capture_takes_the_next_press_with_its_modifiers() {
        let mut w = world();
        let mut h = HostBindings::new(None);
        h.attach(&mut w);
        assert_eq!(w.resource::<BindingLabels>().labels["save"], "F5");
        ask(&mut w, "save", 0);
        assert!(h.poll(&mut w, 3).is_empty());
        assert!(
            h.device(&mut w, 3, "axis:MouseX", 0.9).len() == 1,
            "mouse motion passes"
        );
        assert!(h.device(&mut w, 3, "key:ControlLeft", 1.0).is_empty());
        let out = h.device(&mut w, 4, "key:KeyS", 1.0);
        assert_eq!(out[0].action.as_deref(), Some(REBIND_ACTION));
        assert_eq!(
            (out[0].tick, out[0].value, out[1].tick, out[1].value),
            (4, 1.0, 5, 0.0)
        );
        assert_eq!(w.resource::<BindingLabels>().labels["save"], "CTRL+S");
        // Answered: further presses pass until the simulation empties the request.
        assert_eq!(
            h.device(&mut w, 5, "key:KeyQ", 1.0)[0].input.as_deref(),
            Some("key:KeyQ")
        );
        assert!(h.poll(&mut w, 6).is_empty());
    }

    #[test]
    fn pad_prompts_are_pictures_only_when_a_prompt_set_is_in_the_fonts() {
        use engine_core::ui::UiFontDefault;
        let mut w = world();
        let mut h = HostBindings::new(None);
        h.attach(&mut w);
        h.device(&mut w, 1, "pad:South", 1.0);
        assert_eq!(w.resource::<BindingLabels>().labels["jump"], "A");
        w.insert_resource(UiFontDefault {
            font: "builtin:sans, ui/pad.prompts.json".into(),
        });
        h.attach(&mut w);
        assert_eq!(w.resource::<BindingLabels>().labels["jump"], "\u{E000}");
        // The keyboard still gets its text.
        h.device(&mut w, 2, "key:Space", 1.0);
        assert_eq!(w.resource::<BindingLabels>().labels["jump"], "SPACE");
    }

    #[test]
    fn conflicts_cancel_and_resets_answer_with_stable_values() {
        let mut w = world();
        let mut h = HostBindings::new(None);
        h.attach(&mut w);
        ask(&mut w, "save", 0);
        h.poll(&mut w, 0);
        assert_eq!(
            h.device(&mut w, 0, "key:Space", 1.0)[0].value,
            rebind_result::CONFLICT
        );
        assert_eq!(h.last.as_ref().and_then(|r| r.other.as_deref()), Some("jump"));
        w.resource_mut::<RebindRequest>().action.clear();
        h.poll(&mut w, 1);
        ask(&mut w, "jump", 0);
        h.poll(&mut w, 2);
        assert_eq!(
            h.device(&mut w, 2, CANCEL_KEY, 1.0)[0].value,
            rebind_result::CANCELLED
        );
        w.resource_mut::<RebindRequest>().action.clear();
        h.poll(&mut w, 3);
        ask(&mut w, "jump", 0);
        h.poll(&mut w, 4);
        assert_eq!(
            h.device(&mut w, 4, "key:KeyJ", 1.0)[0].value,
            rebind_result::BOUND
        );
        w.resource_mut::<RebindRequest>().action.clear();
        h.poll(&mut w, 5);
        w.insert_resource(RebindRequest {
            action: "*".into(),
            slot: 0,
            swap: false,
            reset: true,
        });
        assert_eq!(h.poll(&mut w, 6)[0].value, rebind_result::RESET);
        assert!(h.poll(&mut w, 7).is_empty(), "the same request is answered once");
        // Asked again on the answer's own tick: never seen empty, still a new request.
        w.increment_change_tick(); // as every system run does
        w.resource_mut::<RebindRequest>().action = "save".into();
        assert_eq!(h.poll(&mut w, 7)[0].value, rebind_result::RESET);
        assert_eq!(
            w.resource::<ActionMap>().actions["jump"].bindings[0].input,
            "key:Space"
        );
    }

    #[test]
    fn a_lone_modifier_binds_itself_and_pads_switch_the_labels() {
        let mut w = world();
        let mut h = HostBindings::new(None);
        h.attach(&mut w);
        ask(&mut w, "jump", 0);
        h.poll(&mut w, 0);
        assert!(h.device(&mut w, 0, "key:ShiftLeft", 1.0).is_empty());
        assert_eq!(
            h.device(&mut w, 1, "key:ShiftLeft", 0.0)[0].value,
            rebind_result::BOUND
        );
        assert_eq!(w.resource::<BindingLabels>().labels["jump"], "SHIFT");
        h.device(&mut w, 2, "pad:South", 1.0);
        assert_eq!(w.resource::<BindingLabels>().labels["jump"], "A");
    }
}
