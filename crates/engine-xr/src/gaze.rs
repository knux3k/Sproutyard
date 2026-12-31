//! Where the player looks (decision 0990), for showing things and for one ordinary choice.
//!
//! Eye data is private, so it never becomes game state. The engine gives a [`Gaze`] once per
//! headset frame to the one function the game registered (`EngineBuilder::eye_gaze`) and
//! keeps it nowhere else: it is not a resource, an action, a component or a line in a log.
//! The function sees the world read-only and answers through [`GazeOut`]: numbers for the
//! game's own shaders and draw hooks ([`GazeOut::show`]), and choices ([`GazeOut::choose`]).
//! A choice ("target 12") is an ordinary recorded action, so a replay, a save or another
//! player's machine gets the choice and never the gaze behind it.
//!
//! [`GazeScript`] stands in for the eyes in tests, on a headset run or without one.

use bevy_ecs::world::World;
use engine_core::shader::{GameShaderFrame, MAX_FRAME_VALUES};
use engine_core::{Diagnostic, Errors};
use engine_input::InputEvent;
use serde::Deserialize;

/// Stable error codes (never reused for another meaning).
pub mod codes {
    /// A gaze script cannot be read.
    pub const SCRIPT: &str = "xr.gaze_script";
    /// The game's gaze function asked for something the limits refuse.
    pub const REFUSED: &str = "xr.gaze_refused";
    /// A gaze script was given to a game that registered no gaze function.
    pub const NO_HOOK: &str = "xr.no_gaze_hook";
}

/// Whether there is a gaze this frame, and why not. Later values are nearer to a gaze.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GazeStatus {
    /// The headset's runtime does not offer eye gaze.
    #[default]
    NotOffered,
    /// The player has it off (setting `xr.eye_gaze`, off by default).
    Off,
    /// The runtime gives none: no eye tracker, sharing switched off, or permission withheld.
    /// OpenXR reports the three alike.
    NotGiven,
    /// Given, but not to be relied on this moment: a blink, a poor reading, or the runtime's
    /// menu has the input.
    Lost,
    Tracked,
}

impl GazeStatus {
    /// The status as a word for a settings screen, which has no use for each blink.
    pub fn word(self) -> &'static str {
        match self {
            GazeStatus::NotOffered => "not_offered",
            GazeStatus::Off => "off",
            GazeStatus::NotGiven => "not_given",
            GazeStatus::Lost | GazeStatus::Tracked => "on",
        }
    }
}

/// One frame's gaze: a ray from between the eyes. The ray is all zeros unless `status` is
/// [`GazeStatus::Tracked`]. It has no `Debug` on purpose, so it cannot slip into a log line.
#[derive(Clone, Copy, PartialEq, Default)]
pub struct Gaze {
    pub status: GazeStatus,
    /// Metres in the play space, the space of the tracked head and hands.
    pub origin: [f32; 3],
    /// Unit length, in the play space.
    pub direction: [f32; 3],
    /// The same ray in the world, for `raycast`: with cell positions on (far worlds), an offset
    /// in the rig's cell.
    pub world_origin: [f32; 3],
    /// Unit length, in the world.
    pub world_direction: [f32; 3],
}

impl Gaze {
    /// No gaze, for this reason.
    pub fn none(status: GazeStatus) -> Self {
        Self {
            status,
            ..Self::default()
        }
    }

    /// A tracked ray in the play space, with the world's the same until a host places it.
    /// A direction with no length has no ray: that gaze is [`GazeStatus::Lost`].
    pub fn tracked(origin: [f32; 3], direction: [f32; 3]) -> Self {
        let Some(d) = unit(direction) else {
            return Self::none(GazeStatus::Lost);
        };
        if !origin.iter().all(|v| v.is_finite()) {
            return Self::none(GazeStatus::Lost);
        }
        Self {
            status: GazeStatus::Tracked,
            origin,
            direction: d,
            world_origin: origin,
            world_direction: d,
        }
    }
}

/// `v` at length one; `None` when it has no length or is not finite.
pub fn unit(v: [f32; 3]) -> Option<[f32; 3]> {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (len.is_finite() && len > 1e-6).then(|| v.map(|c| c / len))
}

/// Most different actions a game's gaze function may choose for one tick.
pub const MAX_CHOICES: usize = 8;
/// Largest number a choice carries: a recorded action is an `f32`, exact up to here.
pub const MAX_CHOICE: u32 = 1 << 24;

/// The game's gaze function: called once per headset frame, after the frame's ticks and
/// before it is drawn, whatever the status, so the game can also show why there is no gaze.
/// It is boxed because it keeps its own memory between frames (how long the eyes have rested
/// on one thing), which must not live in the world.
pub type GazeFn = Box<dyn FnMut(&World, &Gaze, &mut GazeOut)>;

/// Makes a run's [`GazeFn`]. A plain function pointer, so an engine can be shared and every
/// run starts with fresh memory.
pub type MakeGazeFn = fn() -> GazeFn;

/// What the game's gaze function answers with.
#[derive(Default)]
pub struct GazeOut {
    choices: Vec<(String, u32)>,
    shown: Vec<(usize, [f32; 4])>,
    refused: Option<String>,
}

impl GazeOut {
    /// Presses `action` for the next tick with `value`, as a button would: scripts and systems
    /// read it, and it is recorded, hashed, replayed and sent. Whole numbers only (an entity
    /// id, a list place), so that a direction is not passed on by mistake. One choice per
    /// action and tick: the first one stands.
    pub fn choose(&mut self, action: &str, value: u32) {
        if action.is_empty() || value > MAX_CHOICE {
            self.refuse(format!(
                "a gaze choice needs an action name and a number up to {MAX_CHOICE}"
            ));
        } else if self.choices.len() >= MAX_CHOICES {
            self.refuse(format!("more than {MAX_CHOICES} gaze choices in one frame"));
        } else {
            self.choices.push((action.to_string(), value));
        }
    }

    /// Sets `game_frame.values[slot]` (`GameShaderFrame`, 0 to 63) for this frame, which the
    /// game's shaders and draw hooks read. The value stays until something sets it again, so
    /// clear it when the gaze goes.
    pub fn show(&mut self, slot: usize, value: [f32; 4]) {
        if slot >= MAX_FRAME_VALUES {
            self.refuse(format!(
                "shader value {slot}: there are {MAX_FRAME_VALUES}, from 0"
            ));
        } else if self.shown.len() < MAX_FRAME_VALUES {
            self.shown.push((slot, value));
        }
    }

    fn refuse(&mut self, why: String) {
        self.refused.get_or_insert(why);
    }
}

/// Runs a game's gaze function: a headset host holds one per run, and so can a game's test.
pub struct GazeWatch {
    call: GazeFn,
    out: GazeOut,
    /// Actions already chosen for `tick`, so a paused game's queue does not grow with frames.
    sent: Vec<String>,
    tick: u64,
}

impl GazeWatch {
    pub fn new(make: MakeGazeFn) -> Self {
        Self {
            call: make(),
            out: GazeOut::default(),
            sent: Vec::new(),
            tick: 0,
        }
    }

    /// One frame: calls the game's function, lays what it shows into the shader values and
    /// returns its choices as events for `tick` (the next one to run), each released the tick
    /// after. The second value names something the limits refused.
    pub fn frame(
        &mut self,
        world: &mut World,
        gaze: &Gaze,
        tick: u64,
    ) -> (Vec<InputEvent>, Option<Diagnostic>) {
        if tick != self.tick {
            self.sent.clear();
            self.tick = tick;
        }
        (self.call)(world, gaze, &mut self.out);
        if !self.out.shown.is_empty() {
            let mut frame = world.get_resource_or_insert_with(GameShaderFrame::default);
            for (slot, value) in self.out.shown.drain(..) {
                frame.values[slot] = value;
            }
        }
        let mut events = Vec::new();
        for (action, value) in self.out.choices.drain(..) {
            if self.sent.contains(&action) {
                continue;
            }
            if self.sent.len() >= MAX_CHOICES {
                self.out
                    .refused
                    .get_or_insert_with(|| format!("more than {MAX_CHOICES} gaze choices for one tick"));
                continue;
            }
            for (tick, value) in [(tick, value as f32), (tick + 1, 0.0)] {
                events.push(InputEvent {
                    tick,
                    action: Some(action.clone()), // each event owns its name
                    value,
                    ..InputEvent::default()
                });
            }
            self.sent.push(action);
        }
        let refused = self
            .out
            .refused
            .take()
            .map(|m| Diagnostic::error(codes::REFUSED, m));
        (events, refused)
    }
}

/// The `format` of a gaze script.
pub const SCRIPT_FORMAT: &str = "sproutyard.gaze";
/// Largest gaze script read, in bytes.
const MAX_SCRIPT: u64 = 4 << 20;

/// Eyes for a test: `{"format": "sproutyard.gaze", "version": 1, "gaze": [{"tick": 0,
/// "status": "tracked", "origin": [0, 1.6, 0], "direction": [0, 0, -1]}, ...]}`. Each step
/// holds until the next; before the first there is no gaze (`not_given`). It is its own file
/// and not an inputs file, because everything in an inputs file becomes game state.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GazeScript {
    format: String,
    version: u32,
    gaze: Vec<Step>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    tick: u64,
    status: GazeStatus,
    /// Play space, as [`Gaze::origin`]; for `tracked` steps.
    #[serde(default)]
    origin: [f32; 3],
    #[serde(default)]
    direction: [f32; 3],
}

impl GazeScript {
    /// Reads the file at `path`, called `shown` in errors.
    pub fn read(path: &std::path::Path, shown: &str) -> Result<Self, Errors> {
        let fail = |e: std::io::Error| script_error(format!("cannot read the gaze script: {e}"), shown);
        let size = engine_host::files::size(path).map_err(fail)?;
        if size > MAX_SCRIPT {
            return Err(script_error(
                format!("the gaze script has {size} bytes, the limit is {MAX_SCRIPT}"),
                shown,
            ));
        }
        Self::parse(&engine_host::files::read_to_string(path).map_err(fail)?, shown)
    }

    /// Reads a script's text, called `shown` in errors.
    pub fn parse(text: &str, shown: &str) -> Result<Self, Errors> {
        let s: Self = serde_json::from_str(text).map_err(|e| script_error(e.to_string(), shown))?;
        if s.format != SCRIPT_FORMAT || s.version != 1 {
            return Err(script_error(
                format!("a gaze script has format \"{SCRIPT_FORMAT}\" and version 1"),
                shown,
            ));
        }
        if !s.gaze.windows(2).all(|w| w[0].tick < w[1].tick) {
            return Err(script_error("steps go up by tick, one per tick".into(), shown));
        }
        let aimless = |s: &Step| s.status == GazeStatus::Tracked && unit(s.direction).is_none();
        if let Some(step) = s.gaze.iter().find(|s| aimless(s)) {
            return Err(script_error(
                format!("the tracked step at tick {} needs a `direction`", step.tick),
                shown,
            ));
        }
        Ok(s)
    }

    /// The gaze during `tick`, as a runtime would give it; the world ray is the play space's
    /// until a host places it.
    pub fn at(&self, tick: u64) -> Gaze {
        let next = self.gaze.partition_point(|s| s.tick <= tick);
        match next.checked_sub(1).and_then(|i| self.gaze.get(i)) {
            Some(s) if s.status == GazeStatus::Tracked => Gaze::tracked(s.origin, s.direction),
            Some(s) => Gaze::none(s.status),
            None => Gaze::none(GazeStatus::NotGiven),
        }
    }
}

fn script_error(message: String, shown: &str) -> Errors {
    Errors::from(Diagnostic::error(codes::SCRIPT, message)).with_file(shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(steps: &str) -> Result<GazeScript, Errors> {
        let text = format!(r#"{{"format":"sproutyard.gaze","version":1,"gaze":[{steps}]}}"#);
        GazeScript::parse(&text, "eyes.gaze.json")
    }

    #[test]
    fn a_script_reaches_every_status_and_holds_each_step() {
        let s = script(
            r#"{"tick":2,"status":"not_offered"},{"tick":4,"status":"off"},
               {"tick":6,"status":"tracked","origin":[0,1.6,0],"direction":[0,0,-2]},
               {"tick":8,"status":"lost"}"#,
        )
        .unwrap();
        let at = |t| s.at(t).status;
        assert_eq!(at(0), GazeStatus::NotGiven, "before the first step");
        assert_eq!(at(3), GazeStatus::NotOffered);
        assert_eq!(at(4), GazeStatus::Off);
        assert_eq!(at(7), GazeStatus::Tracked);
        assert_eq!(at(900), GazeStatus::Lost);
        assert_eq!(s.at(7).direction, [0.0, 0.0, -1.0], "unit length");
        assert_eq!(s.at(900).direction, [0.0; 3], "no ray without tracking");
    }

    #[test]
    fn a_bad_script_says_what_is_wrong() {
        let code = |steps: &str| script(steps).err().map(|e| e.0[0].code.to_string());
        let bad = Some(codes::SCRIPT.to_string());
        assert_eq!(code(r#"{"tick":0,"status":"tracked"}"#), bad, "no direction");
        assert_eq!(
            code(r#"{"tick":1,"status":"off"},{"tick":1,"status":"lost"}"#),
            bad
        );
        assert_eq!(code(r#"{"tick":1,"status":"asleep"}"#), bad);
        assert_eq!(code(r#"{"tick":1,"status":"off","eyes":2}"#), bad);
        assert!(GazeScript::parse(r#"{"format":"x","version":1,"gaze":[]}"#, "a").is_err());
    }

    /// Chooses action "look" with the value 7 while there is a gaze, and shows the ray.
    fn looker() -> GazeFn {
        Box::new(|_, gaze, out| {
            let [x, y, z] = gaze.world_direction;
            out.show(3, [x, y, z, 1.0]);
            if gaze.status == GazeStatus::Tracked {
                out.choose("look", 7);
            }
        })
    }

    #[test]
    fn a_choice_is_pressed_for_one_tick_and_queued_once_per_tick() {
        let mut world = World::new();
        let mut w = GazeWatch::new(looker);
        let gaze = Gaze::tracked([0.0; 3], [0.0, 0.0, -1.0]);
        let (events, refused) = w.frame(&mut world, &gaze, 5);
        assert!(refused.is_none());
        let list: Vec<_> = events
            .iter()
            .map(|e| (e.tick, e.action.as_deref(), e.value))
            .collect();
        assert_eq!(list, [(5, Some("look"), 7.0), (6, Some("look"), 0.0)]);
        // More frames of the same tick (a paused game) queue nothing more.
        assert!(w.frame(&mut world, &gaze, 5).0.is_empty());
        assert_eq!(w.frame(&mut world, &gaze, 6).0.len(), 2);
        assert!(w.frame(&mut world, &Gaze::none(GazeStatus::Lost), 7).0.is_empty());
    }

    #[test]
    fn what_is_shown_reaches_the_shader_values_only() {
        let mut world = World::new();
        let mut w = GazeWatch::new(looker);
        w.frame(&mut world, &Gaze::tracked([0.0; 3], [2.0, 0.0, 0.0]), 0);
        assert_eq!(
            world.resource::<GameShaderFrame>().values[3],
            [1.0, 0.0, 0.0, 1.0]
        );
        w.frame(&mut world, &Gaze::none(GazeStatus::Off), 1);
        assert_eq!(
            world.resource::<GameShaderFrame>().values[3],
            [0.0, 0.0, 0.0, 1.0]
        );
    }

    #[test]
    fn what_the_limits_refuse_is_told() {
        fn greedy() -> GazeFn {
            Box::new(|_, _, out| {
                for i in 0..=MAX_CHOICES {
                    out.choose(&format!("a{i}"), 1);
                }
                out.show(MAX_FRAME_VALUES, [0.0; 4]);
            })
        }
        let (events, refused) = GazeWatch::new(greedy).frame(&mut World::new(), &Gaze::default(), 0);
        assert_eq!(events.len(), 2 * MAX_CHOICES);
        assert_eq!(
            refused.map(|d| d.code.to_string()).as_deref(),
            Some(codes::REFUSED)
        );
    }

    #[test]
    fn a_ray_without_direction_is_no_gaze() {
        assert!(Gaze::tracked([0.0; 3], [0.0; 3]) == Gaze::none(GazeStatus::Lost));
        assert!(Gaze::tracked([f32::NAN, 0.0, 0.0], [0.0, 0.0, 1.0]) == Gaze::none(GazeStatus::Lost));
    }
}
