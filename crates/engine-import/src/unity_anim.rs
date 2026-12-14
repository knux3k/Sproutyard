//! Unity animation clips (`.anim`, text serialization) to glTF clips (decision 0544).
//!
//! A clip's transform curves become one glTF animation in a small binary glTF that holds only
//! the nodes the curves name (their paths below the animated object, the object itself is the
//! node `root`). Position, rotation and scale curves whose keys are plain Hermite keys are
//! written exactly as glTF cubic splines (Unity's slopes are glTF's tangents); curves with
//! stepped or weighted keys, and Euler rotation curves, are sampled at the clip's sample rate
//! into linear keys. Values are in model space as the FBX converter writes models: Unity's X
//! mirror is undone, so a clip made for an imported model moves the same nodes the same way.
//! Everything else a clip animates (blend weights of humanoid muscles, material and script
//! properties, object swaps) is counted per kind and left out.
//!
//! Ownership, for a C reader: [`convert_clip`] borrows the file text and returns an owned
//! [`ClipFile`] (the GLB bytes in a `Vec<u8>`); keys are read into short-lived vectors.

use crate::unity_yaml::{self, num};
use engine_assets::glb_clips;
use engine_assets::rig::{Channel, Clip, Interpolation, Property};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Most samples written for one baked channel (a 10-minute clip at 30 per second).
const MAX_SAMPLES: usize = 18_000;
/// Unity's class id of an animation clip.
const CLIP_CLASS: u32 = 74;

/// A converted clip.
#[derive(Debug, Clone)]
pub struct ClipFile {
    /// The clip's name (`m_Name`): graphs and models name it so.
    pub name: String,
    /// A self-contained binary glTF with the clip's nodes and the clip.
    pub glb: Vec<u8>,
    /// Seconds (`m_StopTime`, else the last key).
    pub duration: f32,
    /// Unity's loop setting (`m_LoopTime`).
    pub looping: bool,
    /// Nodes (paths) the clip moves, the root included.
    pub nodes: usize,
    /// glTF channels written.
    pub channels: usize,
    /// Channels sampled into linear keys (stepped, weighted or Euler keys).
    pub baked: usize,
    /// What the clip animates that is not converted, by kind, with counts.
    pub unsupported: BTreeMap<String, usize>,
}

/// One key of a curve with up to four components.
#[derive(Debug, Clone, Copy)]
struct Key {
    t: f64,
    v: [f64; 4],
    inn: [f64; 4],
    out: [f64; 4],
    weighted: bool,
}

fn comps(v: &Value, width: usize) -> [f64; 4] {
    let mut out = [0.0; 4];
    if width == 1 {
        out[0] = num(v).unwrap_or(0.0);
        return out;
    }
    for (i, k) in ["x", "y", "z", "w"].iter().take(width).enumerate() {
        out[i] = v.get(*k).and_then(num).unwrap_or(0.0);
    }
    out
}

fn read_keys(curve: &Value, width: usize) -> Vec<Key> {
    let mut keys: Vec<Key> = curve["m_Curve"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|k| {
            let t = k.get("time").and_then(num)?;
            Some(Key {
                t,
                v: comps(&k["value"], width),
                inn: comps(&k["inSlope"], width),
                out: comps(&k["outSlope"], width),
                weighted: k.get("weightedMode").and_then(num).unwrap_or(0.0) != 0.0,
            })
        })
        .filter(|k| k.t.is_finite())
        .collect();
    keys.sort_by(|a, b| a.t.total_cmp(&b.t));
    keys.dedup_by(|b, a| (a.t - b.t).abs() < 1e-9);
    keys
}

/// The curve at `t` (Unity's Hermite keys; an infinite slope holds the left key's value, as a
/// stepped key does in Unity). Weighted tangents are evaluated as unweighted ones.
fn eval(keys: &[Key], width: usize, t: f64) -> [f64; 4] {
    let (Some(first), Some(last)) = (keys.first(), keys.last()) else {
        return [0.0; 4];
    };
    if t <= first.t {
        return first.v;
    }
    if t >= last.t {
        return last.v;
    }
    let i = keys.partition_point(|k| k.t <= t).saturating_sub(1);
    let (a, b) = (&keys[i], &keys[(i + 1).min(keys.len() - 1)]);
    let dt = b.t - a.t;
    if dt <= 0.0 {
        return a.v;
    }
    let s = (t - a.t) / dt;
    let (s2, s3) = (s * s, s * s * s);
    let h00 = 2.0 * s3 - 3.0 * s2 + 1.0;
    let h10 = s3 - 2.0 * s2 + s;
    let h01 = -2.0 * s3 + 3.0 * s2;
    let h11 = s3 - s2;
    let mut out = [0.0; 4];
    for (c, o) in out.iter_mut().enumerate().take(width) {
        *o = if a.out[c].is_finite() && b.inn[c].is_finite() {
            h00 * a.v[c] + h10 * dt * a.out[c] + h01 * b.v[c] + h11 * dt * b.inn[c]
        } else {
            a.v[c]
        };
    }
    out
}

/// Exactly representable as a glTF cubic spline: plain Hermite keys with finite slopes.
fn exact(keys: &[Key], width: usize) -> bool {
    keys.iter().all(|k| {
        !k.weighted
            && k.inn[..width]
                .iter()
                .chain(&k.out[..width])
                .all(|v| v.is_finite())
    })
}

/// Sample times from the first to the last key at `rate` per second, the last key included.
fn sample_times(keys: &[Key], rate: f64) -> Vec<f64> {
    let (Some(a), Some(b)) = (keys.first(), keys.last()) else {
        return Vec::new();
    };
    let span = (b.t - a.t).max(0.0);
    let n = ((span * rate).ceil() as usize).clamp(1, MAX_SAMPLES);
    let mut out: Vec<f64> = (0..n).map(|i| a.t + span * i as f64 / n as f64).collect();
    out.push(b.t);
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Position,
    Rotation,
    Euler,
    Scale,
}

/// Unity (left-handed, the X mirror of the model file) to model space.
fn to_model(kind: Kind, v: [f64; 4]) -> [f64; 4] {
    match kind {
        Kind::Position => [-v[0], v[1], v[2], 0.0],
        Kind::Rotation | Kind::Euler => [v[0], -v[1], -v[2], v[3]],
        Kind::Scale => v,
    }
}

fn axis_angle(axis: usize, degrees: f64) -> [f64; 4] {
    let h = degrees.to_radians() / 2.0;
    let mut q = [0.0, 0.0, 0.0, h.cos()];
    q[axis] = h.sin();
    q
}

fn qmul(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let [ax, ay, az, aw] = a;
    let [bx, by, bz, bw] = b;
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

/// Unity Euler angles in degrees to a quaternion. `order` is Unity's `RotationOrder`
/// (0 XYZ ... 5 ZYX, letters in the order the turns are applied; 4, ZXY, is Unity's own).
fn euler(e: [f64; 4], order: i64) -> [f64; 4] {
    let seq: [usize; 3] = match order {
        0 => [0, 1, 2],
        1 => [0, 2, 1],
        2 => [1, 2, 0],
        3 => [1, 0, 2],
        5 => [2, 1, 0],
        _ => [2, 0, 1],
    };
    let mut q = [0.0, 0.0, 0.0, 1.0];
    for axis in seq {
        // A turn applied later multiplies from the left.
        q = qmul(axis_angle(axis, e[axis]), q);
    }
    q
}

/// The node index of `path` (`""` is the root), adding nodes for every part of it.
fn node_of(
    path: &str,
    names: &mut Vec<(String, Option<usize>)>,
    by_path: &mut BTreeMap<String, usize>,
) -> usize {
    if let Some(&i) = by_path.get(path) {
        return i;
    }
    let (parent, name) = match path.rsplit_once('/') {
        Some((p, n)) => (node_of(p, names, by_path), n),
        None => (0, path),
    };
    names.push((name.to_string(), Some(parent)));
    let i = names.len() - 1;
    by_path.insert(path.to_string(), i);
    i
}

/// Converts the text of a Unity `.anim` file.
pub fn convert_clip(text: &str) -> Result<ClipFile, String> {
    let docs = unity_yaml::parse(text)?;
    let doc = docs
        .iter()
        .find(|d| d.class_id == CLIP_CLASS && !d.stripped)
        .ok_or("no AnimationClip object in the file")?;
    let b = &doc.body;
    let name = b["m_Name"].as_str().unwrap_or("clip").to_string();
    if b.get("m_Compressed").and_then(num).unwrap_or(0.0) != 0.0 {
        return Err(
            "the clip is stored compressed (Anim. Compression on a legacy clip); save it uncompressed".into(),
        );
    }
    let rate = b
        .get("m_SampleRate")
        .and_then(num)
        .unwrap_or(60.0)
        .clamp(1.0, 240.0);
    let settings = &b["m_AnimationClipSettings"];
    let looping = settings.get("m_LoopTime").and_then(num).unwrap_or(0.0) != 0.0;

    // Nodes: the root is the animated object itself.
    let mut names: Vec<(String, Option<usize>)> = vec![("root".to_string(), None)];
    let mut by_path: BTreeMap<String, usize> = BTreeMap::from([(String::new(), 0)]);
    let mut channels = Vec::new();
    let mut baked = 0;
    let mut last = 0.0f64;
    for (field, kind) in [
        ("m_PositionCurves", Kind::Position),
        ("m_RotationCurves", Kind::Rotation),
        ("m_EulerCurves", Kind::Euler),
        ("m_ScaleCurves", Kind::Scale),
    ] {
        for c in b[field].as_array().into_iter().flatten() {
            let width = if kind == Kind::Rotation { 4 } else { 3 };
            let keys = read_keys(&c["curve"], width);
            if keys.is_empty() {
                continue;
            }
            last = last.max(keys.last().map_or(0.0, |k| k.t));
            let path = c["path"].as_str().unwrap_or("");
            let node = node_of(path, &mut names, &mut by_path);
            let property = match kind {
                Kind::Position => Property::Translation,
                Kind::Rotation | Kind::Euler => Property::Rotation,
                Kind::Scale => Property::Scale,
            };
            let out_width = if property == Property::Rotation { 4 } else { 3 };
            let push =
                |values: &mut Vec<f32>, v: [f64; 4]| values.extend(v[..out_width].iter().map(|x| *x as f32));
            let mut times = Vec::new();
            let mut values = Vec::new();
            let interpolation = if kind != Kind::Euler && exact(&keys, width) {
                for k in &keys {
                    times.push(k.t as f32);
                    push(&mut values, to_model(kind, k.inn));
                    push(&mut values, to_model(kind, k.v));
                    push(&mut values, to_model(kind, k.out));
                }
                Interpolation::CubicSpline
            } else {
                baked += 1;
                let order = c["curve"].get("m_RotationOrder").and_then(num).unwrap_or(4.0) as i64;
                for t in sample_times(&keys, rate) {
                    let v = eval(&keys, width, t);
                    let v = if kind == Kind::Euler { euler(v, order) } else { v };
                    times.push(t as f32);
                    push(&mut values, to_model(kind, v));
                }
                Interpolation::Linear
            };
            channels.push(Channel {
                node,
                property,
                interpolation,
                times,
                values,
                width: out_width,
            });
        }
    }

    let mut unsupported: BTreeMap<String, usize> = BTreeMap::new();
    for c in b["m_FloatCurves"].as_array().into_iter().flatten() {
        let class = c.get("classID").and_then(num).unwrap_or(0.0) as i64;
        let attr = c["attribute"].as_str().unwrap_or("");
        let kind = match class {
            95 => "humanoid muscle curves (retarget a converted model clip instead)".to_string(),
            114 => "script field curves".to_string(),
            1 => "active flag curves".to_string(),
            23 | 137 | 212 => "material and renderer property curves".to_string(),
            _ => format!("`{attr}` curves"),
        };
        *unsupported.entry(kind).or_default() += 1;
    }
    let swaps = b["m_PPtrCurves"].as_array().map_or(0, Vec::len);
    if swaps > 0 {
        *unsupported
            .entry("object swap curves (sprites, materials)".into())
            .or_default() += swaps;
    }
    let events = b["m_Events"].as_array().map_or(0, Vec::len);
    if events > 0 {
        *unsupported.entry("animation events".into()).or_default() += events;
    }

    let stop = settings.get("m_StopTime").and_then(num).unwrap_or(last);
    let duration = if stop > 0.0 { stop } else { last } as f32;
    let nodes: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(i, (n, _))| {
            let children: Vec<usize> = names
                .iter()
                .enumerate()
                .filter(|(_, (_, p))| *p == Some(i))
                .map(|(j, _)| j)
                .collect();
            if children.is_empty() {
                json!({"name": n})
            } else {
                json!({"name": n, "children": children})
            }
        })
        .collect();
    let gltf = json!({
        "asset": {"version": "2.0", "generator": "Sproutyard Unity clip import"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": nodes,
        "buffers": [{"byteLength": 0}],
    });
    let count = channels.len();
    let clip = Clip {
        name: name.clone(),
        duration,
        channels,
    };
    let glb = glb_clips::write_clips(&glb_clips::join_glb(&gltf, &[]), &[clip], false)?;
    Ok(ClipFile {
        name,
        glb,
        duration,
        looping,
        nodes: names.len(),
        channels: count,
        baked,
        unsupported,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPIN: &str = "%YAML 1.1
%TAG !u! tag:unity3d.com,2011:
--- !u!74 &7400000
AnimationClip:
  m_Name: Spin
  m_Compressed: 0
  m_RotationCurves: []
  m_EulerCurves:
  - curve:
      serializedVersion: 2
      m_Curve:
      - serializedVersion: 3
        time: 0
        value: {x: 0, y: 0, z: 0}
        inSlope: {x: 0, y: 0, z: 0}
        outSlope: {x: 0, y: 0, z: 0}
        tangentMode: 0
        weightedMode: 0
      - serializedVersion: 3
        time: 1
        value: {x: 0, y: 90, z: 0}
        inSlope: {x: 0, y: 0, z: 0}
        outSlope: {x: 0, y: 0, z: 0}
        tangentMode: 0
        weightedMode: 0
      m_RotationOrder: 4
    path: Lid
  m_PositionCurves:
  - curve:
      serializedVersion: 2
      m_Curve:
      - serializedVersion: 3
        time: 0
        value: {x: 1, y: 0, z: 0}
        inSlope: {x: 0, y: 0, z: 0}
        outSlope: {x: 2, y: 0, z: 0}
        tangentMode: 0
        weightedMode: 0
      - serializedVersion: 3
        time: 0.5
        value: {x: 2, y: 0, z: 0}
        inSlope: {x: Infinity, y: 0, z: 0}
        outSlope: {x: 0, y: 0, z: 0}
        tangentMode: 0
        weightedMode: 0
    path: Lid/Knob
  m_ScaleCurves: []
  m_FloatCurves:
  - curve:
      m_Curve: []
    attribute: Spine Front-Back
    path:
    classID: 95
  m_PPtrCurves: []
  m_SampleRate: 30
  m_AnimationClipSettings:
    serializedVersion: 2
    m_StartTime: 0
    m_StopTime: 1
    m_LoopTime: 1
  m_Events: []
";

    #[test]
    fn a_clip_becomes_a_gltf_clip() {
        let c = convert_clip(SPIN).unwrap();
        assert_eq!(c.name, "Spin");
        assert!(c.looping);
        assert_eq!(c.nodes, 3, "root, Lid, Lid/Knob");
        assert_eq!(c.channels, 2);
        assert_eq!(c.baked, 2, "Euler curves and a stepped key are sampled");
        assert_eq!(c.unsupported.values().sum::<usize>(), 1);
        let rig = engine_assets::rig::rig_from_glb(&c.glb).unwrap();
        assert_eq!(rig.clips.len(), 1);
        assert_eq!(rig.clips[0].name, "Spin");
        // The Euler turn ends a quarter turn about Y, mirrored: (0, -sin 45, 0, cos 45).
        let rot = rig.clips[0]
            .channels
            .iter()
            .find(|ch| ch.property == Property::Rotation)
            .unwrap();
        let n = rot.values.len();
        let end = &rot.values[n - 4..];
        assert!((end[1] + std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4, "{end:?}");
        // Position is mirrored on X and held by the stepped key.
        let pos = rig.clips[0]
            .channels
            .iter()
            .find(|ch| ch.property == Property::Translation)
            .unwrap();
        assert_eq!(pos.values[0], -1.0);
    }

    #[test]
    fn hermite_keys_match_unity() {
        let k = |t: f64, v: f64, s: f64| Key {
            t,
            v: [v, 0.0, 0.0, 0.0],
            inn: [s, 0.0, 0.0, 0.0],
            out: [s, 0.0, 0.0, 0.0],
            weighted: false,
        };
        let keys = [k(0.0, 0.0, 1.0), k(1.0, 1.0, 1.0)];
        // Slope 1 at both ends of a unit line: the curve is the line.
        assert!((eval(&keys, 1, 0.25)[0] - 0.25).abs() < 1e-12);
        assert!(exact(&keys, 1));
    }

    #[test]
    fn euler_order_is_unitys() {
        // Unity's ZXY: (90, 90, 0) turns X first by 90 then Y by 90.
        let q = euler([90.0, 90.0, 0.0, 0.0], 4);
        let want = qmul(axis_angle(1, 90.0), axis_angle(0, 90.0));
        for i in 0..4 {
            assert!((q[i] - want[i]).abs() < 1e-12);
        }
    }
}
