//! Hand poses (decision 0467): a hand model's fingers shaped by what its hand is doing.
//!
//! A [`HandPose`] on an animated hand model names a few still poses (clips of the model): open,
//! fist, point, pinch, and the grip shapes things can ask for. Each tick its fingers are a blend
//! of those poses, picked by the state of a hand of the hands module (grip, trigger, what it
//! points at, what it holds), read through core's [`HandReader`] so this crate does not depend
//! on the hands module. Without a hand, parameters `grip` and `trigger` of the model's
//! [`AnimParams`] drive it.
//!
//! | The hand | Shape |
//! | --- | --- |
//! | holds something | that thing's [`HandGrip`] pose (else `fist`), fingers stopped where they meet its collider |
//! | points at something grabbable in reach | the same grip pose at [`NEAR`], the rest as below |
//! | grip and trigger | `fist` = grip x trigger, `point` = grip x (1 - trigger), `pinch` = trigger x (1 - grip), `open` = the rest |
//!
//! Weights move to their new values over `fade` seconds and live in [`HandPoseState`] (hashed,
//! saved), so a save restores a half-closed hand. Only the finger bones change: the arm and the
//! wrist keep what the clips and IK gave them.
//!
//! Ownership, for a C reader: [`apply`] borrows the world read-only and writes into the caller's
//! [`LocalPose`]. Its scratch (one quaternion per finger bone and shape) is a few small heap
//! `Vec`s, freed at return; nothing here runs for a model without a `HandPose`.

use crate::graph::AnimParams;
use crate::ik::{Root, Targets, nlerp};
use crate::sample::{LocalPose, sample_channel};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_assets::rig::{Property, Rig, mul, trs};
use engine_core::builtin::SceneRef;
use engine_core::module::{HandReader, HandReading, RayCaster, RayFilter};
use engine_core::scene::SceneId;
use engine_core::vmath::{len, sub};

/// One finger of a [`HandPose`]: bone names from the knuckle out, the last being the tip (a
/// node at the end of the finger, whose rotation is not used).
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct HandFinger {
    pub name: String,
    pub bones: Vec<String>,
}

/// Fingers of a hand model shaped from named poses by its hand's state (decision 0467). Each
/// pose is a clip of the model, read at its start; an empty name is the rest pose. Put it beside
/// an `Animator` (an empty one shows the rest pose).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct HandPose {
    /// The hands module's `Hand` that drives it (`null`: parameters `grip` and `trigger` of
    /// this entity's `AnimParams`).
    pub hand: Option<SceneRef>,
    pub open: String,
    pub fist: String,
    pub point: String,
    pub pinch: String,
    /// Grip poses that a held thing may name with [`HandGrip`].
    pub grips: Vec<String>,
    pub fingers: Vec<HandFinger>,
    /// Seconds a full change from one shape to another takes; 0 means [`DEFAULT_FADE`].
    pub fade: f32,
    /// Metres from a finger bone to its skin: a closing finger stops this far from what it
    /// holds. 0 means [`DEFAULT_PAD`].
    pub pad: f32,
}

/// On a thing a hand can hold: the grip pose (one of the holding [`HandPose`]'s `grips`) the
/// fingers close to round it, for example a ball grip or a handle grip.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct HandGrip {
    pub pose: String,
}

/// Where a [`HandPose`] is: written by the engine every tick.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct HandPoseState {
    /// Weights now of the open, fist, point and pinch poses and of the grip shape.
    pub open: f32,
    pub fist: f32,
    pub point: f32,
    pub pinch: f32,
    pub grip: f32,
    /// The clip of the grip shape: what the held or nearby thing names, else `fist`.
    pub shape: String,
    /// Per finger, how far its bones closed toward the shape before they met what the hand
    /// holds, on average (1: all the way).
    pub curl: Vec<f32>,
}

/// Seconds for a full change of shape when [`HandPose::fade`] is 0.
pub const DEFAULT_FADE: f32 = 0.1;
/// Metres of finger thickness when [`HandPose::pad`] is 0.
pub const DEFAULT_PAD: f32 = 0.008;
/// How far a hand shapes itself to a grabbable thing it points at within reach.
pub const NEAR: f32 = 0.3;
/// Steps a closing finger is checked in against what the hand holds.
pub const CURL_STEPS: usize = 8;

impl HandPose {
    fn fade(&self) -> f32 {
        if self.fade > 0.0 { self.fade } else { DEFAULT_FADE }
    }
    fn pad(&self) -> f32 {
        if self.pad > 0.0 { self.pad } else { DEFAULT_PAD }
    }
    /// The clip of every pose it names, the four fixed ones first, with the field each is in.
    pub fn clips(&self) -> Vec<(String, &str)> {
        let mut v = vec![
            ("open".to_string(), self.open.as_str()),
            ("fist".to_string(), self.fist.as_str()),
            ("point".to_string(), self.point.as_str()),
            ("pinch".to_string(), self.pinch.as_str()),
        ];
        v.extend(
            self.grips
                .iter()
                .enumerate()
                .map(|(i, g)| (format!("grips/{i}"), g.as_str())),
        );
        v
    }
}

/// Why a `HandPose` is refused at load: the text, and the field it is about.
pub fn problem(rig: &Rig, hp: &HandPose) -> Option<(String, String)> {
    for (field, clip) in hp.clips() {
        if !clip.is_empty() && rig.clip(clip).is_none() {
            return Some((format!("no clip `{clip}`"), field));
        }
    }
    if hp.fingers.is_empty() {
        return Some(("no fingers listed".into(), "fingers".into()));
    }
    for (k, f) in hp.fingers.iter().enumerate() {
        if f.bones.len() < 2 {
            return Some((
                format!(
                    "finger `{}` needs 2 bones or more (knuckle first, tip last)",
                    f.name
                ),
                format!("fingers/{k}/bones"),
            ));
        }
        let mut prev: Option<usize> = None;
        for b in &f.bones {
            let Some(i) = rig.node(b) else {
                return Some((
                    format!("finger `{}`: no bone `{b}`", f.name),
                    format!("fingers/{k}/bones"),
                ));
            };
            if let Some(p) = prev
                && rig.nodes[i].parent != Some(p)
            {
                return Some((
                    format!(
                        "finger `{}`: `{b}` is not a child of `{}`",
                        f.name, rig.nodes[p].name
                    ),
                    format!("fingers/{k}/bones"),
                ));
            }
            prev = Some(i);
        }
    }
    if !(hp.fade.is_finite() && hp.fade >= 0.0 && hp.pad.is_finite() && hp.pad >= 0.0) {
        return Some(("fade and pad must be 0 or more".into(), "fade".into()));
    }
    None
}

/// The grip clip a thing names, when it is one of `hp`'s grips.
fn grip_of(world: &World, targets: &mut Targets, hp: &HandPose, id: u64) -> Option<String> {
    let e = targets.get(world, id)?;
    let pose = &world.get::<HandGrip>(e)?.pose;
    hp.grips.iter().find(|g| *g == pose).cloned()
}

/// What drives the hand this tick.
fn reading(world: &World, e: Entity, hp: &HandPose, targets: &mut Targets) -> HandReading {
    match hp.hand {
        Some(id) => {
            let reader = world.get_resource::<HandReader>().copied();
            match (reader, targets.get(world, id.0)) {
                (Some(r), Some(h)) => (r.0)(world, h).unwrap_or_default(),
                _ => HandReading::default(),
            }
        }
        None => {
            let p = world.get::<AnimParams>(e);
            let get = |n: &str| p.and_then(|p| p.get(n)).unwrap_or(0.0).clamp(0.0, 1.0);
            HandReading {
                grip: get("grip"),
                trigger: get("trigger"),
                holding: 0,
                near: 0,
            }
        }
    }
}

/// Target weights (open, fist, point, pinch, grip) for a reading.
pub fn shape_weights(r: &HandReading) -> [f32; 5] {
    if r.holding != 0 {
        return [0.0, 0.0, 0.0, 0.0, 1.0];
    }
    let (g, t) = (r.grip.clamp(0.0, 1.0), r.trigger.clamp(0.0, 1.0));
    let rest = if r.near != 0 { 1.0 - NEAR } else { 1.0 };
    [
        (1.0 - g) * (1.0 - t) * rest,
        g * t * rest,
        g * (1.0 - t) * rest,
        t * (1.0 - g) * rest,
        1.0 - rest,
    ]
}

/// Moves each weight toward its target by `step` (a full change takes 1 / step ticks).
fn approach(now: &mut [f32; 5], want: &[f32; 5], step: f32) {
    for (w, t) in now.iter_mut().zip(want) {
        *w = if *w < *t {
            (*w + step).min(*t)
        } else {
            (*w - step).max(*t)
        };
        if (*w - t).abs() < 1e-5 {
            *w = *t;
        }
    }
}

/// The rotation each of `bones` has in `clip` at its start (the rest rotation where the clip
/// does not turn it, or for an empty name).
fn still_rotations(rig: &Rig, clip: &str, bones: &[usize], out: &mut Vec<[f32; 4]>) {
    out.clear();
    out.extend(bones.iter().map(|&b| rig.nodes[b].rotation));
    let Some(clip) = (!clip.is_empty()).then(|| rig.clip(clip)).flatten() else {
        return;
    };
    let mut buf = [0.0f32; 4];
    for ch in &clip.channels {
        if ch.property != Property::Rotation {
            continue;
        }
        if let Some(k) = bones.iter().position(|&b| b == ch.node) {
            sample_channel(ch, 0.0, &mut buf);
            out[k] = crate::sample::normalize_quat(buf);
        }
    }
}

/// Shapes the fingers of entity `e` (with `hp`) in `local`, and returns its new state. `dt` is
/// `None` when posing without advancing (load), which keeps the stored weights.
pub fn apply(
    world: &World,
    e: Entity,
    rig: &Rig,
    hp: &HandPose,
    local: &mut LocalPose,
    targets: &mut Targets,
    dt: Option<f32>,
) -> HandPoseState {
    let r = reading(world, e, hp, targets);
    let before = world.get::<HandPoseState>(e);
    // The grip shape: what is held, else what is near, else the last one (so it fades out as
    // it came in).
    let named = match (r.holding, r.near) {
        (h, _) if h != 0 => Some(grip_of(world, targets, hp, h).unwrap_or_else(|| hp.fist.clone())),
        (_, n) if n != 0 => Some(grip_of(world, targets, hp, n).unwrap_or_else(|| hp.fist.clone())),
        _ => None,
    };
    let shape = named
        .or_else(|| before.map(|b| b.shape.clone()))
        .unwrap_or_else(|| hp.fist.clone());
    let want = shape_weights(&r);
    let mut w = match before {
        Some(b) => [b.open, b.fist, b.point, b.pinch, b.grip],
        None => want,
    };
    if let Some(dt) = dt
        && before.is_some()
    {
        approach(&mut w, &want, dt / hp.fade());
    }
    let total: f32 = w.iter().sum();
    let clips = [
        hp.open.as_str(),
        hp.fist.as_str(),
        hp.point.as_str(),
        hp.pinch.as_str(),
        shape.as_str(),
    ];

    // Finger bones (all of them, tips included) in one flat list; `starts[k]` is where finger
    // k begins in it.
    let mut bones: Vec<usize> = Vec::new();
    let mut starts: Vec<usize> = Vec::with_capacity(hp.fingers.len() + 1);
    for f in &hp.fingers {
        starts.push(bones.len());
        bones.extend(f.bones.iter().filter_map(|b| rig.node(b)));
    }
    starts.push(bones.len());
    let n = bones.len().min(local.rotation.len());
    bones.truncate(n);

    // Weighted sum of every shape's rotations, on one hemisphere, then normalized.
    let mut acc = vec![[0.0f32; 4]; n];
    let mut rot = Vec::with_capacity(n);
    let mut open = Vec::with_capacity(n);
    for (k, clip) in clips.iter().enumerate() {
        let wk = if total > 0.0 {
            w[k] / total
        } else {
            (k == 0) as u8 as f32
        };
        if k == 0 {
            still_rotations(rig, clip, &bones, &mut open);
        }
        if wk <= 0.0 {
            continue;
        }
        still_rotations(rig, clip, &bones, &mut rot);
        for (a, q) in acc.iter_mut().zip(&rot) {
            let s = if a[0] * q[0] + a[1] * q[1] + a[2] * q[2] + a[3] * q[3] < 0.0 {
                -wk
            } else {
                wk
            };
            for c in 0..4 {
                a[c] += q[c] * s;
            }
        }
    }
    for (i, &b) in bones.iter().enumerate() {
        local.rotation[b] = crate::sample::normalize_quat(acc[i]);
    }

    // Fingers close round what is held: each stops where it first meets its collider.
    let mut curl = vec![1.0f32; hp.fingers.len()];
    let caster = world.get_resource::<RayCaster>().copied();
    if let (Some(caster), true) = (caster, r.holding != 0 && w[4] > 0.0) {
        let model = local.model_space(rig);
        let root = Root::of(world, e);
        let filter = RayFilter {
            exclude: world.get::<SceneId>(e).map(|s| s.0),
            skip_sensors: true,
        };
        let mut amounts = Vec::new();
        for (k, c) in curl.iter_mut().enumerate() {
            let (s, t) = (starts[k], starts[k + 1].min(n));
            if t < s + 2 {
                continue;
            }
            let finger = &bones[s..t];
            let Some(parent) = rig.nodes[finger[0]].parent.filter(|&p| p < model.len()) else {
                continue;
            };
            let from = &open[s..t];
            let to: Vec<[f32; 4]> = finger.iter().map(|&b| local.rotation[b]).collect();
            close(
                world,
                (&root, caster, filter, r.holding, hp.pad()),
                local,
                &model[parent],
                finger,
                (from, &to),
                &mut amounts,
            );
            for (j, &b) in finger.iter().enumerate() {
                local.rotation[b] = nlerp(from[j], to[j], amounts[j]);
            }
            let turned = &amounts[..amounts.len() - 1];
            *c = turned.iter().sum::<f32>() / turned.len() as f32;
        }
    }
    HandPoseState {
        open: w[0],
        fist: w[1],
        point: w[2],
        pinch: w[3],
        grip: w[4],
        shape,
        curl,
    }
}

/// World positions of the middle and the end of each bone of a finger (tip last), each bone `k` turned
/// `c[k]` of the way from `from[k]` to `to[k]`.
fn joints(
    local: &LocalPose,
    root: &Root,
    parent: &[f32; 16],
    finger: &[usize],
    (from, to, c): (&[[f32; 4]], &[[f32; 4]], &[f32]),
    out: &mut Vec<[f32; 3]>,
) {
    out.clear();
    let mut m = *parent;
    let mut last = [0.0f32; 3];
    for (j, &b) in finger.iter().enumerate() {
        let q = nlerp(from[j], to[j], c[j]);
        m = mul(&m, &trs(local.translation[b], q, local.scale[b]));
        let p = [m[12], m[13], m[14]];
        if j > 0 {
            // The middle of the bone too, so a bone lying across a bar is caught.
            let mid = [
                (last[0] + p[0]) * 0.5,
                (last[1] + p[1]) * 0.5,
                (last[2] + p[2]) * 0.5,
            ];
            out.push(root.to_world(mid));
            out.push(root.to_world(p));
        }
        last = p;
    }
}

/// How far (0 to 1) each bone of one finger closes from `from` to `to` before the finger comes
/// within the pad of entity `held`'s collider, written to `c` (one per bone; the tip's is
/// unused). The finger curls from the knuckle out, as a hand wraps: all its bones turn together
/// until one joint meets the thing, then that bone stays and the bones past it go on. Each
/// stage is checked in [`CURL_STEPS`] steps, one ray per moving point (the middle and the end
/// of each bone) and step.
fn close(
    world: &World,
    (root, caster, filter, held, pad): (&Root, RayCaster, RayFilter, u64, f32),
    local: &LocalPose,
    parent: &[f32; 16],
    finger: &[usize],
    (from, to): (&[[f32; 4]], &[[f32; 4]]),
    c: &mut Vec<f32>,
) {
    c.clear();
    c.resize(finger.len(), 0.0);
    let mut prev = Vec::with_capacity(finger.len());
    let mut cur = Vec::with_capacity(finger.len());
    // Bone j moves points 2j and past them (points 2k and 2k + 1 are the middle and the end of
    // bone k).
    for j in 0..finger.len() - 1 {
        let start = c[j];
        joints(local, root, parent, finger, (from, to, c), &mut prev);
        let mut last = start;
        let mut stop: Option<f32> = None;
        for step in 1..=CURL_STEPS {
            let now = start + (1.0 - start) * step as f32 / CURL_STEPS as f32;
            c[j..].iter_mut().for_each(|x| *x = now);
            joints(local, root, parent, finger, (from, to, c), &mut cur);
            let mut hit: Option<f32> = None;
            for (a, b) in prev.iter().zip(&cur).skip(2 * j) {
                let d = sub(*b, *a);
                let l = len(d);
                if l < 1e-7 {
                    continue;
                }
                if let Some(h) = (caster.0)(world, *a, d, l + pad, filter)
                    && h.entity == held
                {
                    let f = ((h.distance - pad) / l).clamp(0.0, 1.0);
                    hit = Some(hit.map_or(f, |x: f32| x.min(f)));
                }
            }
            if let Some(f) = hit {
                stop = Some(last + (now - last) * f);
                break;
            }
            std::mem::swap(&mut prev, &mut cur);
            last = now;
        }
        match stop {
            Some(at) => c[j..].iter_mut().for_each(|x| *x = at),
            // Nothing in the way: this bone and every one past it close all the way.
            None => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grip_and_trigger_pick_the_shape() {
        let r = |grip, trigger, holding, near| HandReading {
            grip,
            trigger,
            holding,
            near,
        };
        assert_eq!(shape_weights(&r(0.0, 0.0, 0, 0)), [1.0, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(shape_weights(&r(1.0, 1.0, 0, 0)), [0.0, 1.0, 0.0, 0.0, 0.0]);
        assert_eq!(shape_weights(&r(1.0, 0.0, 0, 0)), [0.0, 0.0, 1.0, 0.0, 0.0]);
        assert_eq!(shape_weights(&r(0.0, 1.0, 0, 0)), [0.0, 0.0, 0.0, 1.0, 0.0]);
        assert_eq!(shape_weights(&r(0.3, 0.0, 7, 0)), [0.0, 0.0, 0.0, 0.0, 1.0]);
        let near = shape_weights(&r(0.0, 0.0, 0, 7));
        assert!((near[0] - (1.0 - NEAR)).abs() < 1e-6 && (near[4] - NEAR).abs() < 1e-6);
    }

    #[test]
    fn weights_fade_to_their_targets() {
        let mut w = [1.0, 0.0, 0.0, 0.0, 0.0];
        let want = [0.0, 0.0, 0.0, 0.0, 1.0];
        approach(&mut w, &want, 0.25);
        assert_eq!(w, [0.75, 0.0, 0.0, 0.0, 0.25]);
        for _ in 0..3 {
            approach(&mut w, &want, 0.25);
        }
        assert_eq!(w, want);
    }
}
