//! Hand gestures (decision 0609): what a hand is doing (a press, a stroke, a scoop, a clap),
//! worked out from the recorded hand inputs only, so a replay and a lockstep peer see the same
//! gestures.
//!
//! Opt in with [`HandGestures`] on a [`crate::Hand`]. Every tick the module turns the hand's
//! state into one integer [`Sample`] (millimetres, per mille, milliradians), the same for
//! every device, and runs the recognisers in `recognize.rs` over it. A tracked hand makes the
//! gestures by moving; a pointer or a pad makes them through the chords in [`SCREEN_TABLE`],
//! which name the hand's own grip and trigger and the actions on [`HandGestures`], all
//! rebindable in the action map (INP-1). A game adds gestures of its own as data
//! ([`GestureTemplates`]), matched by the same code.
//!
//! What a gesture does is the game's: it arrives as the engine event `hand_gesture` (the
//! hand's script gets it as `onMessage`), as a [`HandGesture`] in
//! [`HandGestureState::recent`], and as a [`crate::FeedbackKind::Gesture`] pulse per stage.

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;

use crate::TargetKind;

/// Opts a [`crate::Hand`] into gestures, and names what a screen device needs beyond its grip
/// and trigger. An empty action name reads 0. A tracked hand needs none of the actions: it
/// pushes, cups and turns by moving.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct HandGestures {
    /// Scene id of this hand's other hand, for the two-hand gestures (clap, cup, wring, pull
    /// apart); 0 for none. Set it on either hand of the pair, or both.
    pub pair: u64,
    /// Pointer and pad: pushes the hand into the surface under the cursor, 0..1 of
    /// [`PUSH_DEPTH_MM`] (press, stroke, poke, scoop).
    pub push: String,
    /// Pointer and pad: cups the hand (the grip reads as [`CUP_GRIP`]) for a device whose
    /// grip is a button (scoop, cup).
    pub cup: String,
    /// Pointer and pad: the hand moves in the air, so its motions count (draw, strike, fan and
    /// templates). Empty: they always count.
    pub air: String,
    /// Pointer and pad: one device acts as both hands, mirrored side by side (clap, cup, wring,
    /// pull apart). The cursor going left brings them together, right pulls them apart, up
    /// and down turns them against each other.
    pub both: String,
}

/// The grip amount as named bands, with [`BAND_MARGIN`] below each entry point before the
/// band is left, so a game maps how hard to what happens without reading a float.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum GripBand {
    #[default]
    Open,
    Touch,
    Hold,
    Squeeze,
    Crush,
}

impl GripBand {
    pub fn name(self) -> &'static str {
        match self {
            GripBand::Open => "open",
            GripBand::Touch => "touch",
            GripBand::Hold => "hold",
            GripBand::Squeeze => "squeeze",
            GripBand::Crush => "crush",
        }
    }

    pub fn parse(s: &str) -> Option<GripBand> {
        [
            GripBand::Open,
            GripBand::Touch,
            GripBand::Hold,
            GripBand::Squeeze,
            GripBand::Crush,
        ]
        .into_iter()
        .find(|b| b.name() == s)
    }

    /// The band of `grip` (per mille), given the band of the tick before.
    pub fn of(grip: i32, before: GripBand) -> GripBand {
        let entry = |b: GripBand| match b {
            GripBand::Open => 0,
            GripBand::Touch => BAND_TOUCH,
            GripBand::Hold => BAND_HOLD,
            GripBand::Squeeze => BAND_SQUEEZE,
            GripBand::Crush => BAND_CRUSH,
        };
        let up = [
            GripBand::Crush,
            GripBand::Squeeze,
            GripBand::Hold,
            GripBand::Touch,
        ]
        .into_iter()
        .find(|&b| grip >= entry(b))
        .unwrap_or(GripBand::Open);
        // Falling below a band's entry by less than the margin keeps the band.
        if before > up && grip >= entry(before) - BAND_MARGIN {
            before
        } else {
            up
        }
    }
}

/// The shape of a hand, from its grip band and trigger: what the recognisers ask for. On a
/// controller the grip closes the hand and the trigger curls the index finger; a pointer and
/// a pad have the same two amounts.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HandShape {
    /// Grip open, trigger up: a flat palm (press, stroke, fan, clap).
    #[default]
    Open,
    /// Grip in the touch band, trigger up: a cupped hand (scoop, cup).
    Cup,
    /// Grip held, trigger up: a pointing finger (poke, draw).
    Point,
    /// Trigger down, grip below hold: thumb and finger together (pinch).
    Pinch,
    /// Grip held and trigger down: a fist (strike, wring).
    Fist,
}

impl HandShape {
    pub fn name(self) -> &'static str {
        match self {
            HandShape::Open => "open",
            HandShape::Cup => "cup",
            HandShape::Point => "point",
            HandShape::Pinch => "pinch",
            HandShape::Fist => "fist",
        }
    }

    pub fn parse(s: &str) -> Option<HandShape> {
        [
            HandShape::Open,
            HandShape::Cup,
            HandShape::Point,
            HandShape::Pinch,
            HandShape::Fist,
        ]
        .into_iter()
        .find(|h| h.name() == s)
    }

    pub fn of(band: GripBand, trigger: i32) -> HandShape {
        let down = trigger >= TRIGGER_ON;
        match (band, down) {
            (GripBand::Open, false) => HandShape::Open,
            (GripBand::Touch, false) => HandShape::Cup,
            (GripBand::Open | GripBand::Touch, true) => HandShape::Pinch,
            (_, false) => HandShape::Point,
            (_, true) => HandShape::Fist,
        }
    }
}

/// Where a gesture is in its course. Each stage is one `hand_gesture` event and one feedback
/// pulse.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GestureStage {
    /// It has started (a press going in, a pinch closing, a cup formed).
    Begin,
    /// It went further (a press every [`PRESS_STEP_MM`] deeper).
    More,
    /// It is complete: the one stage every gesture has.
    #[default]
    Done,
}

impl GestureStage {
    pub fn name(self) -> &'static str {
        match self {
            GestureStage::Begin => "begin",
            GestureStage::More => "more",
            GestureStage::Done => "done",
        }
    }
}

/// The first set of gestures, by name. A template's name is its own.
pub const FIRST_SET: [&str; 12] = [
    "press",
    "stroke",
    "poke",
    "pinch",
    "scoop",
    "draw",
    "strike",
    "fan",
    "clap",
    "cup",
    "wring",
    "pull_apart",
];

/// How a pointer or a pad makes each gesture of the first set: `grip` and `trigger` are the
/// hand's own actions, `push`, `cup`, `air` and `both` the ones on [`HandGestures`]. A tracked
/// hand makes each by moving as the name says.
pub const SCREEN_TABLE: [(&str, &str); 12] = [
    ("press", "push over a surface, cursor still (depth: push x 60 mm)"),
    ("stroke", "push and move the cursor along the surface"),
    ("poke", "grip, then a quick push"),
    ("pinch", "trigger, grip open"),
    ("scoop", "cup, push into ground or fluid, move the cursor"),
    ("draw", "grip and air, move the cursor"),
    ("strike", "grip, trigger and air, flick the cursor"),
    ("fan", "air, sweep the cursor with the hand open"),
    ("clap", "both, flick the cursor left"),
    ("cup", "both and cup, cursor left until the hands meet, hold"),
    (
        "wring",
        "both, grip and trigger, hands together, cursor up or down",
    ),
    ("pull_apart", "both and grip on one thing, cursor right"),
];

/// One gesture a hand made. Engine-written; also the detail of the `hand_gesture` event.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct HandGesture {
    pub tick: u64,
    /// A name of [`FIRST_SET`] or of a template.
    pub name: String,
    pub stage: GestureStage,
    /// Per mille: how hard, deep, fast or far, each gesture its own way.
    pub strength: i32,
    /// Scene id of what the hand was on or pointing at, 0 for none.
    pub target: u64,
    pub kind: TargetKind,
    /// Where it happened (world, millimetres).
    pub place: [i32; 3],
}

/// One tick of a hand, in integers, the same for every device. Engine-written.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct Sample {
    /// Where the hand is, for motion (mm). A tracked hand: its position. A pointer or pad: a
    /// point that the cursor moves across a plane facing the viewer, [`SCREEN_SPAN_MM`] per
    /// view, and that a push takes into the surface.
    pub pos: [i32; 3],
    /// Where the hand acts in the world (mm): the tracked hand, or the surface under the
    /// cursor.
    pub place: [i32; 3],
    /// mm/s, from the tick before.
    pub vel: [i32; 3],
    /// Rotation speed, mrad/s, world axes.
    pub spin: [i32; 3],
    /// Per mille.
    pub grip: i32,
    pub trigger: i32,
    pub band: GripBand,
    pub shape: HandShape,
    /// On or in a surface.
    pub contact: bool,
    /// How far into it (mm).
    pub depth: i32,
    /// Its outward normal, per mille.
    pub normal: [i32; 3],
    pub kind: TargetKind,
    /// What the hand is on or points at.
    pub target: u64,
    pub holding: u64,
    /// The nearest grabbable within reach, held or not (a hand closed on a load another hand
    /// already holds is on it too).
    pub near: u64,
    /// The hand's motions count (a pointer or pad needs `air` held when it is named).
    pub air: bool,
}

/// A hand's gesture state: the samples of the last tick and what each recogniser has seen so
/// far. Engine-written simulation state (hashed and saved), on hands with [`HandGestures`].
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct HandGestureState {
    pub band: GripBand,
    pub shape: HandShape,
    /// The last tick's sample (and the mirrored second hand's, in `both` mode).
    pub last: Sample,
    pub twin: Sample,
    /// A pointer or pad hand's motion point before the push (mm), and its cursor.
    pub plane: [i32; 3],
    pub cursor: [i32; 2],
    /// `both` mode: the gap between the two hands (mm) and where they are centred.
    pub both_on: bool,
    pub both_gap: i32,
    pub both_centre: [i32; 3],
    /// A tracked hand's surface while it is in one: a point (mm) and normal (per mille).
    pub surface_point: [i32; 3],
    pub surface_normal: [i32; 3],
    pub surface_entity: u64,
    pub surface_kind: TargetKind,
    /// The contact in progress: ticks, deepest (mm), sideways travel (mm), approach speed
    /// (mm/s), shape at entry, scooped volume (mm^3), path (mm), stages fired.
    pub touch_ticks: u32,
    pub touch_depth: i32,
    pub touch_travel: i32,
    pub touch_speed: i32,
    pub touch_shape: HandShape,
    pub touch_volume: i64,
    pub touch_path: Vec<[i32; 3]>,
    pub press_on: bool,
    pub press_next: i32,
    pub stroke_on: bool,
    pub poked: bool,
    /// The motion in progress: on, shape, ticks, length (mm), top speed (mm/s), ticks still,
    /// where it began (mm), its path (motion points, mm) and places, whether it touched.
    pub move_on: bool,
    pub move_shape: HandShape,
    pub move_ticks: u32,
    pub move_len: i32,
    pub move_peak: i32,
    pub move_still: u32,
    pub move_start: [i32; 3],
    pub move_path: Vec<[i32; 3]>,
    pub move_places: Vec<[i32; 3]>,
    pub move_touched: bool,
    pub move_poked: bool,
    /// The last finished motion, for two-hand templates: the tick it ended, its shape and its
    /// path resampled and scaled to per mille of its size, in the viewer's frame.
    pub ended_tick: u64,
    pub ended_shape: HandShape,
    pub ended_path: Vec<[i32; 3]>,
    pub pinch_on: bool,
    /// Pair recognisers (kept by the hand that owns the pair): ticks since the hands were apart,
    /// ticks the cup has stood, the turn of each hand (mrad), the gap a pull began at.
    pub clap_age: u32,
    pub cup_ticks: u32,
    pub cup_on: bool,
    pub wring_a: i32,
    pub wring_b: i32,
    pub wring_ticks: u32,
    pub pull_on: bool,
    pub pull_base: i32,
    pub pull_done: bool,
    /// The gestures of the last ticks, oldest first, at most [`RECENT`], none older than
    /// [`RECENT_TICKS`].
    pub recent: Vec<HandGesture>,
}

/// A gesture a game adds as data: a path shape, one hand or two, a shape and a band, matched
/// by the code that matches the first set's motions.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct GestureTemplate {
    pub name: String,
    /// 1 or 2. Two: both hands of a pair trace the path, the first as written, the second
    /// mirrored left to right, ending within [`PAIR_TICKS`] of each other.
    pub hands: u8,
    /// A [`HandShape`] name the hand must hold while tracing, or empty for any.
    pub shape: String,
    /// The least [`GripBand`] name, or empty for any.
    pub band: String,
    /// The path, any scale, in the viewer's frame: x right, y up, z towards the viewer. Two
    /// points or more.
    pub path: Vec<[f32; 3]>,
    /// How far off the drawn path may be, per mille of its size; 0 means
    /// [`TEMPLATE_TOLERANCE`].
    pub tolerance: i32,
}

/// The game's own gestures (decision 0609). A scene resource; a hand with [`HandGestures`]
/// matches every motion it makes against them.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct GestureTemplates {
    pub templates: Vec<GestureTemplate>,
}

/// Grip band entry points, per mille, and the margin below one before it is left.
pub const BAND_TOUCH: i32 = 150;
pub const BAND_HOLD: i32 = 400;
pub const BAND_SQUEEZE: i32 = 700;
pub const BAND_CRUSH: i32 = 920;
pub const BAND_MARGIN: i32 = 50;
/// The trigger is down from here (per mille).
pub const TRIGGER_ON: i32 = 500;
/// The grip a `cup` action gives (per mille, in the touch band).
pub const CUP_GRIP: i32 = 300;
/// A full push takes a pointer or pad hand this far into the surface (mm).
pub const PUSH_DEPTH_MM: i32 = 60;
/// A pointer or pad cursor crossing the whole view moves the hand this far (mm).
pub const SCREEN_SPAN_MM: i32 = 3000;
/// `both` mode: the gap the two hands start with (mm), and how far they turn when the cursor
/// crosses the view from top to bottom (mrad).
pub const BOTH_GAP_MM: i32 = 300;
pub const BOTH_ROLL_MRAD: i32 = 6000;
/// A move faster than this is a jump (a cursor or a scripted hand put somewhere): it ends the
/// motion in progress and counts for nothing (mm/s).
pub const JUMP_SPEED: i32 = 20_000;

/// Press: deeper than this (mm), a pulse every step deeper; full strength at full depth.
pub const PRESS_MIN_MM: i32 = 10;
pub const PRESS_STEP_MM: i32 = 10;
pub const PRESS_FULL_MM: i32 = 60;
/// Stroke: a contact that travels this far along the surface (mm).
pub const STROKE_MIN_MM: i32 = 60;
pub const STROKE_FULL_MM: i32 = 600;
/// Poke: a pointing hand that comes in at least this fast (mm/s) and is out again within
/// [`POKE_TICKS`].
pub const POKE_SPEED: i32 = 400;
pub const POKE_TICKS: u32 = 15;
pub const POKE_FULL: i32 = 3000;
/// Scoop: a cupped hand this wide (mm) through ground or fluid, at least this much (mm^3).
pub const CUP_WIDTH_MM: i64 = 80;
pub const SCOOP_MIN_MM3: i64 = 100_000;
pub const SCOOP_FULL_MM3: i64 = 2_000_000;
/// A motion is the hand moving faster than this (mm/s); it ends after this many still ticks.
pub const MOVE_MIN_SPEED: i32 = 150;
pub const MOVE_STILL_TICKS: u32 = 3;
/// A motion shorter than this many moving ticks counts for nothing.
pub const MOVE_MIN_TICKS: u32 = 3;
/// Draw: a pointing motion at least this long (mm).
pub const DRAW_MIN_MM: i32 = 100;
/// Strike: a fist at least this fast (mm/s) over at least this far (mm).
pub const STRIKE_SPEED: i32 = 2000;
pub const STRIKE_MIN_MM: i32 = 100;
pub const STRIKE_FULL: i32 = 6000;
/// Fan: an open hand through the air at least this fast on average (mm/s), this far (mm),
/// and nearly straight (the ends at least 7/10 of the path apart).
pub const FAN_SPEED: i32 = 800;
pub const FAN_MIN_MM: i32 = 250;
pub const FAN_FULL: i32 = 3000;
/// Clap: two open hands from at least `OPEN` apart to at most `SHUT` within `TICKS`, closing
/// at least `SPEED` fast with each hand coming at least `EACH` fast (mm, mm/s, ticks).
pub const CLAP_OPEN_MM: i32 = 120;
pub const CLAP_SHUT_MM: i32 = 50;
pub const CLAP_TICKS: u32 = 12;
pub const CLAP_SPEED: i32 = 600;
pub const CLAP_EACH: i32 = 150;
pub const CLAP_FULL: i32 = 4000;
/// Cup: two cupped hands at most this far apart (mm), both slower than `STILL` for `TICKS`.
pub const CUP_DIST_MM: i32 = 70;
pub const STILL_SPEED: i32 = 80;
pub const CUP_TICKS: u32 = 10;
pub const CUP_FULL_TICKS: u32 = 120;
/// Wring: two fists at most this far apart (mm), each turned the other way round the line
/// between them by at least `EACH`, `TOTAL` between them, within `TICKS` (mrad, ticks).
pub const WRING_DIST_MM: i32 = 180;
pub const WRING_EACH_MRAD: i32 = 300;
pub const WRING_TOTAL_MRAD: i32 = 1200;
pub const WRING_TICKS: u32 = 90;
/// Pull apart: both hands holding on one thing, the gap grown by this much (mm).
pub const PULL_MM: i32 = 100;
pub const PULL_FULL_MM: i32 = 400;
/// Templates: points a path is resampled to, and the default tolerance (per mille).
pub const TEMPLATE_POINTS: usize = 16;
pub const TEMPLATE_TOLERANCE: i32 = 150;
/// Two-hand templates: both hands end their motions within this many ticks.
pub const PAIR_TICKS: u32 = 6;
/// Recent gestures kept on a hand.
pub const RECENT: usize = 8;
pub const RECENT_TICKS: u64 = 120;
/// Points kept in a path (contact or motion places), and motion points kept for templates.
pub const PATH_POINTS: usize = 16;
pub const MOTION_POINTS: usize = 64;
