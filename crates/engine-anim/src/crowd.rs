//! Crowd bakes (decision 0465): a skinned model's clips sampled into a pose image for
//! [`engine_core::spatial::CrowdDraw`], and the hand-over from a drawn copy to a full
//! character with an [`Animator`](crate::Animator).
//!
//! The bake samples each clip with the same code an `Animator` playing that one clip uses
//! ([`sample::blend`]), so a copy and a full character at the same clip time differ only by
//! the step between baked frames, which the vertex stage blends across.

use crate::AnimLayer;
use crate::gait::AnimGait;
use crate::sample::{self, LocalPose};
use engine_assets::body::BodyRecord;
use engine_assets::body_walk::{WalkStep, node_places};
use engine_assets::crowd::{BakedClip, CrowdBake, MAX_ROWS, stances_around};
use engine_assets::rig::{Rig, mul};
use engine_core::spatial::{CrowdCopy, CrowdWalk};
use engine_core::vmath::norm;

/// Frames per second when the operation is not given one: smooth for walks and runs once the
/// vertex stage blends between frames, and small (a 30-joint, 2-second clip is 87 KB).
pub const DEFAULT_FPS: f32 = 30.0;
/// Highest sample rate accepted.
pub const MAX_FPS: f32 = 120.0;
/// Triangle share of the mid mesh when not given one.
pub const DEFAULT_MID_SHARE: f32 = 0.3;
/// Triangle share of the far mesh when not given one.
pub const DEFAULT_FAR_SHARE: f32 = 0.12;

/// What to bake.
#[derive(Debug, Clone, PartialEq)]
pub struct BakeSettings {
    /// Clip names in the order copies number them; empty bakes every clip in file order.
    pub clips: Vec<String>,
    /// Nodes that carry a rigid mesh (no skin), so their meshes follow the pose too.
    pub rigid_nodes: Vec<u32>,
    pub fps: f32,
    pub mid_share: f32,
    pub far_share: f32,
}

impl Default for BakeSettings {
    fn default() -> Self {
        Self {
            clips: Vec::new(),
            rigid_nodes: Vec::new(),
            fps: DEFAULT_FPS,
            mid_share: DEFAULT_MID_SHARE,
            far_share: DEFAULT_FAR_SHARE,
        }
    }
}

/// Bakes `rig` (loaded from `model`) into a pose image. Errors name what is wrong: no skin,
/// no clips, a clip the model lacks, a rate or share out of range, or an image too large.
pub fn bake(rig: &Rig, model: &str, settings: &BakeSettings) -> Result<CrowdBake, String> {
    if rig.skins.is_empty() {
        return Err(format!(
            "`{model}` has no skin: only skinned models are baked for crowds"
        ));
    }
    if !(settings.fps >= 1.0 && settings.fps <= MAX_FPS) {
        return Err(format!("fps {} is outside 1 to {MAX_FPS}", settings.fps));
    }
    let share_ok = |s: f32| s > 0.0 && s <= 1.0;
    if !share_ok(settings.mid_share)
        || !share_ok(settings.far_share)
        || settings.far_share > settings.mid_share
    {
        return Err(format!(
            "mesh shares mid {} and far {} must be in (0, 1] with far no larger than mid",
            settings.mid_share, settings.far_share
        ));
    }
    let names: Vec<&str> = if settings.clips.is_empty() {
        rig.clips.iter().map(|c| c.name.as_str()).collect()
    } else {
        settings.clips.iter().map(String::as_str).collect()
    };
    if names.is_empty() {
        return Err(format!("`{model}` has no animation clips"));
    }
    let mut clips = Vec::with_capacity(names.len());
    let mut skin_first = Vec::with_capacity(rig.skins.len());
    let mut joints = 0u32;
    for s in &rig.skins {
        skin_first.push(joints);
        joints += s.joints.len() as u32;
    }
    let mut first = 0u32;
    for name in &names {
        let clip = rig
            .clip(name)
            .ok_or_else(|| format!("`{model}` has no clip `{name}`; {}", crate::clip_names_fix(rig)))?;
        // Frames at 0, 1/fps, ... and one on the last key, so blending never reads past it.
        let steps = (clip.duration * settings.fps).ceil().max(0.0) as u32;
        let frames = steps + 1;
        clips.push(BakedClip {
            name: (*name).to_string(),
            first,
            frames,
            seconds: clip.duration,
        });
        first += frames;
    }
    if let Some(&n) = settings
        .rigid_nodes
        .iter()
        .find(|&&n| n as usize >= rig.nodes.len())
    {
        return Err(format!("`{model}` has no node {n}"));
    }
    let slots = joints as usize + settings.rigid_nodes.len();
    let rows = first as usize * slots;
    if rows > MAX_ROWS || joints == 0 {
        return Err(format!(
            "{first} frames of {slots} slots is {rows} rows, more than {MAX_ROWS}: bake fewer clips or a lower fps"
        ));
    }
    let mut poses = Vec::with_capacity(rows);
    for (c, name) in clips.iter().zip(&names) {
        let Some(clip) = rig.clip(name) else {
            continue; // checked above
        };
        for f in 0..c.frames {
            let t = (f as f32 / settings.fps).min(clip.duration);
            let local = sample::blend(rig, &[(clip, t, 1.0)]);
            let nodes = local.model_space(rig);
            for skin in &rig.skins {
                for (j, &node) in skin.joints.iter().enumerate() {
                    let n = nodes.get(node).copied().unwrap_or(engine_assets::rig::IDENTITY);
                    let ib = skin
                        .inverse_bind
                        .get(j)
                        .copied()
                        .unwrap_or(engine_assets::rig::IDENTITY);
                    poses.push(rows_of(&mul(&n, &ib)));
                }
            }
            for &node in &settings.rigid_nodes {
                let n = nodes
                    .get(node as usize)
                    .copied()
                    .unwrap_or(engine_assets::rig::IDENTITY);
                poses.push(rows_of(&n));
            }
        }
    }
    Ok(CrowdBake {
        model: model.to_string(),
        fps: settings.fps,
        joints,
        skin_first,
        nodes: settings.rigid_nodes.clone(),
        clips,
        mid_share: settings.mid_share,
        far_share: settings.far_share,
        poses,
        body: None,
    })
}

/// One shape channel as `anim_bake_body` is given it: a kind (`length`, `girth`, `size`,
/// `swell`, `turn`), the bones it acts on by name, its range, and for a `girth` on one cross
/// axis or a `turn`, the axis in the bone's own space; for a `swell`, its depth in model units.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChannelSpec {
    pub name: String,
    pub kind: String,
    pub bones: Vec<String>,
    pub min: f32,
    pub max: f32,
    pub axis: Option<[f32; 3]>,
    pub depth: Option<f32>,
}

/// Legs that step by themselves, for [`bake_body`] (decision 0838).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GaitSpec {
    /// The legs, hips, spine, forward and heaviness as a full character names them; its
    /// `stance` is that of copies without a body.
    pub gait: AnimGait,
    /// Per leg, the side its middle joint bends to in the model's axes; missing or `None`: as at
    /// rest, or where the leg is straight then, knees forward (back pair) and elbows back.
    pub bends: Vec<Option<[f32; 3]>>,
    /// Stances the short cycles for far cards are baked at; empty: `gait.stance`.
    pub stances: Vec<f32>,
}

/// Names of the baked cycles, with the Froude number each shows, before their `@stance`.
pub const CYCLES: [(&str, f32); 3] = [("gait.stand", 0.0), ("gait.walk", 0.25), ("gait.run", 2.5)];
/// Frames a baked cycle has (and one more that closes the loop).
const CYCLE_FRAMES: u32 = 24;

/// Bakes `model` for crowds as [`bake`] does, plus the body section (package ANI-13, decision
/// 0831) and, with `gait`, legs that step (decision 0838): the skeleton in parent-first order with each bone's own axis, the local pose image
/// and the shape channels. Errors name the channel or bone that is wrong.
pub fn bake_body(
    rig: &Rig,
    model: &str,
    settings: &BakeSettings,
    channels: &[ChannelSpec],
    gait: Option<&GaitSpec>,
) -> Result<CrowdBake, String> {
    use engine_assets::body::{BodyBake, BodyNode, MAX_NODES, ShapeChannel, ShapeKind};
    let mut out = bake(rig, model, settings)?;
    // The body nodes: every slot's node and every listed bone, with their ancestors.
    let mut wanted = vec![false; rig.nodes.len()];
    let mark = |mut n: usize, wanted: &mut Vec<bool>| {
        let mut guard = 0;
        loop {
            wanted[n] = true;
            match rig.nodes[n].parent {
                Some(p) if guard <= rig.nodes.len() => n = p,
                _ => break,
            }
            guard += 1;
        }
    };
    let mut slot_rig: Vec<usize> = Vec::with_capacity(out.slots() as usize);
    let mut slot_bind = Vec::with_capacity(out.slots() as usize);
    for skin in &rig.skins {
        for (j, &node) in skin.joints.iter().enumerate() {
            slot_rig.push(node);
            slot_bind.push(
                skin.inverse_bind
                    .get(j)
                    .copied()
                    .unwrap_or(engine_assets::rig::IDENTITY),
            );
        }
    }
    for &n in &settings.rigid_nodes {
        slot_rig.push(n as usize);
        slot_bind.push(engine_assets::rig::IDENTITY);
    }
    for &n in &slot_rig {
        mark(n, &mut wanted);
    }
    let mut listed: Vec<Vec<usize>> = Vec::with_capacity(channels.len());
    for c in channels {
        let mut nodes = Vec::with_capacity(c.bones.len());
        for b in &c.bones {
            let n = rig
                .node(b)
                .ok_or_else(|| format!("channel `{}`: `{model}` has no bone `{b}`", c.name))?;
            mark(n, &mut wanted);
            nodes.push(n);
        }
        listed.push(nodes);
    }
    if let Some(g) = gait {
        if let Some((why, field)) = crate::gait::problem(rig, &g.gait) {
            return Err(format!("gait `{field}`: {why}"));
        }
        for b in g
            .gait
            .legs
            .iter()
            .flat_map(|l| &l.bones)
            .chain([&g.gait.hips, &g.gait.spine])
        {
            if let Some(n) = rig.node(b) {
                mark(n, &mut wanted);
            }
        }
    }
    let order: Vec<usize> = rig.order().into_iter().filter(|&n| wanted[n]).collect();
    if order.len() > MAX_NODES {
        return Err(format!(
            "the skeleton has {} nodes in use, a body at most {MAX_NODES}",
            order.len()
        ));
    }
    let mut index = vec![u32::MAX; rig.nodes.len()];
    for (i, &n) in order.iter().enumerate() {
        index[n] = i as u32;
    }
    let unit = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        (l > 1e-6).then(|| v.map(|x| x / l))
    };
    let nodes: Vec<BodyNode> = order
        .iter()
        .map(|&n| {
            // The bone's own axis: towards its children at rest, else along its own offset.
            let mut sum = [0.0f32; 3];
            for (c, node) in rig.nodes.iter().enumerate() {
                if node.parent == Some(n) && wanted[c] {
                    (0..3).for_each(|k| sum[k] += node.translation[k]);
                }
            }
            let axis = unit(sum)
                .or_else(|| unit(rig.nodes[n].translation))
                .unwrap_or([0.0, 1.0, 0.0]);
            BodyNode {
                parent: rig.nodes[n].parent.map(|p| index[p]),
                axis,
            }
        })
        .collect();
    let mut shape = Vec::with_capacity(channels.len());
    for (c, list) in channels.iter().zip(&listed) {
        let kind = ShapeKind::from_name(&c.kind).ok_or_else(|| {
            format!(
                "channel `{}`: kind `{}` is not length, girth, size, swell or turn",
                c.name, c.kind
            )
        })?;
        let first = list
            .first()
            .map_or([0.0, 1.0, 0.0], |&n| nodes[index[n] as usize].axis);
        let axis = match (kind, c.axis) {
            (ShapeKind::Turn, None) => return Err(format!("channel `{}`: a turn needs an `axis`", c.name)),
            (ShapeKind::Turn, Some(a)) => {
                unit(a).ok_or_else(|| format!("channel `{}`: the axis is zero", c.name))?
            }
            // A one-axis girth: the part of the axis across the bone.
            (ShapeKind::Girth, Some(a)) => {
                let d = a[0] * first[0] + a[1] * first[1] + a[2] * first[2];
                unit([a[0] - d * first[0], a[1] - d * first[1], a[2] - d * first[2]]).ok_or_else(|| {
                    format!("channel `{}`: a girth axis must not lie along the bone", c.name)
                })?
            }
            _ => [0.0; 3],
        };
        shape.push(ShapeChannel {
            name: c.name.clone(),
            kind,
            min: c.min,
            max: c.max,
            axis,
            depth: c
                .depth
                .unwrap_or(if kind == ShapeKind::Swell { 0.01 } else { 0.0 }),
            nodes: list.iter().map(|&n| index[n]).collect(),
        });
    }
    let mut local = Vec::with_capacity(out.frames() as usize * nodes.len());
    let names: Vec<String> = out.clips.iter().map(|c| c.name.clone()).collect();
    for (c, name) in out.clips.iter().zip(&names) {
        let Some(clip) = rig.clip(name) else {
            continue; // checked by `bake`
        };
        for f in 0..c.frames {
            let t = (f as f32 / settings.fps).min(clip.duration);
            let pose = sample::blend(rig, &[(clip, t, 1.0)]);
            for &n in &order {
                let q = pose.rotation[n];
                let p = pose.translation[n];
                let sc = pose.scale[n];
                local.push([
                    q[0], q[1], q[2], q[3], p[0], p[1], p[2], sc[0], sc[1], sc[2], 0.0, 0.0,
                ]);
            }
        }
    }
    let mut body = BodyBake {
        nodes,
        slot_node: slot_rig.iter().map(|&n| index[n]).collect(),
        slot_bind,
        local,
        channels: shape,
        gait: None,
    };
    body.check(out.slots(), out.frames())?;
    if let Some(g) = gait {
        add_gait(rig, &mut out, &mut body, g, &index)?;
    }
    out.body = Some(body);
    Ok(out)
}

/// Puts `spec`'s legs into `body` and bakes their short cycles for far cards as clips of their
/// own. `index` gives each rig node's body node.
fn add_gait(
    rig: &Rig,
    out: &mut CrowdBake,
    body: &mut engine_assets::body::BodyBake,
    spec: &GaitSpec,
    index: &[u32],
) -> Result<(), String> {
    use engine_assets::body_walk::{BodyGait, BodyLeg, WalkStep, bake_frame, leg_measures};
    let g = &spec.gait;
    let node = |name: &str| rig.node(name).ok_or_else(|| format!("gait: no bone `{name}`"));
    let forward = norm([g.forward.x, 0.0, g.forward.z]).ok_or("gait: forward points straight up")?;
    let rest = LocalPose::rest(rig).model_space(rig);
    let back = g.legs.iter().map(|l| l.pair).max().unwrap_or(0);
    let pairs: std::collections::BTreeSet<u32> = g.legs.iter().map(|l| l.pair).collect();
    let spine = if g.spine.is_empty() {
        None
    } else {
        Some(node(&g.spine)?)
    };
    let mut legs = Vec::with_capacity(g.legs.len());
    for (i, l) in g.legs.iter().enumerate() {
        let [a, b, c] = l.bones.as_slice() else {
            return Err(format!("gait leg {i} needs three bones"));
        };
        let idx = [node(a)?, node(b)?, node(c)?];
        let m = idx.map(|n| rest[n]);
        let bend = match spec.bends.get(i).copied().flatten() {
            Some(b) => norm(b).ok_or_else(|| format!("gait leg {i}: its bend is zero"))?,
            None => crate::gait::rest_bend(m.map(|m| [m[12], m[13], m[14]]), forward, l.pair == back),
        };
        let scale = (m[2][0] * m[2][0] + m[2][1] * m[2][1] + m[2][2] * m[2][2]).sqrt();
        legs.push(BodyLeg {
            nodes: idx.map(|n| index[n]),
            // Pairs are counted as they are, whatever numbers name them.
            behind: pairs.iter().filter(|&&p| p > l.pair).count() as u32,
            other: l.side >= 0.0,
            on_spine: spine.is_some_and(|s| crate::ik::is_ancestor(rig, s, idx[0])),
            ankle: crate::gait::rest_ankle(rig, &idx),
            rest_scale: scale.max(1e-6),
            bend,
        });
    }
    let made = BodyGait {
        hips: index[node(&g.hips)?],
        spine: spine.map(|s| index[s]),
        forward,
        stance: g.stance,
        weight: g.weight,
        legs,
    };
    made.check(body).map_err(|m| format!("gait: {m}"))?;
    let own = [g.stance];
    let stances = if spec.stances.is_empty() {
        &own[..]
    } else {
        &spec.stances[..]
    };
    let [l_back, l_front, far] = leg_measures(body, &made, &engine_assets::body::BodyRecord::default(), None);
    for &stance in stances {
        if !(0.0..=1.0).contains(&stance) {
            return Err(format!("gait stance {stance} is outside 0 to 1"));
        }
        let legs = engine_core::gait::BodyLegs {
            back: l_back,
            front: l_front,
            far,
            stance,
            ..Default::default()
        };
        for (name, froude) in CYCLES {
            let c = engine_core::gait::cycle_at(froude, g.weight);
            let n = if froude > 0.0 { CYCLE_FRAMES } else { 0 };
            let first = out.frames();
            for f in 0..=n {
                out.poses.extend(bake_frame(
                    body,
                    &made,
                    &WalkStep {
                        cycle: f as f32 / n.max(1) as f32,
                        stride: legs.stride(&c, froude),
                        froude,
                        duty: c.duty,
                        shift: c.shift,
                        lift: c.lift,
                        crouch: c.crouch,
                        bob: c.bob,
                        stance,
                        ..WalkStep::default()
                    },
                ));
            }
            out.clips.push(BakedClip {
                name: format!("{name}@{stance}"),
                first,
                frames: n + 1,
                seconds: n as f32 / out.fps,
            });
        }
    }
    if out.poses.len() > MAX_ROWS {
        return Err(format!(
            "{} rows with the gait's cycles, more than {MAX_ROWS}: bake fewer clips or stances",
            out.poses.len()
        ));
    }
    body.check(out.slots(), out.frames())?;
    body.gait = Some(made);
    Ok(())
}

/// The first three rows of a column-major 4x4 matrix, as the vertex stage reads them.
pub fn rows_of(m: &[f32; 16]) -> [f32; 12] {
    [
        m[0], m[4], m[8], m[12], //
        m[1], m[5], m[9], m[13], //
        m[2], m[6], m[10], m[14],
    ]
}

/// `Animator` layers that carry on a copy as a full character at presentation time `seconds`:
/// its clip (and blend clip, when it has one) at the time the copy shows, at its speed, looping.
/// Spawn the character with these layers on the frame the copy leaves its list, and the pose
/// does not jump (the step is the bake's frame blend, measured in the package's proof).
pub fn swap_layers(bake: &CrowdBake, copy: &CrowdCopy, seconds: f64) -> Vec<AnimLayer> {
    let mut out = Vec::with_capacity(2);
    let blend = copy.blend.clamp(0.0, 1.0);
    let mut push = |clip: u32, weight: f32| {
        let Some(c) = bake.clips.get(clip as usize) else {
            return;
        };
        if weight <= 0.0 {
            return;
        }
        out.push(AnimLayer {
            clip: c.name.clone(),
            time: bake.clip_time(clip as usize, seconds, copy.phase, copy.speed),
            speed: copy.speed,
            looping: true,
            weight,
            target_weight: weight,
            fade: 0.0,
        });
    };
    push(copy.clip, 1.0 - blend);
    push(copy.blend_clip, blend);
    out
}

/// The body node of `bake` that is `rig`'s bone `name`, for [`copy_bone`]; `None` for a bake
/// without a body, or a bone that carries no mesh. `rig` is the baked model's. Ask once and keep it.
pub fn bone(rig: &Rig, bake: &CrowdBake, name: &str) -> Option<u32> {
    let n = rig.node(name)?;
    let joints = rig.skins.iter().flat_map(|s| &s.joints);
    let slot = joints
        .copied()
        .position(|j| j == n)
        .or_else(|| bake.node_slot(n).map(|s| s as usize))?;
    bake.body.as_ref()?.slot_node.get(slot).copied()
}

/// Where a drawn copy's bone is in the world (decision 0838), as a column-major matrix: the hand
/// that holds something, the head that looks. The same numbers the near copy is drawn from, legs
/// that step and arms that follow a clip included. `body` is the copy's entry of the body table
/// (`None` for body 0), `seconds` the presentation time the frame is drawn at, `bone` from
/// [`bone()`]. Poses the copy's whole skeleton each call, so ask for the copies that need it.
pub fn copy_bone(
    bake: &CrowdBake,
    copy: &CrowdCopy,
    body: Option<&engine_core::spatial::Body>,
    seconds: f64,
    bone: u32,
) -> Option<[f32; 16]> {
    let b = bake.body.as_ref()?;
    let stance = stance_of(bake, body);
    let (frames, k, record, step) = posed(bake, copy, body, stance, seconds);
    let places = node_places(b, frames, k, &record, step.as_ref());
    Some(mul(&copy.transform(), places.get(bone as usize)?))
}

/// The stance a copy with table entry `body` stands at.
pub(crate) fn stance_of(bake: &CrowdBake, body: Option<&engine_core::spatial::Body>) -> f32 {
    let legs = bake.body.as_ref().and_then(|b| b.gait.as_ref());
    match body {
        Some(b) => f32::from(b.stance) / 65535.0,
        None => legs.map_or(0.0, |g| g.stance),
    }
}

/// What poses a near copy: its two pairs of frames and their blends, its shape, its step.
pub(crate) fn posed(
    bake: &CrowdBake,
    copy: &CrowdCopy,
    body: Option<&engine_core::spatial::Body>,
    stance: f32,
    seconds: f64,
) -> ([u32; 4], [f32; 3], BodyRecord, Option<WalkStep>) {
    let record = body.map_or_else(BodyRecord::default, |b| BodyRecord {
        set: b.set,
        channels: b.channels,
        stance: b.stance,
        legs: b.legs,
    });
    let gait = bake.body.as_ref().and_then(|b| b.gait.as_ref());
    let mut clips = (copy.clip, copy.blend_clip, copy.blend.clamp(0.0, 1.0));
    if copy.blend <= 0.0
        && let Some(around) = bake
            .stance_bands()
            .get(copy.clip as usize)
            .and_then(|bands| stances_around(bands, stance))
    {
        clips = around;
    }
    let at = |clip: u32| {
        let t = bake.clip_time(clip as usize, seconds, copy.phase, copy.speed);
        bake.frames_at(clip as usize, t)
    };
    let (a0, a1, ka) = at(clips.0);
    let has_b = clips.2 > 0.0 && (clips.1 as usize) < bake.clips.len();
    let (b0, b1, kb) = if has_b { at(clips.1) } else { (a0, a1, 0.0) };
    let blend = if has_b { clips.2 } else { 0.0 };
    let step = gait.zip(copy.walk.as_ref()).map(|(g, w)| WalkStep {
        plan: engine_assets::body_walk::plan_of(g, &record, stance),
        ..walk_step(copy, w, g.weight, stance)
    });
    ([a0, a1, b0, b1], [ka, kb, blend], record, step)
}

/// How a copy that walks steps, as the renderer tells its shaping pass.
fn walk_step(copy: &CrowdCopy, w: &CrowdWalk, weight: f32, stance: f32) -> WalkStep {
    let c = engine_core::gait::cycle_at(w.froude, weight);
    WalkStep {
        cycle: w.cycle,
        stride: w.stride,
        spin: w.spin,
        froude: w.froude,
        duty: c.duty,
        shift: c.shift,
        lift: c.lift,
        crouch: c.crouch,
        bob: c.bob,
        arms: w.arms,
        stance,
        slope: copy.slope(w.ground),
        plan: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_assets::rig::{Channel, Clip, Interpolation, Property, RigNode, Skin};

    /// Two bones: a root and a child that swings about Z over one second.
    fn arm() -> Rig {
        let node = |name: &str, parent| RigNode {
            name: name.into(),
            parent,
            translation: [0.0, if parent.is_some() { 1.0 } else { 0.0 }, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
        };
        let s = std::f32::consts::FRAC_1_SQRT_2;
        Rig {
            nodes: vec![node("root", None), node("arm", Some(0))],
            skins: vec![Skin {
                name: "skin".into(),
                joints: vec![0, 1],
                inverse_bind: vec![engine_assets::rig::IDENTITY; 2],
            }],
            clips: vec![Clip {
                name: "swing".into(),
                duration: 1.0,
                channels: vec![Channel {
                    node: 1,
                    property: Property::Rotation,
                    interpolation: Interpolation::Linear,
                    times: vec![0.0, 1.0],
                    values: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, s, s],
                    width: 4,
                }],
            }],
            morph_weights: vec![Vec::new(); 2],
        }
    }

    #[test]
    fn a_bake_holds_every_frame_of_every_skin_joint() {
        let b = bake(&arm(), "arm.glb", &BakeSettings::default()).unwrap();
        assert_eq!(b.joints, 2);
        assert_eq!(b.clips[0].frames, 31);
        assert_eq!(b.poses.len(), 62);
        let with_node = BakeSettings {
            rigid_nodes: vec![1],
            ..Default::default()
        };
        let b2 = bake(&arm(), "arm.glb", &with_node).unwrap();
        // The rigid slot holds the node's own matrix: equal to the joint's (inverse bind is 1).
        assert_eq!(b2.slots(), 3);
        assert_eq!(b2.poses[3 * 30 + 2], b.poses[2 * 30 + 1]);
        // Frame 0: the arm joint is its rest matrix (translation y = 1 in the last column).
        assert_eq!(b.poses[1][7], 1.0);
        // Last frame: turned 90 degrees about Z, so its x axis points along +y.
        let last = b.poses[61];
        assert!((last[4] - 1.0).abs() < 1e-5, "{last:?}");
    }

    #[test]
    fn blending_baked_frames_follows_the_sampled_clip() {
        let rig = arm();
        let b = bake(&rig, "arm.glb", &BakeSettings::default()).unwrap();
        let mut worst = 0.0f32;
        for i in 0..200 {
            let t = i as f32 / 200.0;
            let exact = sample::blend(&rig, &[(&rig.clips[0], t, 1.0)]).model_space(&rig);
            let want = rows_of(&exact[1]);
            let got = b.slot_at(0, t, 1);
            // The tip of the arm (one metre along its y axis) from both.
            let tip = |r: &[f32; 12]| [r[1] + r[3], r[5] + r[7], r[9] + r[11]];
            let (a, c) = (tip(&want), tip(&got));
            let d = ((a[0] - c[0]).powi(2) + (a[1] - c[1]).powi(2) + (a[2] - c[2]).powi(2)).sqrt();
            worst = worst.max(d);
        }
        // A 90-degree swing in a second, baked at 30 fps: the chord error is under a millimetre.
        assert!(worst < 1e-3, "worst {worst}");
    }

    #[test]
    fn swap_layers_continue_the_copy_where_it_is() {
        let b = bake(&arm(), "arm.glb", &BakeSettings::default()).unwrap();
        let copy = CrowdCopy {
            phase: 0.25,
            speed: 2.0,
            ..CrowdCopy::default()
        };
        let layers = swap_layers(&b, &copy, 1.1);
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].clip, "swing");
        // (1.1 s * 2 / 1 s + 0.25) mod 1 = 0.45 of the clip.
        assert!((layers[0].time - 0.45).abs() < 1e-5, "{}", layers[0].time);
        assert_eq!(layers[0].speed, 2.0);
    }

    #[test]
    fn bad_settings_and_models_are_errors() {
        let rig = arm();
        let wrong = |s: BakeSettings| bake(&rig, "arm.glb", &s).unwrap_err();
        assert!(
            wrong(BakeSettings {
                fps: 0.0,
                ..Default::default()
            })
            .contains("fps")
        );
        assert!(
            wrong(BakeSettings {
                far_share: 0.9,
                ..Default::default()
            })
            .contains("shares")
        );
        assert!(
            wrong(BakeSettings {
                clips: vec!["fly".into()],
                ..Default::default()
            })
            .contains("no clip `fly`")
        );
        let bare = Rig {
            skins: Vec::new(),
            ..arm()
        };
        assert!(
            bake(&bare, "a.glb", &BakeSettings::default())
                .unwrap_err()
                .contains("no skin")
        );
    }

    #[test]
    fn a_body_bake_at_its_own_shape_poses_as_the_crowd_bake() {
        let rig = arm();
        let spec = ChannelSpec {
            name: "reach".into(),
            kind: "length".into(),
            bones: vec!["arm".into()],
            min: 0.5,
            max: 2.0,
            ..Default::default()
        };
        let b = bake_body(&rig, "arm.glb", &BakeSettings::default(), &[spec], None).unwrap();
        let body = b.body.as_ref().unwrap();
        for f in [0u32, 12, 30] {
            let p = engine_assets::body::pose(body, [f; 4], [0.0; 3], &Default::default());
            for (s, (m, _)) in p.iter().enumerate() {
                let want = b.poses[(f * b.slots()) as usize + s];
                let got = rows_of(m);
                for (x, y) in got.iter().zip(want.iter()) {
                    assert!((x - y).abs() < 1e-5, "frame {f} slot {s}: {got:?} {want:?}");
                }
            }
        }
        let back = CrowdBake::from_bytes(&b.to_bytes()).unwrap();
        assert_eq!(back, b);
        let bad = ChannelSpec {
            bones: vec!["tail".into()],
            ..Default::default()
        };
        assert!(
            bake_body(&rig, "arm.glb", &BakeSettings::default(), &[bad], None)
                .unwrap_err()
                .contains("no bone `tail`")
        );
    }

    use engine_assets::body::{BodyRecord, pose};
    use engine_assets::body_walk::{WalkStep, walk_pose};
    use engine_core::gait::{GaitClock, cycle_at};

    /// The four-legged test body of the stepping tests, skinned, with a standing clip and a
    /// length channel on its back and its front legs, baked with its legs.
    fn walker() -> CrowdBake {
        let (mut rig, gait) = crate::gait::tests::body(0.6);
        let n = rig.nodes.len();
        rig.skins = vec![Skin {
            name: "skin".into(),
            joints: (0..n).collect(),
            inverse_bind: vec![engine_assets::rig::IDENTITY; n],
        }];
        rig.clips = vec![Clip {
            name: "still".into(),
            duration: 0.0,
            channels: Vec::new(),
        }];
        let of = |prefix: &str| -> Vec<String> {
            rig.nodes
                .iter()
                .filter(|n| {
                    n.name.starts_with(&format!("{prefix}_up"))
                        || n.name.starts_with(&format!("{prefix}_low"))
                })
                .map(|n| n.name.clone())
                .collect()
        };
        let long = |name: &str, bones| ChannelSpec {
            name: name.into(),
            kind: "length".into(),
            bones,
            min: 0.25,
            max: 4.0,
            ..Default::default()
        };
        let spec = GaitSpec {
            gait,
            ..Default::default()
        };
        let channels = [long("back", of("leg")), long("front", of("arm"))];
        bake_body(&rig, "a.glb", &BakeSettings::default(), &channels, Some(&spec)).unwrap()
    }

    /// Worst numbers of one run: metres a foot on the ground moved in a tick at a steady pace and
    /// at any time, metres it was off the ground, and how far a knee went to its wrong side.
    #[derive(Debug, Default)]
    struct Worst {
        steady: f32,
        any: f32,
        off: f32,
        knee: f32,
    }

    /// Stands, walks, runs, turns a quarter circle and stops on a slope, as a game moves a copy.
    fn walk_about(bake: &CrowdBake, record: &BodyRecord, slope: f32) -> Worst {
        let body = bake.body.as_ref().unwrap();
        let gait = body.gait.as_ref().unwrap();
        let stance = f32::from(record.stance) / 65535.0;
        let legs = crate::crowd_legs::measure(body, record, stance);
        let plan = engine_assets::body_walk::plan_of(gait, record, stance);
        let back = legs.back;
        let dt = 1.0 / 60.0;
        let mut clock = GaitClock::default();
        let mut pos = [0.0f32; 3];
        let mut yaw = 0.0f32;
        let mut last: Vec<Option<[f32; 3]>> = vec![None; gait.legs.len()];
        let mut worst = Worst::default();
        // Ground rising along the world's Z.
        let (walk, run) = ((0.2 * 9.81 * back).sqrt(), (1.0 * 9.81 * back).sqrt());
        for tick in 0..600 {
            let t = tick as f32 * dt;
            let ramp = |a: f32, b: f32, from: f32| a + (b - a) * (t - from).clamp(0.0, 1.0);
            let speed = match t {
                t if t < 1.0 => 0.0,
                t if t < 3.0 => ramp(0.0, walk, 1.0),
                t if t < 8.0 => ramp(walk, run, 3.0),
                _ => ramp(run, 0.0, 8.0),
            };
            if (6.0..7.5).contains(&t) {
                yaw += dt;
            }
            let (sin, cos) = yaw.sin_cos();
            pos[0] += sin * speed * dt;
            pos[2] += cos * speed * dt;
            clock.advance(
                &legs,
                gait.weight,
                1.0,
                speed * dt,
                (speed > 0.0).then_some(yaw),
                dt,
            );
            let w = clock.walk(&legs, gait.weight, 1.0, 0.0);
            // The slope in the model's axes.
            let s = WalkStep {
                slope: [-sin * slope, cos * slope],
                plan,
                ..walk_step(&CrowdCopy::default(), &w, gait.weight, stance)
            };
            let m = walk_pose(body, gait, [0; 4], [0.0; 3], record, &s);
            let steady = (2.8..3.0).contains(&t) || (5.2..6.0).contains(&t) || (7.3..7.5).contains(&t);
            for (k, leg) in gait.legs.iter().enumerate() {
                let carry = if leg.behind == 0 {
                    1.0
                } else {
                    engine_core::gait::front_carry(stance)
                };
                let own = plan.map(|p| p.legs[k]);
                if carry <= 0.02 || own.is_some_and(|l| !l.carries) {
                    continue;
                }
                let mut at = leg.nodes.map(|n| {
                    let slot = body.slot_node.iter().position(|&x| x == n).unwrap();
                    let m = &m[slot].0;
                    [m[12], m[13], m[14]]
                });
                let peg = own.filter(|l| l.length < 1.0);
                if let Some(l) = peg {
                    use engine_core::vmath::{add, len, scale, sub};
                    let low = sub(at[2], at[1]);
                    let share =
                        engine_assets::body_walk::peg_share(len(sub(at[1], at[0])), len(low), l.length);
                    at[2] = add(at[1], scale(low, share));
                }
                let u = norm(engine_core::vmath::sub(at[2], at[0])).unwrap();
                let v = engine_core::vmath::sub(at[1], at[0]);
                let d = engine_core::vmath::dot(v, u);
                let side: f32 = (0..3).map(|i| (v[i] - u[i] * d) * leg.bend[i]).sum();
                worst.knee = worst.knee.max(-side);
                let f = at[2];
                let world = [
                    pos[0] + f[0] * cos + f[2] * sin,
                    f[1] + pos[2] * slope,
                    pos[2] - f[0] * sin + f[2] * cos,
                ];
                let (duty, phase) = engine_assets::body_walk::Plan::step(
                    plan.as_ref(),
                    k,
                    leg.other,
                    leg.behind,
                    w.cycle,
                    s.duty,
                    s.shift,
                );
                if phase < duty * carry {
                    let sole = if peg.is_some() { 0.0 } else { leg.ankle };
                    worst.off = worst.off.max((world[1] - world[2] * slope - sole).abs());
                    if let Some(b) = last[k] {
                        let d = engine_core::vmath::len(engine_core::vmath::sub(world, b));
                        worst.any = worst.any.max(d);
                        if steady {
                            worst.steady = worst.steady.max(d);
                        }
                    }
                    last[k] = Some(world);
                } else {
                    last[k] = None;
                }
            }
        }
        worst
    }

    #[test]
    fn walking_copies_keep_their_feet_where_they_put_them() {
        let bake = walker();
        let body = bake.body.as_ref().unwrap();
        assert_eq!(CrowdBake::from_bytes(&bake.to_bytes()).unwrap(), bake);
        for (back, front) in [(1.0f32, 1.0f32), (0.5, 0.5), (2.0, 2.0), (1.0, 0.7)] {
            for stance in [0.0f32, 0.4, 0.7, 1.0] {
                for slope in [0.0f32, 0.2] {
                    let mut r = BodyRecord {
                        set: 3,
                        stance: (stance * 65535.0) as u16,
                        ..Default::default()
                    };
                    r.channels[0] = body.channels[0].byte(back);
                    r.channels[1] = body.channels[1].byte(front);
                    let w = walk_about(&bake, &r, slope);
                    println!("legs {back}/{front} stance {stance} slope {slope}: {w:?}");
                    // At a steady pace a foot stays put; while the speed or the turn changes,
                    // or a walk becomes a trot, it may slip (a copy remembers no foot).
                    let long = back * 0.6;
                    assert!(w.steady < 0.003 * long, "{w:?}");
                    assert!(w.any < 0.06 * long, "{w:?}");
                    assert!(w.off < 1e-4 && w.knee < 1e-4, "{w:?}");
                }
            }
        }
    }

    #[test]
    fn copies_with_pegs_and_missing_legs_keep_the_others_down() {
        let bake = walker();
        let body = bake.body.as_ref().unwrap();
        // The front pair first (`walker`): upright bodies, then bodies on all fours.
        let cases: [(&str, [u8; 4], f32); 8] = [
            ("peg", [0, 0, 70, 0], 1.0),
            ("hop", [0, 0, 0, 255], 1.0),
            ("hop on a peg", [0, 0, 255, 80], 1.0),
            ("peg of four", [0, 70, 0, 0], 0.0),
            ("three, a back one gone", [0, 0, 255, 0], 0.0),
            ("three, a front one gone", [0, 255, 0, 0], 0.0),
            ("two across", [255, 0, 0, 255], 0.0),
            ("two on a side", [255, 0, 255, 0], 0.0),
        ];
        for (name, legs, stance) in cases {
            for (back, front) in [(1.0f32, 1.0f32), (0.5, 0.7), (2.0, 2.0)] {
                let mut r = BodyRecord {
                    set: 3,
                    stance: (stance * 65535.0) as u16,
                    ..Default::default()
                };
                r.channels[0] = body.channels[0].byte(back);
                r.channels[1] = body.channels[1].byte(front);
                r.legs[..4].copy_from_slice(&legs);
                let w = walk_about(&bake, &r, 0.0);
                println!("{name}, legs {back}/{front}: {w:?}");
                let long = back * 0.6;
                assert!(w.steady < 0.003 * long, "{name} {w:?}");
                assert!(w.any < 0.08 * long, "{name} {w:?}");
                assert!(w.off < 1e-4 && w.knee < 1e-4, "{name} {w:?}");
            }
        }
    }

    /// Largest distance between a hand that follows the clip on a walking copy and the same
    /// hand of the clip alone, past the height the walk stands at.
    #[test]
    fn a_hand_that_follows_the_clip_stays_by_it_and_can_be_read() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let bake = engine_assets::crowd::load_crowd_bake("assets/knight-walk.crowd", &root).unwrap();
        let rig = engine_assets::rig::load_rig("assets/knight.glb", &root).unwrap();
        let hand = bone(&rig, &bake, "hand.r").unwrap();
        assert!(bone(&rig, &bake, "no such bone").is_none());
        let gait = bake.body.as_ref().unwrap().gait.as_ref().unwrap();
        for legs_byte in [0u8, 128, 255] {
            let mut body = engine_core::spatial::Body {
                set: 1,
                stance: u16::MAX,
                ..Default::default()
            };
            body.channels[0] = legs_byte;
            let record = BodyRecord {
                set: 1,
                channels: body.channels,
                stance: body.stance,
                legs: [0; 8],
            };
            let legs = crate::crowd_legs::measure(bake.body.as_ref().unwrap(), &record, 1.0);
            let back = legs.back;
            let place = |copy: &CrowdCopy| {
                let m = copy_bone(&bake, copy, Some(&body), 0.4, hand).unwrap();
                [m[12], m[13], m[14]]
            };
            let still = place(&CrowdCopy::default());
            // A walk at a fifth of what a leg can do: 0.86 m/s for the knight.
            let clock = |cycle: f32, froude: f32| GaitClock {
                cycle,
                speed: (froude * engine_core::gait::GRAVITY * back).sqrt(),
                ..Default::default()
            };
            let walking = |cycle: f32, froude: f32| CrowdCopy {
                walk: Some(clock(cycle, froude).walk(&legs, gait.weight, 1.0, 1.0)),
                ..CrowdCopy::default()
            };
            let stands = place(&walking(0.0, 0.0));
            println!(
                "legs {back}: a standing copy's hand is {} m above the clip's",
                stands[1] - still[1]
            );
            for i in 0..32 {
                let at = place(&walking(i as f32 / 32.0, 0.2));
                let off: [f32; 3] = std::array::from_fn(|k| (at[k] - stands[k]).abs());
                assert!(off[0] < 1e-4 && off[2] < 1e-4 && off[1] < 0.012 * back, "{off:?}");
            }
            assert!((stands[0] - still[0]).abs() < 1e-4 && (stands[2] - still[2]).abs() < 1e-4);
        }
        // In the world it goes where the copy does.
        let far = CrowdCopy {
            position: engine_core::spatial::Vec3::new(10.0, 2.0, -4.0),
            yaw_degrees: 90.0,
            scale: 2.0,
            ..CrowdCopy::default()
        };
        let a = copy_bone(&bake, &CrowdCopy::default(), None, 0.4, hand).unwrap();
        let b = copy_bone(&bake, &far, None, 0.4, hand).unwrap();
        let want = [10.0 + 2.0 * a[14], 2.0 + 2.0 * a[13], -4.0 - 2.0 * a[12]];
        for k in 0..3 {
            assert!((b[12 + k] - want[k]).abs() < 1e-4, "{b:?} is not at {want:?}");
        }
    }

    #[test]
    fn arms_that_follow_the_clip_move_only_with_the_body() {
        let bake = walker();
        let body = bake.body.as_ref().unwrap();
        let gait = body.gait.as_ref().unwrap();
        let r = BodyRecord::default();
        let clip = pose(body, [0; 4], [0.0; 3], &r);
        let arm = gait.legs.iter().find(|l| l.behind == 1).unwrap();
        // The hand as its shoulder sees it, bone by bone: distances between the three joints.
        let shape = |m: &[([f32; 16], f32)]| {
            let at = arm.nodes.map(|n| {
                let m = &m[body.slot_node.iter().position(|&x| x == n).unwrap()].0;
                [m[12], m[13], m[14]]
            });
            engine_core::vmath::len(engine_core::vmath::sub(at[2], at[0]))
        };
        let step = |cycle: f32, arms: f32| {
            let c = cycle_at(0.25, 0.5);
            let w = WalkStep {
                cycle,
                stride: 0.5,
                froude: 0.25,
                duty: c.duty,
                shift: c.shift,
                lift: c.lift,
                crouch: c.crouch,
                arms,
                stance: 0.0,
                ..Default::default()
            };
            shape(&walk_pose(body, gait, [0; 4], [0.0; 3], &r, &w))
        };
        for i in 0..8 {
            assert!((step(i as f32 / 8.0, 1.0) - shape(&clip)).abs() < 1e-5);
        }
        assert!((0..8).any(|i| (step(i as f32 / 8.0, 0.0) - shape(&clip)).abs() > 0.01));
    }
}
