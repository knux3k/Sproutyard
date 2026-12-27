//! Sproutyard hands (decision 0517): one way to point at, grab, carry and throw things with a
//! mouse, a pad or a tracked hand, so a game writes its interaction once.
//!
//! A [`Hand`] reads only recorded input: the pointer (`pointer.x`, `pointer.y`), a pad's
//! sticks and buttons, or a tracked pose that the headset module has already put on an entity.
//! Each source gives the same three things every tick: a ray (and a pose), a grip amount and a
//! trigger amount. From them the module writes:
//! - [`HandState`]: where the hand is, how it moves, what it holds (simulation state, hashed);
//! - [`HandTarget`]: what the hand points at, with a [`TargetKind`] (a body, the ground, a
//!   crowd agent, a fluid) so the game decides what a grab there means;
//! - [`Held`] (and [`HeldSecond`] for a second hand) on what it carries;
//! - [`HandFeedback`] (touch, grab, strain, impact, release) for the devices to play, and the
//!   same as engine events (`hand_grab`, ...) for scripts and tests.
//!
//! Carrying is by velocity, as the headset module always did: a held dynamic body still
//! collides, so it goes round a wall rather than through it. Releasing throws it with the
//! hand's recent motion. Code grabs and releases with [`HandCommand`].
//!
//! [`Grabbable`] and [`Held`] live here and keep their names and fields; the headset module
//! (`engine-xr`) uses them from here and calls [`carry`] for its own `XrHand`, so scene files
//! and headset hashes do not change.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::Registry;
use engine_core::builtin::SceneRef;
use engine_core::module::Module;
use engine_core::spatial::{Quat, Vec3};

pub mod carry;
pub mod gesture_steps;
mod gesture_tick;
pub mod gestures;
pub mod math;
pub mod recognize;
pub mod rumble;
pub mod steps;
mod systems;

pub use gesture_tick::viewer_axes;
pub use gestures::{
    GestureStage, GestureTemplate, GestureTemplates, GripBand, HandGesture, HandGestureState, HandGestures,
    HandShape,
};

/// Can be picked up by a hand (a [`Hand`] or the headset module's `XrHand`). With a dynamic
/// `RigidBody` the object is moved by velocity while held, so it still collides (it cannot
/// pass through walls); without one its `Transform` follows the hand exactly.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct Grabbable {
    /// Snap the object's origin and rotation to the grip (tools, guns); otherwise keep the
    /// offset it had when grabbed (boxes, loose items).
    pub snap: bool,
}

/// On an object while a hand holds it. Written by the hands and headset modules.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct Held {
    pub hand: SceneRef,
    /// The object's pose relative to the grip.
    pub offset_translation: Vec3,
    pub offset_rotation: Quat,
}

/// On an object a second [`Hand`] holds as well (two hands on a plank or a big box): it is
/// carried to the middle of where each hand would put it. When the first hand lets go, the
/// second becomes [`Held`]. Written by the hands module.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct HeldSecond {
    pub hand: SceneRef,
    pub offset_translation: Vec3,
    pub offset_rotation: Quat,
}

/// Where a hand's ray and grip come from. Every source reads recorded actions only, so a
/// recording or a lockstep peer drives it the same way. An empty action name reads 0.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub enum HandSource {
    /// The mouse: a ray from the pointer through `camera` (0: the camera under the pointer).
    /// The hand sits on the surface under the cursor; what it carries glides that high above
    /// the surface as it stood when taken, keeping its rotation. `depth` (the wheel,
    /// `axis:MouseWheel`) moves it along the ray: down (negative) towards the viewer, up back
    /// out to the surface, [`POINTER_DEPTH_STEP`] metres per notch.
    Pointer {
        /// Scene id of the camera, 0 for the camera under the pointer (a plain number, so 0
        /// is not a dangling reference).
        camera: u64,
        grip: String,
        trigger: String,
        depth: String,
    },
    /// A pad: `aim_x` and `aim_y` move a cursor across the view at [`PAD_CURSOR_SPEED`] views
    /// per second (up on the stick is up on the screen); otherwise like `Pointer`, with
    /// `depth` in metres per second at full tilt ([`PAD_DEPTH_SPEED`]; negative is nearer).
    Pad {
        camera: u64,
        aim_x: String,
        aim_y: String,
        grip: String,
        trigger: String,
        depth: String,
    },
    /// A tracked controller or hand: the hand is entity `follow` (the headset module's
    /// `XrTracked` grip) and points along its -Z. It grabs the nearest [`Grabbable`] within
    /// reach, else what its ray hits within reach.
    Tracked {
        follow: SceneRef,
        grip: String,
        trigger: String,
    },
}

impl Default for HandSource {
    fn default() -> Self {
        HandSource::Pointer {
            camera: 0,
            grip: String::new(),
            trigger: String::new(),
            depth: String::new(),
        }
    }
}

/// A hand that points, grabs, carries and throws (decision 0517).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Hand {
    pub source: HandSource,
    /// Metres: the farthest a grab reaches (from the hand for tracked hands, from the ray's
    /// start for the pointer and the pad) and the farthest a held object may trail before it
    /// drops. 0 means [`DEFAULT_REACH`].
    pub reach: f32,
    /// Metres per second: the fastest the hand moves what it carries and throws. 0 means
    /// [`DEFAULT_STRENGTH`].
    pub strength: f32,
}

impl Hand {
    pub fn reach(&self) -> f32 {
        if self.reach > 0.0 {
            self.reach
        } else {
            DEFAULT_REACH
        }
    }

    pub fn strength(&self) -> f32 {
        if self.strength > 0.0 {
            self.strength
        } else {
            DEFAULT_STRENGTH
        }
    }
}

/// Reach when [`Hand::reach`] is 0.
pub const DEFAULT_REACH: f32 = 3.0;
/// Strength when [`Hand::strength`] is 0.
pub const DEFAULT_STRENGTH: f32 = 20.0;
/// Views per second a full pad stick moves the cursor.
pub const PAD_CURSOR_SPEED: f32 = 0.75;
/// Metres one unit of a pointer hand's `depth` action (one wheel step) moves a held object.
pub const POINTER_DEPTH_STEP: f32 = 0.25;
/// Metres per second a full `depth` axis moves a pad hand's held object.
pub const PAD_DEPTH_SPEED: f32 = 2.0;
/// Added to the height a pointer or pad hand lifts what it takes, so it clears the surface.
pub const LIFT_MARGIN: f32 = 0.02;
/// Longest pointing ray (metres): what the hand points at may lie beyond its reach.
pub const RAY_RANGE: f32 = 500.0;
/// A held object further than this from where the hand wants it is straining.
pub const STRAIN_DISTANCE: f32 = 0.25;
/// Ticks of hand history averaged into the throw velocity (as the headset module).
pub const MOTION_TICKS: usize = 5;

/// What a hand points at. Written by the hands module every tick.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TargetKind {
    /// The ray hits nothing.
    #[default]
    Nothing,
    /// Something that moves (a dynamic or kinematic body).
    Body,
    /// Fixed level geometry or a collider without a body.
    Ground,
    /// A crowd or navigation agent.
    Agent,
    /// A fluid.
    Fluid,
}

impl TargetKind {
    pub fn name(self) -> &'static str {
        match self {
            TargetKind::Nothing => "nothing",
            TargetKind::Body => "body",
            TargetKind::Ground => "ground",
            TargetKind::Agent => "agent",
            TargetKind::Fluid => "fluid",
        }
    }
}

/// What the hand's ray hits this tick (the held object is skipped). Written by the module.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct HandTarget {
    /// Scene id of the entity hit, 0 for none.
    pub entity: u64,
    pub point: Vec3,
    pub normal: Vec3,
    /// Metres from the ray's start.
    pub distance: f32,
    pub kind: TargetKind,
    /// The entity has [`Grabbable`] and is within reach.
    pub grabbable: bool,
}

/// A hand's pose, motion and hold. Written by the hands module every tick.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct HandState {
    /// Where the hand is (world).
    pub position: Vec3,
    pub rotation: Quat,
    pub ray_origin: Vec3,
    /// Length 1.
    pub ray_direction: Vec3,
    /// The pad's cursor (view fractions; the pointer's for a pointer hand).
    pub cursor_x: f32,
    pub cursor_y: f32,
    /// This tick's grip and trigger amounts (0..1).
    pub grip: f32,
    pub trigger: f32,
    /// Scene id of the object held, 0 for none.
    pub holding: u64,
    /// The hold came from code ([`HandCommand`]): the grip does not end it.
    pub held_by_code: bool,
    /// Metres above the surface under the cursor where a pointer or pad hand carries (set at
    /// the grab from how high the object stood).
    pub lift: f32,
    /// Metres back from that surface towards the viewer (lowered by the `depth` action).
    pub pull: f32,
    /// The held object is further than [`STRAIN_DISTANCE`] from where the hand wants it.
    pub straining: bool,
    /// Scene id of the grabbable entity last touched (reported once per touch), 0 for none.
    pub touching: u64,
    /// Recent hand positions, oldest first, at most [`MOTION_TICKS`].
    pub positions: Vec<Vec3>,
    /// Average velocity over `positions` (m/s): a thrown object leaves with this.
    pub velocity: Vec3,
    /// Rotation speed over the last tick (radians per second, world axes).
    pub angular_velocity: Vec3,
}

/// Grab or release from code: put it on a [`Hand`]; the module acts on it in its next step
/// and removes it. `grab` names the entity to take (it must be [`Grabbable`]; reach does not
/// apply); `release` lets go (and throws with the hand's motion).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct HandCommand {
    /// Scene id of what to take, 0 for nothing.
    pub grab: u64,
    pub release: bool,
}

/// A kind of feedback for the device to play.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedbackKind {
    /// The hand came onto something it can grab.
    Touch,
    Grab,
    Release,
    /// What the hand carries is held back (a wall, a heavy load).
    Strain,
    /// What the hand carries hit something.
    Impact,
    /// A stage of a gesture (decision 0609): a press going in, a stroke done, a clap.
    Gesture,
}

impl FeedbackKind {
    /// The engine event kind (`hand_grab`, ...).
    pub fn event(self) -> &'static str {
        match self {
            FeedbackKind::Touch => "hand_touch",
            FeedbackKind::Grab => "hand_grab",
            FeedbackKind::Release => "hand_release",
            FeedbackKind::Strain => "hand_strain",
            FeedbackKind::Impact => "hand_impact",
            FeedbackKind::Gesture => "hand_gesture",
        }
    }
}

/// One piece of feedback.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Feedback {
    /// The hand's scene id.
    pub hand: u64,
    pub kind: FeedbackKind,
    /// 0..1.
    pub strength: f32,
}

/// Feedback from the latest hands step, for each device to play its own way: the headset
/// module turns a tracked hand's into haptic pulses, a pad's become rumble ([`rumble`], decision 0758), a
/// mouse shows it as a cursor. Not simulation state; replaced every step.
#[derive(Resource, Debug, Clone, Default)]
pub struct HandFeedback {
    pub events: Vec<Feedback>,
}

impl HandFeedback {
    /// Most feedback kept per step (bounded, decision 0032).
    pub const MAX: usize = 32;

    pub fn push(&mut self, f: Feedback) {
        if self.events.len() < Self::MAX {
            self.events.push(f);
        }
    }
}

/// The hands module's systems, for modules that must run before or after them (the headset
/// module places its grips before them).
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HandSystems {
    /// Rays, targets, grab, carry and throw (`Stage::Logic`, before physics).
    Tick,
    /// The same for `WhilePaused` hands in a paused tick (`LivePass::Move`, decision 0357).
    Live,
}

/// The hands module. Add it to the engine (`Engine::builder().module(HandsModule)`).
pub struct HandsModule;

impl Module for HandsModule {
    fn name(&self) -> &'static str {
        "hands"
    }

    fn register(&self, r: &mut Registry) {
        r.register_component::<Hand>();
        r.register_component::<HandState>();
        r.register_component::<HandTarget>();
        r.register_component::<HandCommand>();
        r.register_component::<Grabbable>();
        r.register_component::<Held>();
        r.register_component::<HeldSecond>();
        r.register_component::<HandGestures>();
        r.register_component::<HandGestureState>();
        r.register_resource::<GestureTemplates>();
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        // Before physics, so a carry's or a throw's velocity is used by this tick's step.
        // Gestures right after, in the same set, so whatever runs after the hands (the headset's
        // haptics) also sees their pulses.
        schedule.add_systems(
            (
                systems::hands_tick,
                gesture_tick::gestures_tick,
                rumble::pad_rumble,
            )
                .chain()
                .in_set(engine_core::sets::LogicSet::Hands)
                .in_set(HandSystems::Tick),
        );
        // In a paused tick `WhilePaused` hands still aim, grab and carry; what they hold is
        // placed, not pushed (decision 0357).
        schedule.add_systems(
            (
                systems::hands_tick,
                gesture_tick::gestures_tick,
                rumble::pad_rumble,
            )
                .chain()
                .in_set(engine_core::time::LivePass::Move)
                .in_set(HandSystems::Live),
        );
    }

    fn init(&self, world: &mut World) -> engine_core::Result<()> {
        world.insert_resource(HandFeedback::default());
        world.insert_resource(engine_core::module::HandReader(read_hand));
        Ok(())
    }
}

/// The [`engine_core::module::HandReader`] of this module: a hand's grip, trigger, hold and
/// the grabbable thing it points at, from the last hands step.
fn read_hand(world: &World, e: Entity) -> Option<engine_core::module::HandReading> {
    let state = world.get::<HandState>(e)?;
    let near = world
        .get::<HandTarget>(e)
        .filter(|t| t.grabbable)
        .map_or(0, |t| t.entity);
    Some(engine_core::module::HandReading {
        grip: state.grip,
        trigger: state.trigger,
        holding: state.holding,
        near,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_headset_and_hands_modules_may_both_register_the_shared_types() {
        let mut r = Registry::new();
        r.register_component::<Grabbable>();
        r.register_component::<Held>();
        HandsModule.register(&mut r);
        assert!(r.get("Grabbable").is_some() && r.get("HeldSecond").is_some());
        assert!(r.problems().is_empty(), "{:?}", r.problems());
    }

    #[test]
    fn what_a_deleted_hand_held_is_let_go_or_passed_to_the_other_hand() {
        use engine_core::scene::SceneId;
        let held = |hand: u64| Held {
            hand: SceneRef(hand),
            offset_translation: Vec3::default(),
            offset_rotation: Quat::default(),
        };
        let second = |hand: u64| HeldSecond {
            hand: SceneRef(hand),
            offset_translation: Vec3::default(),
            offset_rotation: Quat::default(),
        };
        let mut w = World::new();
        // Hand 11 is still there; hands 10 and 12 were deleted.
        w.spawn(SceneId(11));
        let alone = w.spawn((SceneId(3), held(10))).id();
        let shared = w.spawn((SceneId(4), held(10), second(11))).id();
        let both = w.spawn((SceneId(5), held(10), second(12))).id();
        let kept = w.spawn((SceneId(6), held(11), second(12))).id();
        systems::hands_tick(&mut w);
        assert!(w.get::<Held>(alone).is_none(), "nobody holds it");
        assert_eq!(
            w.get::<Held>(shared).map(|h| h.hand.0),
            Some(11),
            "the other hand has it"
        );
        assert!(w.get::<HeldSecond>(shared).is_none());
        assert!(w.get::<Held>(both).is_none() && w.get::<HeldSecond>(both).is_none());
        assert_eq!(w.get::<Held>(kept).map(|h| h.hand.0), Some(11));
        assert!(w.get::<HeldSecond>(kept).is_none());
    }

    #[test]
    fn a_hand_on_a_scaled_viewer_keeps_what_trails_within_its_scaled_reach() {
        use engine_core::scene::SceneId;
        use engine_core::spatial::Transform;
        let mut w = World::new();
        w.spawn((
            SceneId(20),
            engine_core::frame::ViewScale { scale: 1000.0 },
            Transform::default(),
        ));
        let hand = Hand {
            source: HandSource::Tracked {
                follow: SceneRef(20),
                grip: String::new(),
                trigger: String::new(),
            },
            reach: 1.0,
            ..Default::default()
        };
        let state = HandState {
            holding: 3,
            ..Default::default()
        };
        let he = w.spawn((SceneId(10), hand, state)).id();
        let at = Transform {
            translation: Vec3::new(5.0, 0.0, 0.0),
            ..Default::default()
        };
        let obj = w
            .spawn((
                SceneId(3),
                at,
                Held {
                    hand: SceneRef(10),
                    offset_translation: Vec3::default(),
                    offset_rotation: Quat::default(),
                },
            ))
            .id();
        // 5 m behind a hand of 1 m reach on a viewer 1000 times bigger: 5 mm for the player.
        systems::carry_all(&mut w, &[(10, he)], 1.0 / 60.0, 1, false);
        assert!(w.get::<Held>(obj).is_some(), "still held");
        assert!(
            w.get::<HandState>(he).is_some_and(|s| !s.straining),
            "and no strain"
        );
    }

    #[test]
    fn zero_reach_and_strength_mean_the_defaults() {
        let h = Hand::default();
        assert_eq!((h.reach(), h.strength()), (DEFAULT_REACH, DEFAULT_STRENGTH));
        let feedback = FeedbackKind::Strain.event();
        assert_eq!(feedback, "hand_strain");
    }
}
