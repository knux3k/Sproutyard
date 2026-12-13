//! The mock provider's rigged model (decision 0459): a skinned box figure with a humanoid
//! skeleton named the way auto-riggers name theirs (`mixamorig:Hips`, `LeftForeArm`, ...),
//! standing in an A pose, facing +X with its left on -Z, the shape a rigging 3D provider
//! gives back. Leg length comes from the digest. Same input, same bytes.
//!
//! Ownership, for a C reader: [`rigged_glb`] builds its vertex and index arrays in owned
//! vectors and returns the file as one owned byte vector.

use serde_json::json;

/// (name, parent, offset from the parent at rest). Rotations are all identity.
type Bone = (&'static str, Option<usize>, [f32; 3]);

fn bones(leg: f32) -> Vec<Bone> {
    let (thigh, shin) = (0.45 * leg, 0.43 * leg);
    let hips_y = 0.08 + thigh + shin + 0.06;
    let (upper, fore) = (0.28 * leg, 0.25 * leg);
    // Arms 45 degrees down from level: equal parts down and out.
    let k = std::f32::consts::FRAC_1_SQRT_2;
    let mut b: Vec<Bone> = vec![
        ("mixamorig:Hips", None, [0.0, hips_y, 0.0]),
        ("mixamorig:Spine", Some(0), [0.0, 0.1, 0.0]),
        ("mixamorig:Spine1", Some(1), [0.0, 0.12, 0.0]),
        ("mixamorig:Spine2", Some(2), [0.0, 0.12, 0.0]),
        ("mixamorig:Neck", Some(3), [0.0, 0.16, 0.0]),
        ("mixamorig:Head", Some(4), [0.0, 0.1, 0.0]),
        ("mixamorig:HeadTop_End", Some(5), [0.0, 0.22, 0.0]),
    ];
    for (side, z) in [("Left", -1.0f32), ("Right", 1.0)] {
        let s = b.len();
        b.push((bone_name(side, "Shoulder"), Some(3), [0.0, 0.12, 0.05 * z]));
        b.push((bone_name(side, "Arm"), Some(s), [0.0, 0.0, 0.12 * z]));
        b.push((
            bone_name(side, "ForeArm"),
            Some(s + 1),
            [0.0, -upper * k, upper * k * z],
        ));
        b.push((
            bone_name(side, "Hand"),
            Some(s + 2),
            [0.0, -fore * k, fore * k * z],
        ));
        b.push((bone_name(side, "HandEnd"), Some(s + 3), [0.0, -0.06, 0.06 * z]));
    }
    for (side, z) in [("Left", -1.0f32), ("Right", 1.0)] {
        let s = b.len();
        b.push((bone_name(side, "UpLeg"), Some(0), [0.0, -0.06, 0.1 * z]));
        b.push((bone_name(side, "Leg"), Some(s), [0.0, -thigh, 0.0]));
        b.push((bone_name(side, "Foot"), Some(s + 1), [0.0, -shin, 0.0]));
        b.push((bone_name(side, "ToeBase"), Some(s + 2), [0.12, -0.06, 0.0]));
        b.push((bone_name(side, "Toe_End"), Some(s + 3), [0.06, 0.0, 0.0]));
    }
    b
}

/// The fixed name of a sided bone, so `Bone` holds `&'static str` without allocating.
fn bone_name(side: &str, part: &str) -> &'static str {
    const NAMES: [(&str, &str, &str); 20] = [
        ("Left", "Shoulder", "mixamorig:LeftShoulder"),
        ("Left", "Arm", "mixamorig:LeftArm"),
        ("Left", "ForeArm", "mixamorig:LeftForeArm"),
        ("Left", "Hand", "mixamorig:LeftHand"),
        ("Left", "HandEnd", "mixamorig:LeftHandIndex4"),
        ("Right", "Shoulder", "mixamorig:RightShoulder"),
        ("Right", "Arm", "mixamorig:RightArm"),
        ("Right", "ForeArm", "mixamorig:RightForeArm"),
        ("Right", "Hand", "mixamorig:RightHand"),
        ("Right", "HandEnd", "mixamorig:RightHandIndex4"),
        ("Left", "UpLeg", "mixamorig:LeftUpLeg"),
        ("Left", "Leg", "mixamorig:LeftLeg"),
        ("Left", "Foot", "mixamorig:LeftFoot"),
        ("Left", "ToeBase", "mixamorig:LeftToeBase"),
        ("Left", "Toe_End", "mixamorig:LeftToe_End"),
        ("Right", "UpLeg", "mixamorig:RightUpLeg"),
        ("Right", "Leg", "mixamorig:RightLeg"),
        ("Right", "Foot", "mixamorig:RightFoot"),
        ("Right", "ToeBase", "mixamorig:RightToeBase"),
        ("Right", "Toe_End", "mixamorig:RightToe_End"),
    ];
    NAMES
        .iter()
        .find(|(s, p, _)| *s == side && *p == part)
        .map_or("mixamorig:Unknown", |n| n.2)
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: [f32; 3], k: f32) -> [f32; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: [f32; 3]) -> [f32; 3] {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    if l > 1e-9 {
        mul(a, 1.0 / l)
    } else {
        [0.0, 1.0, 0.0]
    }
}

/// Vertex data being built: positions, normals, joints, indices.
#[derive(Default)]
struct Mesh {
    pos: Vec<[f32; 3]>,
    nrm: Vec<[f32; 3]>,
    joint: Vec<u16>,
    idx: Vec<u32>,
}

impl Mesh {
    /// A box from `a` to `b` (its long axis), `half` wide each way, moved with joint `j`.
    fn limb(&mut self, a: [f32; 3], b: [f32; 3], half: f32, j: u16) {
        let u = unit(sub(b, a));
        let helper = if u[1].abs() > 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let v = unit(cross(u, helper));
        let w = cross(u, v);
        let c = mul(add(a, b), 0.5);
        let hl = {
            let d = sub(b, a);
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() * 0.5
        };
        let axes = [mul(u, hl), mul(v, half), mul(w, half)];
        for (k, s) in [
            (0usize, 1.0f32),
            (0, -1.0),
            (1, 1.0),
            (1, -1.0),
            (2, 1.0),
            (2, -1.0),
        ] {
            let n = mul(unit(axes[k]), s);
            let (p, q) = (axes[(k + 1) % 3], axes[(k + 2) % 3]);
            let face = add(c, mul(axes[k], s));
            let corners = [
                sub(sub(face, p), q),
                sub(add(face, p), q),
                add(add(face, p), q),
                add(sub(face, p), q),
            ];
            let base = self.pos.len() as u32;
            for corner in corners {
                self.pos.push(corner);
                self.nrm.push(n);
                self.joint.push(j);
            }
            // Wind counter-clockwise seen from outside.
            let order = if s > 0.0 {
                [0, 1, 2, 0, 2, 3]
            } else {
                [0, 2, 1, 0, 3, 2]
            };
            self.idx.extend(order.iter().map(|i| base + i));
        }
    }
}

/// A rigged humanoid GLB: `leg` scales leg and arm length (about 1), `color` is linear RGBA.
pub fn rigged_glb(leg: f32, color: [f32; 4], name: &str) -> Vec<u8> {
    let b = bones(leg);
    let mut at: Vec<[f32; 3]> = Vec::with_capacity(b.len());
    for (_, parent, off) in &b {
        let base = parent.and_then(|p| at.get(p).copied()).unwrap_or([0.0; 3]);
        at.push(add(base, *off));
    }
    let child = |i: usize| b.iter().position(|(_, p, _)| *p == Some(i));
    let mut mesh = Mesh::default();
    for i in 0..b.len() {
        let name_i = b[i].0;
        let half = if name_i.contains("Spine") || name_i.ends_with("Hips") {
            0.12
        } else if name_i.contains("Head") {
            0.1
        } else if name_i.contains("Leg") {
            0.06
        } else {
            0.045
        };
        if let Some(c) = child(i) {
            if name_i.ends_with("Shoulder") {
                continue;
            }
            mesh.limb(at[i], at[c], half, i as u16);
        }
    }
    let n = mesh.pos.len();
    let mut bin = Vec::new();
    let mut views = Vec::new();
    let mut push = |bytes: Vec<u8>, target: Option<u32>| {
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let mut v = json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len() });
        if let Some(t) = target {
            v["target"] = json!(t);
        }
        bin.extend_from_slice(&bytes);
        views.push(v);
        views.len() - 1
    };
    let flat = |v: &[[f32; 3]]| {
        v.iter()
            .flatten()
            .flat_map(|x| x.to_le_bytes())
            .collect::<Vec<u8>>()
    };
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for p in &mesh.pos {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let v_pos = push(flat(&mesh.pos), Some(34962));
    let v_nrm = push(flat(&mesh.nrm), Some(34962));
    let joints: Vec<u8> = mesh
        .joint
        .iter()
        .flat_map(|j| [*j, 0, 0, 0])
        .flat_map(|x| x.to_le_bytes())
        .collect();
    let v_jnt = push(joints, Some(34962));
    let weights: Vec<u8> = (0..n)
        .flat_map(|_| [1.0f32, 0.0, 0.0, 0.0])
        .flat_map(|x| x.to_le_bytes())
        .collect();
    let v_wgt = push(weights, Some(34962));
    let v_idx = push(
        mesh.idx.iter().flat_map(|i| i.to_le_bytes()).collect(),
        Some(34963),
    );
    // Inverse bind: rest rotations are identity, so each is a move back from the joint.
    let ibm: Vec<u8> = at
        .iter()
        .flat_map(|p| {
            [
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -p[0], -p[1], -p[2], 1.0f32,
            ]
        })
        .flat_map(|x| x.to_le_bytes())
        .collect();
    let v_ibm = push(ibm, None);
    let mesh_node = b.len();
    let mut nodes: Vec<serde_json::Value> = b
        .iter()
        .enumerate()
        .map(|(i, (bn, _, off))| {
            let kids: Vec<usize> = (0..b.len()).filter(|&c| b[c].1 == Some(i)).collect();
            let mut v = json!({ "name": bn, "translation": off });
            if !kids.is_empty() {
                v["children"] = json!(kids);
            }
            v
        })
        .collect();
    nodes.push(json!({ "name": name, "mesh": 0, "skin": 0 }));
    let doc = json!({
        "asset": { "version": "2.0", "generator": "Sproutyard mock provider (rigged)" },
        "scene": 0,
        "scenes": [{ "nodes": [mesh_node, 0] }],
        "nodes": nodes,
        "skins": [{ "name": "Armature", "joints": (0..b.len()).collect::<Vec<_>>(), "inverseBindMatrices": 5, "skeleton": 0 }],
        "meshes": [{
            "name": name,
            "primitives": [{
                "attributes": { "POSITION": 0, "NORMAL": 1, "JOINTS_0": 2, "WEIGHTS_0": 3 },
                "indices": 4,
                "material": 0
            }]
        }],
        "materials": [{
            "name": name,
            "pbrMetallicRoughness": { "baseColorFactor": color, "metallicFactor": 0.0, "roughnessFactor": 0.8 }
        }],
        "buffers": [{ "byteLength": bin.len() }],
        "bufferViews": views,
        "accessors": [
            { "bufferView": v_pos, "componentType": 5126, "count": n, "type": "VEC3", "min": lo, "max": hi },
            { "bufferView": v_nrm, "componentType": 5126, "count": n, "type": "VEC3" },
            { "bufferView": v_jnt, "componentType": 5123, "count": n, "type": "VEC4" },
            { "bufferView": v_wgt, "componentType": 5126, "count": n, "type": "VEC4" },
            { "bufferView": v_idx, "componentType": 5125, "count": mesh.idx.len(), "type": "SCALAR" },
            { "bufferView": v_ibm, "componentType": 5126, "count": b.len(), "type": "MAT4" }
        ]
    });
    engine_assets::glb_clips::join_glb(&doc, &bin)
}
