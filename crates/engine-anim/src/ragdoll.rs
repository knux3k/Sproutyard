//! Ragdolls: a character handed from animation to physics and back (decision 0461).
//!
//! `ragdoll_build` (an operation) gives a humanoid one physics body per main bone (hips,
//! spine, chest, head, upper and lower arms and legs), joined by limited joints, and puts a
//! [`Ragdoll`] on the character naming them. Each tick, after the clips, overlays, IK and hand
//! poses:
//!
//! - `physics: false` (the default): the bodies follow the animated bones. They carry
//!   `KinematicHold`, so physics moves them like kinematic bodies: they push what they walk
//!   into and are hit by what hits them, but nothing moves them.
//! - `physics` turned on: the holds come off, the bodies keep the speed the animation gave
//!   them and fall; the pose takes its main bones from the bodies (`blend` is 1 at once,
//!   since the bodies start where the bones are).
//! - `physics` turned off: where the bodies lay is kept in [`RagdollState`], the holds go
//!   back on and `blend` falls from 1 to 0 over `blend_time` seconds, the pose moving from
//!   the kept one to the animation's.
//!
//! The character's own `Transform` does not move with the bodies: a game that wants the
//! character to get up where it fell moves it (the hips' place is in `anim_pose`).
//!
//! Determinism: the bodies come from physics (deterministic), the blend is `+ - * /` and
//! `sqrt`, in scene-id order.
//!
//! Ownership, for a C reader: [`apply`] borrows the world mutably for one entity, the rig
//! and the scratch [`Globals`] (owned by `write_poses`, one model-space matrix per node). It
//! reads part bodies' `Transform`s by value and writes them back by value; the only heap it
//! makes is the short list of kept poses when physics turns off.

use crate::ik::{Globals, Root, nlerp};
use crate::sample::LocalPose;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_assets::rig::Rig;
use engine_core::spatial::{KinematicHold, Quat, Transform, Vec3};
use engine_core::vmath::{qconj, qmul, qnorm, scale, sub};
use std::collections::BTreeMap;

/// One body of a [`Ragdoll`]: the bone it moves and the entity that carries the body.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct RagdollPart {
    /// Bone (node) name in the character's model.
    pub bone: String,
    /// Scene id of the entity with the body (its origin sits on the bone's origin, turned as
    /// the bone is).
    pub body: u64,
}

/// A character whose main bones can be handed to physics (falls, hits) and back. Made by
/// `ragdoll_build`; a model without it animates as before.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Ragdoll {
    /// On: physics moves the parts and the pose follows them. Off: the animation moves them.
    pub physics: bool,
    /// How much of the pose comes from the bodies, 0 to 1. Written by the engine: 1 as soon
    /// as `physics` turns on, then down to 0 over `blend_time` once it turns off.
    pub blend: f32,
    /// Seconds from lying where physics left it back to the animation; 0: at once.
    pub blend_time: f32,
    /// Parents before children; the first is the root (usually the hips).
    pub parts: Vec<RagdollPart>,
}

impl Default for Ragdoll {
    fn default() -> Self {
        Self {
            physics: false,
            blend: 0.0,
            blend_time: 0.5,
            parts: Vec::new(),
        }
    }
}

/// Where a part lay when physics let go of it (world space).
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct RagdollHeld {
    pub position: Vec3,
    pub rotation: Quat,
}

/// Written by the engine: the parts' poses when `physics` last turned off, one per part in
/// order, blended from while `blend` falls.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct RagdollState {
    pub held: Vec<RagdollHeld>,
}

/// Why a ragdoll is refused at load: the text and the field it is about.
pub fn problem(rig: &Rig, rd: &Ragdoll) -> Option<(String, String)> {
    if !(rd.blend_time.is_finite() && rd.blend_time >= 0.0) {
        return Some(("`blend_time` must be 0 or more".into(), "blend_time".into()));
    }
    if !(rd.blend.is_finite() && (0.0..=1.0).contains(&rd.blend)) {
        return Some(("`blend` must be 0 to 1".into(), "blend".into()));
    }
    let mut seen: Vec<usize> = Vec::with_capacity(rd.parts.len());
    for (k, p) in rd.parts.iter().enumerate() {
        let Some(i) = rig.node(&p.bone) else {
            return Some((format!("no bone `{}`", p.bone), format!("parts/{k}/bone")));
        };
        if seen.contains(&i) {
            return Some((
                format!("bone `{}` is listed twice", p.bone),
                format!("parts/{k}/bone"),
            ));
        }
        // Every part but the first hangs below an earlier one.
        if k > 0 && part_parent(rig, i, &seen).is_none() {
            return Some((
                format!("bone `{}` is not below an earlier part's bone", p.bone),
                format!("parts/{k}/bone"),
            ));
        }
        seen.push(i);
    }
    None
}

/// The nearest ancestor of node `i` among `parts` (node indices), as an index into `parts`.
pub fn part_parent(rig: &Rig, i: usize, parts: &[usize]) -> Option<usize> {
    let mut p = rig.nodes.get(i)?.parent;
    let mut guard = 0;
    while let Some(n) = p {
        if let Some(k) = parts.iter().position(|&x| x == n) {
            return Some(k);
        }
        p = rig.nodes.get(n)?.parent;
        guard += 1;
        if guard > rig.nodes.len() {
            return None;
        }
    }
    None
}

/// Scene id to entity for every entity, built once per pose pass when a ragdoll needs it.
pub(crate) fn scene_entities(world: &mut World) -> BTreeMap<u64, Entity> {
    let mut q = world.query::<(Entity, &engine_core::scene::SceneId)>();
    q.iter(world).map(|(e, id)| (id.0, e)).collect()
}

fn v(a: [f32; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

fn q4(q: Quat) -> [f32; 4] {
    [q.x, q.y, q.z, q.w]
}

/// One tick (or, without `dt`, the pose at load) of `entity`'s ragdoll. `g` holds the
/// animated pose; on return it holds the final one and `local` agrees with it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply(
    world: &mut World,
    entity: Entity,
    rig: &Rig,
    rd: &Ragdoll,
    g: &mut Globals,
    local: &mut LocalPose,
    dt: Option<f32>,
    ids: &BTreeMap<u64, Entity>,
) {
    // Parts whose bone and body exist, in order; a missing one is skipped (load refuses
    // bad bones, and a body entity removed by a game simply stops being followed).
    let parts: Vec<(usize, Entity)> = rd
        .parts
        .iter()
        .filter_map(|p| Some((rig.node(&p.bone)?, *ids.get(&p.body)?)))
        .filter(|(i, _)| g.has(*i))
        .collect();
    if parts.is_empty() {
        return;
    }
    let root = Root::of(world, entity);
    let mut next = rd.clone();
    let held_now = world.get::<KinematicHold>(parts[0].1).is_some();
    if let Some(dt) = dt {
        if next.physics && held_now {
            // Physics takes over from where the animation left the bodies.
            for &(_, e) in &parts {
                world.entity_mut(e).remove::<KinematicHold>();
            }
            next.blend = 1.0;
        } else if !next.physics && !held_now {
            // Keep where the bodies lie, then hold them to the pose again.
            let held: Vec<RagdollHeld> = parts
                .iter()
                .map(|&(_, e)| {
                    let t = world.get::<Transform>(e).copied().unwrap_or_default();
                    RagdollHeld {
                        position: t.translation,
                        rotation: t.rotation,
                    }
                })
                .collect();
            world.entity_mut(entity).insert(RagdollState { held });
            for &(_, e) in &parts {
                world.entity_mut(e).insert(KinematicHold {});
            }
            next.blend = 1.0;
        }
        if !next.physics && next.blend > 0.0 {
            next.blend = if next.blend_time > 0.0 {
                (next.blend - dt / next.blend_time).max(0.0)
            } else {
                0.0
            };
            // Land exactly on 0 instead of one rounding error above it.
            if next.blend < 1e-5 {
                next.blend = 0.0;
            }
        }
        if next != *rd {
            world.entity_mut(entity).insert(next.clone());
        }
    }
    let physics = next.physics && world.get::<KinematicHold>(parts[0].1).is_none();
    // Where each part's bone should be, in world space: the bodies while physics has them,
    // else where they were kept.
    let from: Vec<([f32; 3], [f32; 4])> = if next.blend <= 0.0 {
        Vec::new()
    } else if physics {
        parts
            .iter()
            .map(|&(_, e)| {
                let t = world.get::<Transform>(e).copied().unwrap_or_default();
                (
                    [t.translation.x, t.translation.y, t.translation.z],
                    q4(t.rotation),
                )
            })
            .collect()
    } else {
        world
            .get::<RagdollState>(entity)
            .map(|s| {
                s.held
                    .iter()
                    .map(|h| ([h.position.x, h.position.y, h.position.z], q4(h.rotation)))
                    .collect()
            })
            .unwrap_or_default()
    };
    if from.len() == parts.len() {
        let w = next.blend;
        let inv = qconj(root.rot());
        for (k, &(i, _)) in parts.iter().enumerate() {
            let (p, q) = from[k];
            let want = nlerp(g.rot(i), qnorm(qmul(inv, q)), w);
            g.turn(local, i, qnorm(qmul(want, qconj(g.rot(i)))));
            if k == 0 {
                let at = g.pos(i);
                let to = root.to_model(p);
                g.shift(local, i, scale(sub(to, at), w));
            }
        }
    }
    // Held bodies follow the final pose (moved by physics at the next step).
    if dt.is_some() && !next.physics {
        let rq = root.rot();
        for &(i, e) in &parts {
            let p = root.to_world(g.pos(i));
            let q = qnorm(qmul(rq, g.rot(i)));
            let Some(mut t) = world.get::<Transform>(e).copied() else {
                continue;
            };
            t.translation = v(p);
            t.rotation = Quat {
                x: q[0],
                y: q[1],
                z: q[2],
                w: q[3],
            };
            if world.get::<Transform>(e) != Some(&t) {
                world.entity_mut(e).insert(t);
            }
        }
    }
}
