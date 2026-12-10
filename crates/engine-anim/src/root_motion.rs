//! Root motion (decision 0455, package ANI-3).
//!
//! A clip that walks forward moves its root bone (usually the hips) away from the model's
//! origin. With [`RootMotion`] that movement moves the entity instead: each tick the bone's
//! horizontal travel over the step (x and z in model space) is taken from the clips, and the
//! bone is held over its rest spot in the pose, so the mesh stays on the entity while the
//! entity walks. Height (a crouch, a hop) stays in the pose.
//!
//! The travel of one step is measured per clip from the clip's keys, not from the last pose:
//! `T(to) - T(from)` plus one whole clip's travel `T(end) - T(start)` per wrap, so a looping
//! walk keeps going across the wrap instead of jumping back. Clips are mixed by the weights
//! the pose uses; overlays do not move the entity. Plain `+ - * /`, like `sample.rs`.
//!
//! The entity moves in one of two ways ([`RootMotionMode`]): its placement (`Transform`, its
//! `Position` when it has one, or its `ChildOf` placement when it is a child), or a
//! `MoveIntent` velocity that a character controller reads on the next tick (its own, else
//! its parent's, as for a model under a capsule).

use crate::events::ClipStep;
use crate::sample::{LocalPose, sample_channel};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_assets::rig::{Clip, Property, Rig, mul, trs};
use engine_core::builtin::{MoveIntent, Position};
use engine_core::hierarchy::ChildOf;
use engine_core::scene::SceneId;
use engine_core::spatial::{Transform, Vec3};
use engine_core::vmath::{qconj, qnorm, qrot};

/// How [`RootMotion`] moves the entity.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RootMotionMode {
    /// Moves the entity's placement: `Transform` (and `Position` when present), or the
    /// `ChildOf` placement of a child. Not for bodies that physics moves.
    #[default]
    Transform,
    /// Writes the travel per second into `MoveIntent.velocity` (the entity's, else its
    /// parent's), for a character controller to carry out next tick.
    MoveIntent,
}

/// The root bone's horizontal travel in this entity's clips moves the entity; the mesh stays
/// in place over it. A model without it animates as before.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
pub struct RootMotion {
    /// The bone whose travel moves the entity (usually the hips or a root bone).
    pub bone: String,
    pub mode: RootMotionMode,
}

/// The clip's translation of node `node` at `t`, or `None` when the clip does not move it.
fn translation_at(clip: &Clip, node: usize, t: f32) -> Option<[f32; 3]> {
    let ch = clip
        .channels
        .iter()
        .find(|c| c.node == node && c.property == Property::Translation)?;
    let mut out = [0.0f32; 3];
    sample_channel(ch, t, &mut out);
    Some(out)
}

/// Travel of `node` in its parent's space over the steps, mixed by weight out of `total`.
pub fn local_travel(node: usize, steps: &[ClipStep], total: f32) -> [f32; 3] {
    let mut sum = [0.0f32; 3];
    if total <= 0.0 {
        return sum;
    }
    for s in steps {
        let Some(to) = translation_at(s.clip, node, s.to) else {
            continue;
        };
        // The clip has the channel, so these exist too.
        let from = translation_at(s.clip, node, s.from).unwrap_or(to);
        let mut d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        if s.wraps != 0 {
            let end = translation_at(s.clip, node, s.clip.duration).unwrap_or(to);
            let start = translation_at(s.clip, node, 0.0).unwrap_or(to);
            let n = s.wraps as f32;
            for k in 0..3 {
                d[k] += n * (end[k] - start[k]);
            }
        }
        let w = s.weight / total;
        for k in 0..3 {
            sum[k] += d[k] * w;
        }
    }
    sum
}

/// Model-space matrix of `node`'s parent from per-node local transforms `at` (identity for a
/// scene root).
fn parent_matrix(rig: &Rig, node: usize, at: impl Fn(usize) -> [f32; 16]) -> [f32; 16] {
    let mut chain = Vec::new();
    let mut p = rig.nodes.get(node).and_then(|n| n.parent);
    while let Some(i) = p {
        if chain.len() > rig.nodes.len() {
            break;
        }
        chain.push(i);
        p = rig.nodes[i].parent;
    }
    let mut m = trs([0.0; 3], [0.0, 0.0, 0.0, 1.0], [1.0; 3]);
    for &i in chain.iter().rev() {
        m = mul(&m, &at(i));
    }
    m
}

/// `m`'s linear part (column-major) times `v`.
fn linear(m: &[f32; 16], v: [f32; 3]) -> [f32; 3] {
    [
        m[0] * v[0] + m[4] * v[1] + m[8] * v[2],
        m[1] * v[0] + m[5] * v[1] + m[9] * v[2],
        m[2] * v[0] + m[6] * v[1] + m[10] * v[2],
    ]
}

/// Solves `linear(m) * x = v` (Cramer's rule); `None` when the matrix is singular.
fn solve(m: &[f32; 16], v: [f32; 3]) -> Option<[f32; 3]> {
    let c0 = [m[0], m[1], m[2]];
    let c1 = [m[4], m[5], m[6]];
    let c2 = [m[8], m[9], m[10]];
    let det3 = |a: [f32; 3], b: [f32; 3], c: [f32; 3]| {
        a[0] * (b[1] * c[2] - b[2] * c[1]) - b[0] * (a[1] * c[2] - a[2] * c[1])
            + c[0] * (a[1] * b[2] - a[2] * b[1])
    };
    let det = det3(c0, c1, c2);
    if det.abs() < 1e-12 {
        return None;
    }
    Some([
        det3(v, c1, c2) / det,
        det3(c0, v, c2) / det,
        det3(c0, c1, v) / det,
    ])
}

/// Turns the bone's travel into model space (horizontal part only) and holds the bone over
/// its rest spot in `local`. Returns the model-space travel `[x, 0, z]`.
pub fn take(rig: &Rig, node: usize, steps: &[ClipStep], total: f32, local: &mut LocalPose) -> [f32; 3] {
    if node >= local.translation.len() {
        return [0.0; 3];
    }
    let parent = parent_matrix(rig, node, |i| {
        trs(local.translation[i], local.rotation[i], local.scale[i])
    });
    let travel = linear(&parent, local_travel(node, steps, total));
    // Where the bone is now and where it rests, in model space.
    let at = |m: &[f32; 16], t: [f32; 3]| {
        let l = linear(m, t);
        [l[0] + m[12], l[1] + m[13], l[2] + m[14]]
    };
    let now = at(&parent, local.translation[node]);
    let rest_parent = parent_matrix(rig, node, |i| {
        let n = &rig.nodes[i];
        trs(n.translation, n.rotation, n.scale)
    });
    let rest = at(&rest_parent, rig.nodes[node].translation);
    let back = [rest[0] - now[0], 0.0, rest[2] - now[2]];
    if let Some(x) = solve(&parent, back) {
        let t = &mut local.translation[node];
        for k in 0..3 {
            t[k] += x[k];
        }
    }
    [travel[0], 0.0, travel[2]]
}

fn v3(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

fn find(world: &mut World, id: u64) -> Option<Entity> {
    let mut q = world.query::<(Entity, &SceneId)>();
    q.iter(world).find(|(_, s)| s.0 == id).map(|(e, _)| e)
}

/// Moves `entity` by model-space `travel` over a step of `dt` seconds, as `mode` says.
pub fn apply(world: &mut World, entity: Entity, mode: RootMotionMode, travel: [f32; 3], dt: f32) {
    let tr = world.get::<Transform>(entity).copied().unwrap_or_default();
    let r = tr.rotation;
    let q = qnorm([r.x, r.y, r.z, r.w]);
    let s = v3(tr.scale);
    let d = qrot(q, [travel[0] * s[0], travel[1] * s[1], travel[2] * s[2]]);
    match mode {
        RootMotionMode::MoveIntent => {
            if dt <= 0.0 {
                return;
            }
            let parent = world.get::<ChildOf>(entity).map(|c| c.parent.0);
            let target = if world.get::<MoveIntent>(entity).is_some() {
                entity
            } else {
                match parent.and_then(|id| find(world, id)) {
                    Some(p) if world.get::<MoveIntent>(p).is_some() => p,
                    _ => entity,
                }
            };
            let velocity = Vec3::new(d[0] / dt, d[1] / dt, d[2] / dt);
            let mut e = world.entity_mut(target);
            match e.get_mut::<MoveIntent>() {
                Some(mut m) => {
                    if m.velocity != velocity {
                        m.velocity = velocity;
                    }
                }
                None => {
                    e.insert(MoveIntent {
                        velocity,
                        jump: false,
                    });
                }
            }
        }
        RootMotionMode::Transform => {
            if d == [0.0; 3] {
                return;
            }
            // A child: move its placement under the parent, in the parent's frame.
            if let Some(c) = world.get::<ChildOf>(entity).copied() {
                let Some(p) = find(world, c.parent.0) else {
                    return;
                };
                let pt = world.get::<Transform>(p).copied().unwrap_or_default();
                let pr = pt.rotation;
                let l = qrot(qconj(qnorm([pr.x, pr.y, pr.z, pr.w])), d);
                let div = |a: f32, b: f32| if b.abs() > 1e-12 { a / b } else { 0.0 };
                let mut c = c;
                c.translation.x += div(l[0], pt.scale.x);
                c.translation.y += div(l[1], pt.scale.y);
                c.translation.z += div(l[2], pt.scale.z);
                world.entity_mut(entity).insert(c);
            }
            if let Some(mut t) = world.get_mut::<Transform>(entity) {
                t.translation.x += d[0];
                t.translation.y += d[1];
                t.translation.z += d[2];
            }
            if let Some(mut p) = world.get_mut::<Position>(entity) {
                p.x += d[0];
                p.y += d[1];
                p.z += d[2];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_assets::rig::{Channel, Interpolation, RigNode};

    /// A root with a hips child, and one clip moving the hips 1.2 m along z per second.
    fn rig(parent_turn: [f32; 4]) -> Rig {
        let node = |name: &str, parent, translation, rotation| RigNode {
            name: name.into(),
            parent,
            translation,
            rotation,
            scale: [1.0; 3],
        };
        Rig {
            nodes: vec![
                node("root", None, [0.0; 3], parent_turn),
                node("hips", Some(0), [0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]),
            ],
            skins: Vec::new(),
            clips: vec![Clip {
                name: "stride".into(),
                duration: 1.0,
                channels: vec![Channel {
                    node: 1,
                    property: Property::Translation,
                    interpolation: Interpolation::Linear,
                    times: vec![0.0, 0.5, 1.0],
                    values: vec![0.0, 1.0, 0.0, 0.0, 0.9, 0.6, 0.0, 1.0, 1.2],
                    width: 3,
                }],
            }],
            morph_weights: vec![Vec::new(); 2],
        }
    }

    #[test]
    fn a_wrap_keeps_walking_and_the_hips_stay_over_their_rest_spot() {
        let r = rig([0.0, 0.0, 0.0, 1.0]);
        let clip = &r.clips[0];
        // From 0.9 s over the wrap to 0.1 s: 0.2 s of a 1.2 m/s walk.
        let steps = [ClipStep {
            clip,
            from: 0.9,
            to: 0.1,
            wraps: 1,
            forward: true,
            looping: true,
            weight: 1.0,
        }];
        let mut local = LocalPose::rest(&r);
        crate::sample::sample_clip(clip, 0.1, &mut local);
        let travel = take(&r, 1, &steps, 1.0, &mut local);
        assert!((travel[2] - 0.24).abs() < 1e-5, "{travel:?}");
        assert_eq!(travel[1], 0.0);
        // Height from the clip stays; z goes back to rest.
        assert!((local.translation[1][1] - 0.98).abs() < 1e-5);
        assert!(local.translation[1][2].abs() < 1e-6);
    }

    #[test]
    fn travel_follows_a_turned_parent_into_model_space() {
        // Root turned 90 degrees about y: the clip's +z becomes model +x.
        let h = core::f32::consts::FRAC_1_SQRT_2;
        let r = rig([0.0, h, 0.0, h]);
        let clip = &r.clips[0];
        let steps = [ClipStep {
            clip,
            from: 0.0,
            to: 0.5,
            wraps: 0,
            forward: true,
            looping: true,
            weight: 1.0,
        }];
        let mut local = LocalPose::rest(&r);
        crate::sample::sample_clip(clip, 0.5, &mut local);
        let travel = take(&r, 1, &steps, 1.0, &mut local);
        assert!(
            (travel[0] - 0.6).abs() < 1e-5 && travel[2].abs() < 1e-5,
            "{travel:?}"
        );
        let m = parent_matrix(&r, 1, |i| {
            trs(local.translation[i], local.rotation[i], local.scale[i])
        });
        let p = linear(&m, local.translation[1]);
        assert!(p[0].abs() < 1e-5 && p[2].abs() < 1e-5, "{p:?}");
    }

    #[test]
    fn backwards_over_a_wrap_walks_back() {
        let r = rig([0.0, 0.0, 0.0, 1.0]);
        let steps = [ClipStep {
            clip: &r.clips[0],
            from: 0.1,
            to: 0.9,
            wraps: -1,
            forward: false,
            looping: true,
            weight: 1.0,
        }];
        let d = local_travel(1, &steps, 1.0);
        assert!((d[2] + 0.24).abs() < 1e-5, "{d:?}");
    }
}
