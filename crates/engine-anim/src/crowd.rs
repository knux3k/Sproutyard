//! Crowd bakes (decision 0465): a skinned model's clips sampled into a pose image for
//! [`engine_core::spatial::CrowdDraw`], and the hand-over from a drawn copy to a full
//! character with an [`Animator`](crate::Animator).
//!
//! The bake samples each clip with the same code an `Animator` playing that one clip uses
//! ([`sample::blend`]), so a copy and a full character at the same clip time differ only by
//! the step between baked frames, which the vertex stage blends across.

use crate::AnimLayer;
use crate::sample;
use engine_assets::crowd::{BakedClip, CrowdBake, MAX_ROWS};
use engine_assets::rig::{Rig, mul};
use engine_core::spatial::CrowdCopy;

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

/// Bakes `model` for crowds as [`bake`] does, plus the body section (package ANI-13, decision
/// 0831): the skeleton in parent-first order with each bone's own axis, the local pose image
/// and the shape channels. Errors name the channel or bone that is wrong.
pub fn bake_body(
    rig: &Rig,
    model: &str,
    settings: &BakeSettings,
    channels: &[ChannelSpec],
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
    let body = BodyBake {
        nodes,
        slot_node: slot_rig.iter().map(|&n| index[n]).collect(),
        slot_bind,
        local,
        channels: shape,
    };
    body.check(out.slots(), out.frames())?;
    out.body = Some(body);
    Ok(out)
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
        let b = bake_body(&rig, "arm.glb", &BakeSettings::default(), &[spec]).unwrap();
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
            bake_body(&rig, "arm.glb", &BakeSettings::default(), &[bad])
                .unwrap_err()
                .contains("no bone `tail`")
        );
    }
}
