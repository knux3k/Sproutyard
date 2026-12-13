//! Writes the shared humanoid clip library (decision 0460): the skeleton of the CC0 KayKit
//! Adventurers knight (no mesh, no images) with 15 clips under plain names, two of them
//! (`wave`, `carry`) made here from the pack's `Idle` and `Walking_A` with the arms posed in
//! code. The clips are the pack's own keys otherwise.
//!
//! Run: `cargo run -p engine-anim --example make_clip_library -- <pack>/Knight.glb <out.glb>`
//! (the pool's `knight-kaykit-adventurers-character-pack-93200f94732a/Knight.glb`). The output
//! is byte-identical every run.
//!
//! Ownership, for a C reader: the input file and the output are owned byte vectors of `main`;
//! poses and clips are owned values built and dropped inside it.

use engine_anim::sample::{LocalPose, sample_clip};
use engine_assets::glb_clips::{join_glb, split_glb, write_clips};
use engine_assets::rig::{Channel, Clip, Interpolation, Property, Rig, load_rig};
use engine_core::vmath::{arc, norm, qconj, qmul, qnorm, qrot};
use serde_json::Value;
use std::path::Path;

/// Library name, pack clip.
const TAKEN: [(&str, &str); 13] = [
    ("idle", "Idle"),
    ("walk", "Walking_A"),
    ("walk_back", "Walking_Backwards"),
    ("run", "Running_A"),
    ("jump", "Jump_Start"),
    ("fall", "Jump_Idle"),
    ("land", "Jump_Land"),
    ("hit", "Hit_A"),
    ("die", "Death_A"),
    ("cheer", "Cheer"),
    ("sit", "Sit_Chair_Idle"),
    ("pick_up", "PickUp"),
    ("interact", "Interact"),
];

const FPS: f32 = 30.0;

fn model_rot(rig: &Rig, pose: &LocalPose, i: usize) -> [f32; 4] {
    let mut q = pose.rotation[i];
    let mut p = rig.nodes[i].parent;
    while let Some(n) = p {
        q = qmul(pose.rotation[n], q);
        p = rig.nodes[n].parent;
    }
    qnorm(q)
}

/// Turns bone `i` so its +Y (the bone's direction in this rig) points along model-space
/// `dir`, keeping the rest of its turn as small as possible.
fn aim(rig: &Rig, pose: &mut LocalPose, i: usize, dir: [f32; 3]) {
    let g = model_rot(rig, pose, i);
    let now = qrot(g, [0.0, 1.0, 0.0]);
    let Some(dir) = norm(dir) else { return };
    let new_g = qnorm(qmul(arc(now, dir), g));
    let parent = rig.nodes[i]
        .parent
        .map_or([0.0, 0.0, 0.0, 1.0], |p| model_rot(rig, pose, p));
    pose.rotation[i] = qnorm(qmul(qconj(parent), new_g));
}

/// A clip from `base` with the bones `arms` re-sampled at `FPS` after `pose_fn` sets them.
fn posed(rig: &Rig, base: &Clip, name: &str, arms: &[usize], pose_fn: &dyn Fn(&mut LocalPose, f32)) -> Clip {
    let frames = (base.duration * FPS - 1e-3).ceil().max(1.0) as usize;
    let times: Vec<f32> = (0..=frames)
        .map(|k| (k as f32 / FPS).min(base.duration))
        .collect();
    let mut values: Vec<Vec<f32>> = vec![Vec::new(); arms.len()];
    for &t in &times {
        let mut pose = LocalPose::rest(rig);
        sample_clip(base, t, &mut pose);
        pose_fn(&mut pose, t);
        for (k, &i) in arms.iter().enumerate() {
            values[k].extend_from_slice(&pose.rotation[i]);
        }
    }
    let mut channels: Vec<Channel> = base
        .channels
        .iter()
        .filter(|c| !(c.property == Property::Rotation && arms.contains(&c.node)))
        .cloned()
        .collect();
    for (k, &i) in arms.iter().enumerate() {
        channels.push(Channel {
            node: i,
            property: Property::Rotation,
            interpolation: Interpolation::Linear,
            times: times.clone(),
            values: std::mem::take(&mut values[k]),
            width: 4,
        });
    }
    channels.sort_by_key(|c| (c.node, c.property as u8));
    Clip {
        name: name.into(),
        duration: base.duration,
        channels,
    }
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, input, output] = args.as_slice() else {
        return Err("usage: make_clip_library <Knight.glb> <out.glb>".into());
    };
    let path = Path::new(input);
    let dir = path.parent().unwrap_or(Path::new("."));
    let file = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let rig = load_rig(&file, dir)?;
    let node = |n: &str| rig.node(n).ok_or(format!("no bone `{n}`"));
    let clip = |n: &str| rig.clip(n).ok_or(format!("no clip `{n}`"));
    let mut clips: Vec<Clip> = Vec::new();
    for (name, from) in TAKEN {
        let mut c = clip(from)?.clone();
        c.name = name.into();
        clips.push(c);
    }
    let (ua_r, la_r, wr_r) = (node("upperarm.r")?, node("lowerarm.r")?, node("wrist.r")?);
    let (ua_l, la_l, wr_l) = (node("upperarm.l")?, node("lowerarm.l")?, node("wrist.l")?);
    // Wave: the right arm up and out, the forearm swinging side to side twice a second
    // (keys of a triangle wave, so no `sin`).
    let r = &rig;
    let wave = posed(r, clip("Idle")?, "wave", &[ua_r, la_r, wr_r], &|p, t| {
        let phase = (t * 2.0).fract();
        let swing = if phase < 0.5 {
            phase * 4.0 - 1.0
        } else {
            3.0 - phase * 4.0
        };
        aim(r, p, ua_r, [-0.75, 0.55, 0.15]);
        aim(r, p, la_r, [-0.1 + 0.35 * swing, 1.0, 0.2]);
        aim(r, p, wr_r, [-0.1 + 0.45 * swing, 1.0, 0.25]);
    });
    // Carry: both arms forward, forearms bent up, hands in front of the chest, on the walk.
    let carry = posed(
        r,
        clip("Walking_A")?,
        "carry",
        &[ua_l, la_l, wr_l, ua_r, la_r, wr_r],
        &|p, _| {
            aim(r, p, ua_l, [0.25, -0.55, 0.8]);
            aim(r, p, la_l, [-0.3, 0.3, 1.0]);
            aim(r, p, wr_l, [-0.3, 0.3, 1.0]);
            aim(r, p, ua_r, [-0.25, -0.55, 0.8]);
            aim(r, p, la_r, [0.3, 0.3, 1.0]);
            aim(r, p, wr_r, [0.3, 0.3, 1.0]);
        },
    );
    clips.push(wave);
    clips.push(carry);
    clips.sort_by(|a, b| a.name.cmp(&b.name));
    // Keep what a body plays: no channels on the pack's IK helpers and hand slots, no scale
    // keys (retargeting reads turns and moves), no move keys that never leave the rest.
    for c in &mut clips {
        c.channels.retain(|ch| {
            let n = &rig.nodes[ch.node];
            let helper =
                n.name.contains("IK") || n.name.starts_with("control-") || n.name.starts_with("handslot");
            let still = ch.property == Property::Translation
                && ch
                    .values
                    .chunks(3)
                    .all(|v| (0..3).all(|k| (v[k] - n.translation[k]).abs() < 1e-5));
            !helper && ch.property != Property::Scale && !still
        });
    }
    // The skeleton only: drop meshes, materials and images; the skin stays (it names the
    // joints a humanoid description looks among).
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let (mut doc, bin) = split_glb(&bytes)?;
    if let Some(nodes) = doc.get_mut("nodes").and_then(Value::as_array_mut) {
        for n in nodes {
            if let Some(o) = n.as_object_mut() {
                o.remove("mesh");
                o.remove("skin");
            }
        }
    }
    if let Some(o) = doc.as_object_mut() {
        for key in ["meshes", "materials", "textures", "images", "samplers"] {
            o.remove(key);
        }
        o.insert(
            "asset".into(),
            serde_json::json!({ "version": "2.0", "generator": "Sproutyard make_clip_library" }),
        );
    }
    let out = write_clips(&join_glb(&doc, &bin), &clips, false)?;
    std::fs::write(output, &out).map_err(|e| e.to_string())?;
    println!("{output}: {} clips, {} bytes", clips.len(), out.len());
    Ok(())
}
