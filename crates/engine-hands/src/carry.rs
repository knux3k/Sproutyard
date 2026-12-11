//! Picking up, carrying and throwing, shared by [`crate::Hand`] and the headset module's
//! `XrHand`. The arithmetic is the headset module's from before decision 0517, step for step,
//! so its pinned hashes stay as they were.

use crate::math::{angular_velocity, compose, length, relative, scale, sub};
use crate::{Grabbable, Held};
use bevy_ecs::prelude::*;
use engine_core::builtin::{SceneRef, Velocity};
use engine_core::spatial::{Quat, Transform, Vec3};
use engine_physics::components::{AngularVelocity, BodyKind, RigidBody};

/// The object has a dynamic `RigidBody` (it is carried by velocity).
pub fn is_dynamic(world: &World, e: Entity) -> bool {
    world
        .get::<RigidBody>(e)
        .is_some_and(|b| b.kind == BodyKind::Dynamic)
}

/// The nearest of `grabbables` that nobody holds whose centre is within `radius` of `at`
/// (the first in the list wins a tie).
pub fn nearest(world: &World, grabbables: &[(u64, Entity)], at: Vec3, radius: f32) -> Option<Entity> {
    let mut best: Option<(f32, Entity)> = None;
    for &(_, ge) in grabbables {
        if world.get::<Held>(ge).is_some() {
            continue;
        }
        let Some(gt) = world.get::<Transform>(ge) else {
            continue;
        };
        let d = length(sub(gt.translation, at));
        if d <= radius && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, ge));
        }
    }
    best.map(|(_, e)| e)
}

/// The pose an object keeps relative to a hand at `hand` when grabbed: none for a snapping
/// [`Grabbable`], else where it is now. `None` without `Grabbable` or `Transform`.
pub fn grip_offset(world: &World, object: Entity, hand: &Transform) -> Option<(Vec3, Quat)> {
    let (Some(g), Some(gt)) = (world.get::<Grabbable>(object), world.get::<Transform>(object)) else {
        return None;
    };
    Some(if g.snap {
        (Vec3::default(), Quat::default())
    } else {
        relative(hand.translation, hand.rotation, gt.translation, gt.rotation)
    })
}

/// Hand `hand` (scene id) takes `object`: adds [`Held`] with `offset`, and the velocities a
/// dynamic body is carried with.
pub fn attach(world: &mut World, object: Entity, hand: u64, offset: (Vec3, Quat)) {
    world.entity_mut(object).insert(Held {
        hand: SceneRef(hand),
        offset_translation: offset.0,
        offset_rotation: offset.1,
    });
    ensure_velocities(world, object);
}

/// A dynamic body gets `Velocity` and `AngularVelocity` if it has none, so it can be carried.
pub fn ensure_velocities(world: &mut World, object: Entity) {
    if is_dynamic(world, object) {
        let mut ent = world.entity_mut(object);
        if !ent.contains::<Velocity>() {
            ent.insert(Velocity::default());
        }
        if !ent.contains::<AngularVelocity>() {
            ent.insert(AngularVelocity::default());
        }
    }
}

/// Where a hand at `hand` puts what it holds with `held`'s offset.
pub fn target_pose(hand: &Transform, held: &Held) -> (Vec3, Quat) {
    compose(hand, held.offset_translation, held.offset_rotation)
}

/// Moves `object` towards (`pos`, `rot`) for this tick: a dynamic body by velocity (at most
/// `max_speed` m/s when given), anything else by setting its `Transform`. Returns the speed
/// the body was asked for before the limit (0 for a non-dynamic object).
pub fn move_to(
    world: &mut World,
    object: Entity,
    pos: Vec3,
    rot: Quat,
    dt: f32,
    max_speed: Option<f32>,
) -> f32 {
    if is_dynamic(world, object) {
        let cur = world.get::<Transform>(object).copied().unwrap_or_default();
        let mut lin = scale(sub(pos, cur.translation), 1.0 / dt);
        let wanted = length(lin);
        if let Some(max) = max_speed
            && wanted > max
        {
            lin = scale(lin, max / wanted);
        }
        let ang = angular_velocity(cur.rotation, rot, dt);
        if let Some(mut v) = world.get_mut::<Velocity>(object) {
            (v.x, v.y, v.z) = (lin.x, lin.y, lin.z);
        }
        if let Some(mut w) = world.get_mut::<AngularVelocity>(object) {
            (w.x, w.y, w.z) = (ang.x, ang.y, ang.z);
        }
        wanted
    } else {
        if let Some(mut t) = world.get_mut::<Transform>(object) {
            t.translation = pos;
            t.rotation = rot;
        }
        0.0
    }
}

/// Puts `object` at (`pos`, `rot`) by its `Transform`, whatever its body: a paused world's
/// object held by a live hand (decision 0357). Its velocities are left as they are, so the
/// world goes on from them when it runs again; physics moves its body to the new place then.
pub fn place(world: &mut World, object: Entity, pos: Vec3, rot: Quat) {
    if let Some(mut t) = world.get_mut::<Transform>(object) {
        t.translation = pos;
        t.rotation = rot;
    }
}

/// Lets go of `object` and gives it `linear` and `angular` velocity (only the velocity
/// components it already has: a non-dynamic object just stays).
pub fn throw(world: &mut World, object: Entity, linear: Vec3, angular: Vec3) {
    world.entity_mut(object).remove::<Held>();
    if let Some(mut v) = world.get_mut::<Velocity>(object) {
        (v.x, v.y, v.z) = (linear.x, linear.y, linear.z);
    }
    if let Some(mut w) = world.get_mut::<AngularVelocity>(object) {
        (w.x, w.y, w.z) = (angular.x, angular.y, angular.z);
    }
}
