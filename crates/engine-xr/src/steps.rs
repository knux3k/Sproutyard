//! Scripted steps for a tracked [`engine_hands::Hand`] (decision 0518): a world point for the
//! hand becomes the tracked pose of the grip it follows, in its rig's play space, so a test
//! moves a tracked hand the way a headset would.

use crate::math::{conj, rotate, sub};
use crate::pose::{self, Pose};
use crate::{XrRig, XrTracked};
use bevy_ecs::prelude::*;
use engine_core::scene::SceneId;
use engine_core::spatial::{Transform, Vec3};
use engine_input::InputEvent;

/// The pose events that put entity `follow` (an [`XrTracked`] grip) at each world point,
/// facing the world's -Z. The rig must not move meanwhile (no locomotion in the script).
pub fn tracked_events(
    world: &mut World,
    follow: u64,
    aims: &[(u64, [f32; 3])],
) -> Result<Vec<InputEvent>, String> {
    let poses: Vec<(u64, [f32; 3], f32)> = aims.iter().map(|&(t, p)| (t, p, 0.0)).collect();
    tracked_pose_events(world, follow, &poses)
}

/// As [`tracked_events`], with each pose also turned `roll` radians about the world's x axis
/// (decision 0609: a scripted wring).
pub fn tracked_pose_events(
    world: &mut World,
    follow: u64,
    aims: &[(u64, [f32; 3], f32)],
) -> Result<Vec<InputEvent>, String> {
    let mut q = world.query::<(&SceneId, &XrTracked)>();
    let tracked = q
        .iter(world)
        .find(|(s, _)| s.0 == follow)
        .map(|(_, t)| *t)
        .ok_or_else(|| format!("entity {follow} has no XrTracked"))?;
    let mut r = world.query::<(&SceneId, &XrRig, Option<&Transform>)>();
    let (rig, rig_t) = r
        .iter(world)
        .find(|(s, _, _)| s.0 == tracked.rig.0)
        .map(|(_, rig, t)| (*rig, t.copied().unwrap_or_default()))
        .ok_or_else(|| format!("rig {} of entity {follow} has no XrRig", tracked.rig.0))?;
    let inv = conj(rig_t.rotation);
    let mut out = Vec::new();
    for &(tick, p, roll) in aims {
        let local = rotate(inv, sub(Vec3::new(p[0], p[1], p[2]), rig_t.translation));
        // No roll keeps the rotation bit for bit as before (the headset hashes of INP-6).
        let rotation = if roll == 0.0 {
            inv
        } else {
            engine_hands::math::qmul(inv, engine_hands::math::about_x(roll))
        };
        let pose = Pose {
            position: Vec3::new(local.x, local.y - rig.height_offset, local.z),
            rotation,
            tracked: true,
        };
        out.extend(pose::events(tick, tracked.source, &pose));
    }
    Ok(out)
}
