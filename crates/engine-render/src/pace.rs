//! Smooth motion between ticks (decision 0410): the real-time loops' tick accumulator and the
//! placements of the tick before, so a frame can be drawn part of the way between two ticks.
//!
//! Nothing here is simulation state. The [`Pacer`] lives in the window or headset loop (one
//! per loop, on its stack frame), the world never sees it, and `state_hash` cannot depend on
//! it. With no `FrameInterpolation` resource (or `on: false`) it records nothing and draws the
//! latest tick through [`extract`], exactly as the loops did before.

use crate::extract::{FrameData, extract, extract_blended};
use bevy_ecs::entity::Entity;
use bevy_ecs::world::World;
use engine_core::Sim;
use engine_core::active::Off;
use engine_core::builtin::{DEFAULT_DT, FixedStep, Position, SimClock};
use engine_core::scene::SceneId;
use engine_core::spatial::{FrameInterpolation, LookAt, Model, MotionSnap, Pose, Transform};
use glam::{Quat, Vec3};
use std::collections::HashMap;

/// Where an entity was drawn at a tick: its own translation, rotation and scale (before
/// `LookAt`), the `LookAt` target, and its `MotionSnap` count.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
    pub look: Option<Vec3>,
    /// `MotionSnap.count`, `None` without the component (adding it snaps too).
    pub snap: Option<u32>,
    /// Animated node matrices of a model (decision 0411), when it has a `Pose`.
    pub pose: Option<Pose>,
    /// The entity's `CellPosition` (zero without one): a record from another cell is moved
    /// into the entity's new cell before blending (decision 0379).
    pub cell: [i32; 3],
}

/// The placements of every placed, switched-on entity at one tick, keyed by scene id.
///
/// The map owns its records; it is cleared and refilled in place each capture, so after the
/// first frames it allocates only when the scene grows (bounded by the entity count).
#[derive(Debug, Default)]
pub struct MotionHistory {
    records: HashMap<u64, Placement>,
    /// The tick the records are from; `None` before the first capture.
    tick: Option<u64>,
}

/// Translation, rotation (normalized) and scale of an entity, before `LookAt`. The same reading
/// as `extract::world_matrix`, so a blend at `alpha = 1` lands where the exact tick is drawn.
pub fn parts(t: Option<&Transform>, p: Option<&Position>) -> (Vec3, Quat, Vec3) {
    let t = t.copied().unwrap_or_default();
    let translation = p.map_or(
        Vec3::new(t.translation.x, t.translation.y, t.translation.z),
        |p| Vec3::new(p.x, p.y, p.z),
    );
    let r = t.rotation;
    let rotation = Quat::from_xyzw(r.x, r.y, r.z, r.w).normalize();
    (translation, rotation, Vec3::new(t.scale.x, t.scale.y, t.scale.z))
}

impl MotionHistory {
    /// Records every switched-on entity that has a `Transform` or `Position`.
    pub fn capture(&mut self, world: &World) {
        self.records.clear();
        self.tick = world.get_resource::<SimClock>().map(|c| c.tick);
        let Some(mut q) = world.try_query::<(
            Entity,
            &SceneId,
            Option<&Transform>,
            Option<&Position>,
            Option<&LookAt>,
        )>() else {
            return;
        };
        // Looked up per entity only once the world has the component at all.
        let offs = world.components().component_id::<Off>().is_some();
        let snaps = world.components().component_id::<MotionSnap>().is_some();
        let poses = world.components().component_id::<Pose>().is_some();
        for (e, id, t, p, look) in q.iter(world) {
            if t.is_none() && p.is_none() {
                continue;
            }
            if offs && world.get::<Off>(e).is_some() {
                continue;
            }
            let (translation, rotation, scale) = parts(t, p);
            // Cloned: the history must outlive this tick's pose, which the next tick rewrites.
            // Only models with a pose pay for it, once per frame.
            let pose = if poses && world.get::<Model>(e).is_some() {
                world.get::<Pose>(e).cloned()
            } else {
                None
            };
            self.records.insert(
                id.0,
                Placement {
                    translation,
                    rotation,
                    scale,
                    look: look.map(|l| Vec3::new(l.target.x, l.target.y, l.target.z)),
                    snap: if snaps {
                        world.get::<MotionSnap>(e).map(|s| s.count)
                    } else {
                        None
                    },
                    pose,
                    cell: engine_core::frame::cell_of(world, e),
                },
            );
        }
    }

    /// The record of entity `id`, if the history is from the tick right before `tick`.
    pub fn get(&self, id: u64, tick: u64) -> Option<&Placement> {
        if self.tick.is_some_and(|t| t + 1 == tick) {
            self.records.get(&id)
        } else {
            None
        }
    }

    /// How many entities are recorded.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Forgets every record (a new scene, a lost device): the next frames draw exact ticks
    /// until a tick has been captured again.
    pub fn clear(&mut self) {
        self.records.clear();
        self.tick = None;
    }
}

/// `FrameInterpolation` when the world has it switched on.
pub fn settings(world: &World) -> Option<FrameInterpolation> {
    world
        .get_resource::<FrameInterpolation>()
        .copied()
        .filter(|f| f.on)
}

fn step_of(world: &World) -> f64 {
    world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt) as f64
}

/// The fixed-step accumulator of a real-time loop plus the motion history (decision 0410).
///
/// A loop adds real time with [`Pacer::add`], runs `while pacer.due(world) { pacer.step(sim) }`
/// and draws with [`Pacer::extract`].
#[derive(Debug, Default)]
pub struct Pacer {
    accumulator: f64,
    history: MotionHistory,
}

impl Pacer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Owes the simulation `elapsed` real seconds (times `TimeControl.scale`, capped at 8
    /// ticks, decision 0340).
    pub fn add(&mut self, elapsed: f64, world: &World) {
        self.accumulator = engine_core::time::accumulate(self.accumulator, elapsed, step_of(world), world);
    }

    /// A tick is owed.
    pub fn due(&self, world: &World) -> bool {
        self.accumulator >= step_of(world)
    }

    /// Runs one owed tick. Before the last tick this frame owes, records the placements (only
    /// with interpolation on), so the history is always the tick before the latest.
    pub fn step(&mut self, sim: &mut Sim) {
        let dt = step_of(&sim.world);
        if self.accumulator - dt < dt && settings(&sim.world).is_some() {
            self.history.capture(&sim.world);
        }
        sim.step();
        self.accumulator -= dt;
    }

    /// Drops the time owed (the window was hidden and does not owe that time on return).
    pub fn reset(&mut self) {
        self.accumulator = 0.0;
    }

    /// How far (0..1) the next tick is due: the share of the way from the tick before to the
    /// latest tick that a frame drawn now shows.
    pub fn alpha(&self, world: &World) -> f32 {
        (self.accumulator / step_of(world)).clamp(0.0, 1.0) as f32
    }

    pub fn history(&self) -> &MotionHistory {
        &self.history
    }

    pub fn history_mut(&mut self) -> &mut MotionHistory {
        &mut self.history
    }

    /// Where entity `e` (scene id `id`, whose latest translation and rotation are given) is
    /// drawn now: blended from the tick before under `FrameInterpolation`, with the same snap
    /// rules as [`Pacer::extract`]. For loops that place something themselves (a headset's
    /// play space follows its rig).
    pub fn blend_placement(
        &self,
        world: &World,
        e: Entity,
        id: u64,
        translation: Vec3,
        rotation: Quat,
    ) -> (Vec3, Quat) {
        if settings(world).is_none() {
            return (translation, rotation);
        }
        let alpha = self.alpha(world);
        let blend = crate::extract::Blend::new(world, alpha, &self.history);
        match blend.record(world, e, id, translation) {
            Some(prev) => (
                blend.prev_translation(world, e, prev).lerp(translation, alpha),
                prev.rotation.slerp(rotation.normalize(), alpha),
            ),
            None => (translation, rotation),
        }
    }

    /// The frame to draw now: blended under `FrameInterpolation`, else the latest tick.
    pub fn extract(&self, world: &World) -> FrameData {
        match settings(world) {
            Some(_) => extract_blended(world, self.alpha(world), &self.history),
            None => extract(world),
        }
    }
}
