//! Springy bones: hair, tails, ears and antennae that lag, swing and sag (decision 0462).
//!
//! A [`SpringBones`] component lists chains of bones, root first. After the clips, overlays,
//! IK, hand poses and ragdoll, each bone's tip (the next bone of the chain, or the last
//! bone's child) is a point mass in world space pulled toward where the animation puts it:
//!
//! `v += ((animated tip - tip) * stiffness + gravity) * dt`, `v *= 1 - damping * dt`,
//! `tip += v * dt`, then the tip is put back at the bone's length from the bone's origin, the
//! bone turns to point at it and `v` becomes what the tip really moved. Bones are done root first, so each one starts from where
//! its parent went.
//!
//! The tips and their speeds are state, in [`SpringBonesState`] (saved and hashed). A tip
//! more than four bone lengths from its bone (a teleport) starts again from the animated
//! pose. Plain `+ - * /` and `sqrt` in scene-id order, so every machine swings the same.
//!
//! Ownership, for a C reader: [`apply`] borrows the scratch [`Globals`] and the caller's
//! [`LocalPose`] mutably for one entity, and owns the state it builds (two `Vec`s of points)
//! until it is stored back in the entity.

use crate::ik::{Globals, Root};
use crate::sample::LocalPose;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_assets::rig::Rig;
use engine_core::spatial::Vec3;
use engine_core::vmath::{add, arc, len, norm, qconj, qmul, qnorm, scale, sub};

/// One chain of a [`SpringBones`].
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct SpringChain {
    /// Bone (node) names, root first, each the child of the one before. The last bone needs
    /// a child node: its tip.
    pub bones: Vec<String>,
    /// Pull back toward the animated pose, per second squared (higher: stiffer). 0 or more.
    pub stiffness: f32,
    /// Share of the speed lost per second (0: swings for ever; 10: barely swings).
    pub damping: f32,
    /// Acceleration on the tips in world axes, m/s² (for example 0, -9.81, 0 to sag).
    pub gravity: Vec3,
}

impl Default for SpringChain {
    fn default() -> Self {
        Self {
            bones: Vec::new(),
            stiffness: 80.0,
            damping: 6.0,
            gravity: Vec3::new(0.0, -9.81, 0.0),
        }
    }
}

/// Springy bones on an animated model. A model without it animates as before.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct SpringBones {
    pub chains: Vec<SpringChain>,
}

/// Written by the engine: each springy bone's tip and its speed (world space), chain by
/// chain, bone by bone.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct SpringBonesState {
    pub tips: Vec<Vec3>,
    pub speeds: Vec<Vec3>,
}

/// Most bones in one chain.
pub const MAX_CHAIN: usize = 32;

/// Why a chain is refused at load: the text and the field it is about.
pub fn problem(rig: &Rig, sb: &SpringBones) -> Option<(String, String)> {
    for (k, c) in sb.chains.iter().enumerate() {
        if c.bones.is_empty() || c.bones.len() > MAX_CHAIN {
            return Some((
                format!("needs 1 to {MAX_CHAIN} bones"),
                format!("chains/{k}/bones"),
            ));
        }
        let mut prev: Option<usize> = None;
        for b in &c.bones {
            let Some(i) = rig.node(b) else {
                return Some((format!("no bone `{b}`"), format!("chains/{k}/bones")));
            };
            if let Some(p) = prev
                && rig.nodes[i].parent != Some(p)
            {
                return Some((
                    format!("`{b}` is not the child of the bone before it"),
                    format!("chains/{k}/bones"),
                ));
            }
            prev = Some(i);
        }
        if let Some(last) = prev
            && tip_node(rig, last).is_none()
        {
            return Some((
                format!(
                    "the last bone `{}` has no child node to be its tip",
                    c.bones[c.bones.len() - 1]
                ),
                format!("chains/{k}/bones"),
            ));
        }
        let ok = |v: f32| v.is_finite() && v >= 0.0;
        if !ok(c.stiffness) || !ok(c.damping) {
            return Some((
                "`stiffness` and `damping` must be 0 or more".into(),
                format!("chains/{k}"),
            ));
        }
        if ![c.gravity.x, c.gravity.y, c.gravity.z]
            .iter()
            .all(|v| v.is_finite())
        {
            return Some(("`gravity` must be finite".into(), format!("chains/{k}/gravity")));
        }
    }
    None
}

/// The first child node of `i` (the tip of a chain's last bone).
fn tip_node(rig: &Rig, i: usize) -> Option<usize> {
    rig.nodes.iter().position(|n| n.parent == Some(i))
}

/// Bone and tip node of every springy bone, in state order. Chains with an unknown bone are
/// skipped (load refuses them).
fn bones(rig: &Rig, sb: &SpringBones) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::new();
    for (k, c) in sb.chains.iter().enumerate() {
        let idx: Option<Vec<usize>> = c.bones.iter().map(|b| rig.node(b)).collect();
        let Some(idx) = idx else { continue };
        for (j, &i) in idx.iter().enumerate() {
            let tip = match idx.get(j + 1) {
                Some(&t) => Some(t),
                None => tip_node(rig, i),
            };
            if let Some(t) = tip {
                out.push((k, i, t));
            }
        }
    }
    out
}

fn v3(a: [f32; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

fn a3(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// One tick (or, without `dt`, the pose at load) of `entity`'s springy bones: `g` holds the
/// pose so far and on return the sprung one; `local` agrees with it.
pub(crate) fn apply(
    world: &mut World,
    entity: Entity,
    rig: &Rig,
    sb: &SpringBones,
    g: &mut Globals,
    local: &mut LocalPose,
    dt: Option<f32>,
) {
    let list = bones(rig, sb);
    if list.iter().any(|&(_, i, t)| !g.has(i) || !g.has(t)) {
        return;
    }
    let root = Root::of(world, entity);
    let old = world.get::<SpringBonesState>(entity).cloned().unwrap_or_default();
    let fresh = old.tips.len() != list.len() || old.speeds.len() != list.len();
    if fresh && dt.is_none() {
        // Nothing swung yet: the animated pose stands.
        return;
    }
    let mut state = SpringBonesState {
        tips: Vec::with_capacity(list.len()),
        speeds: Vec::with_capacity(list.len()),
    };
    let rq = root.rot();
    for (n, &(k, i, t)) in list.iter().enumerate() {
        let chain = &sb.chains[k];
        let head = root.to_world(g.pos(i));
        let want = root.to_world(g.pos(t));
        let length = len(sub(want, head));
        let (mut tip, mut speed) = if fresh {
            (want, [0.0; 3])
        } else {
            (a3(old.tips[n]), a3(old.speeds[n]))
        };
        if len(sub(tip, head)) > 4.0 * length + 1e-4 {
            tip = want;
            speed = [0.0; 3];
        }
        let before = tip;
        if let Some(dt) = dt {
            let pull = add(scale(sub(want, tip), chain.stiffness), a3(chain.gravity));
            speed = add(speed, scale(pull, dt));
            speed = scale(speed, (1.0 - chain.damping * dt).max(0.0));
            tip = add(tip, scale(speed, dt));
        }
        // Back at the bone's length; the bone turns to point at the tip.
        if let (Some(from), Some(to)) = (norm(sub(want, head)), norm(sub(tip, head))) {
            tip = add(head, scale(to, length));
            let turn_world = arc(from, to);
            // The same turn in model axes: conj(root) * turn * root.
            let turn = qnorm(qmul(qmul(qconj(rq), turn_world), rq));
            g.turn(local, i, turn);
        }
        // The speed is what the tip really moved, so the length rule takes out the part of
        // it along the bone.
        if let Some(dt) = dt.filter(|d| *d > 0.0) {
            speed = scale(sub(tip, before), 1.0 / dt);
        }
        state.tips.push(v3(tip));
        state.speeds.push(v3(speed));
    }
    if dt.is_some() && world.get::<SpringBonesState>(entity) != Some(&state) {
        world.entity_mut(entity).insert(state);
    }
}
