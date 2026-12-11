//! Writes `examples/assets/hand.glb`: a self-made, rigged test hand (CC0, no outside source)
//! for hand poses (decision 0467). The wrist sits at the origin, the fingers point up (+y) and
//! the palm faces +z, so fingers curl toward +z by turning about +x. Each finger has three bones
//! and a tip node. Still clips (one key each): `open`, `fist`, `point`, `pinch`, `grip_ball`,
//! `grip_handle`. The grips close tighter than any real grip, so what stops the fingers round a
//! held thing is its collider, not the clip.
//!
//! Run: `cargo run -p engine-anim --example make_hand -- examples/assets/hand.glb`.
//! The output is byte-identical every run.

use serde_json::{Value, json};
use std::f32::consts::PI;

struct Bone {
    name: String,
    parent: Option<usize>,
    offset: [f32; 3],
}

/// Fingers: name, knuckle offset from the wrist, three bone lengths, tip length.
const FINGERS: [(&str, [f32; 3], [f32; 3], f32); 5] = [
    ("thumb", [0.034, 0.022, 0.012], [0.032, 0.028, 0.0], 0.022),
    ("index", [0.027, 0.09, 0.0], [0.042, 0.026, 0.0], 0.022),
    ("middle", [0.009, 0.094, 0.0], [0.046, 0.029, 0.0], 0.024),
    ("ring", [-0.009, 0.09, 0.0], [0.043, 0.027, 0.0], 0.022),
    ("little", [-0.026, 0.082, 0.0], [0.034, 0.021, 0.0], 0.019),
];

fn bones() -> Vec<Bone> {
    let mut v = vec![Bone {
        name: "wrist".into(),
        parent: None,
        offset: [0.0; 3],
    }];
    for (name, knuckle, lens, tip) in FINGERS {
        let thumb = name == "thumb";
        let first = v.len();
        v.push(Bone {
            name: format!("{name}_1"),
            parent: Some(0),
            offset: knuckle,
        });
        // The thumb's bones lean out (+x) as they go up.
        let step = |l: f32| if thumb { [l * 0.35, l, 0.0] } else { [0.0, l, 0.0] };
        v.push(Bone {
            name: format!("{name}_2"),
            parent: Some(first),
            offset: step(lens[0]),
        });
        v.push(Bone {
            name: format!("{name}_3"),
            parent: Some(first + 1),
            offset: step(lens[1]),
        });
        v.push(Bone {
            name: format!("{name}_tip"),
            parent: Some(first + 2),
            offset: step(tip),
        });
    }
    v
}

fn rest_position(b: &[Bone], i: usize) -> [f32; 3] {
    let p = b[i].parent.map_or([0.0; 3], |p| rest_position(b, p));
    [
        p[0] + b[i].offset[0],
        p[1] + b[i].offset[1],
        p[2] + b[i].offset[2],
    ]
}

#[derive(Default)]
struct Mesh {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    joints: Vec<[u16; 4]>,
    weights: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn norm(a: [f32; 3]) -> [f32; 3] {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    [a[0] / l, a[1] / l, a[2] / l]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// A closed tube from `a` to `b` skinned to `bone` (blending into `parent` near `a`), its
/// depth (z) scaled by `flat`.
#[allow(clippy::too_many_arguments)]
fn tube(
    m: &mut Mesh,
    a: [f32; 3],
    b: [f32; 3],
    bone: usize,
    parent: Option<usize>,
    r0: f32,
    r1: f32,
    flat: f32,
) {
    const SIDES: u32 = 10;
    const RINGS: u32 = 4;
    let axis = norm(sub(b, a));
    let helper = if axis[2].abs() > 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let u = norm(cross(axis, helper));
    let v = cross(axis, u);
    let d = sub(b, a);
    let skin = |t: f32| -> ([u16; 4], [f32; 4]) {
        match parent {
            Some(p) if t < 0.3 => {
                let w = 0.5 + t / 0.6;
                ([bone as u16, p as u16, 0, 0], [w, 1.0 - w, 0.0, 0.0])
            }
            _ => ([bone as u16, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        }
    };
    let base = m.positions.len() as u32;
    for r in 0..=RINGS {
        let t = r as f32 / RINGS as f32;
        let rad = r0 + (r1 - r0) * t;
        let c = [a[0] + d[0] * t, a[1] + d[1] * t, a[2] + d[2] * t];
        let (j, w) = skin(t);
        for s in 0..SIDES {
            let ang = s as f32 / SIDES as f32 * 2.0 * PI;
            let (co, si) = (ang.cos(), ang.sin());
            let n = [
                u[0] * co + v[0] * si,
                u[1] * co + v[1] * si,
                u[2] * co + v[2] * si,
            ];
            m.positions
                .push([c[0] + n[0] * rad, c[1] + n[1] * rad, c[2] + n[2] * rad * flat]);
            m.normals.push(norm([n[0] * flat, n[1] * flat, n[2]]));
            m.joints.push(j);
            m.weights.push(w);
        }
    }
    for r in 0..RINGS {
        for s in 0..SIDES {
            let i0 = base + r * SIDES + s;
            let i1 = base + r * SIDES + (s + 1) % SIDES;
            m.indices
                .extend_from_slice(&[i0, i1, i1 + SIDES, i0, i1 + SIDES, i0 + SIDES]);
        }
    }
    for (ring, t, dir) in [(0, 0.0, -1.0f32), (RINGS, 1.0, 1.0)] {
        let c = m.positions.len() as u32;
        let (j, w) = skin(t);
        m.positions
            .push([a[0] + d[0] * t, a[1] + d[1] * t, a[2] + d[2] * t]);
        m.normals.push(axis.map(|x| x * dir));
        m.joints.push(j);
        m.weights.push(w);
        for s in 0..SIDES {
            let i0 = base + ring * SIDES + s;
            let i1 = base + ring * SIDES + (s + 1) % SIDES;
            if dir < 0.0 {
                m.indices.extend_from_slice(&[c, i1, i0]);
            } else {
                m.indices.extend_from_slice(&[c, i0, i1]);
            }
        }
    }
}

fn quat(axis: [f32; 3], degrees: f32) -> [f32; 4] {
    let h = degrees.to_radians() * 0.5;
    let a = norm(axis);
    [a[0] * h.sin(), a[1] * h.sin(), a[2] * h.sin(), h.cos()]
}

fn qmul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

struct Bin {
    data: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Bin {
    fn push(
        &mut self,
        bytes: &[u8],
        count: usize,
        ctype: u32,
        ty: &str,
        extra: Value,
        target: Option<u32>,
    ) -> usize {
        while !self.data.len().is_multiple_of(4) {
            self.data.push(0);
        }
        let mut view = json!({ "buffer": 0, "byteOffset": self.data.len(), "byteLength": bytes.len() });
        if let Some(t) = target {
            view["target"] = json!(t);
        }
        self.data.extend_from_slice(bytes);
        self.views.push(view);
        let mut acc =
            json!({ "bufferView": self.views.len() - 1, "componentType": ctype, "count": count, "type": ty });
        if let (Value::Object(a), Value::Object(e)) = (&mut acc, extra) {
            a.extend(e);
        }
        self.accessors.push(acc);
        self.accessors.len() - 1
    }
    fn f32s(&mut self, v: &[f32], width: usize, ty: &str, min_max: bool, target: Option<u32>) -> usize {
        let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        let extra = if min_max {
            let mut min = vec![f32::MAX; width];
            let mut max = vec![f32::MIN; width];
            for c in v.chunks(width) {
                for k in 0..width {
                    min[k] = min[k].min(c[k]);
                    max[k] = max[k].max(c[k]);
                }
            }
            json!({ "min": min, "max": max })
        } else {
            json!({})
        };
        self.push(&bytes, v.len() / width, 5126, ty, extra, target)
    }
}

/// A still pose: per finger, the curl of its three bones in degrees (about +x), and for the
/// thumb a turn across the palm (about +z) on its first bone.
struct Shape {
    name: &'static str,
    /// thumb, index, middle, ring, little.
    curls: [[f32; 3]; 5],
    thumb_across: f32,
}

const SHAPES: [Shape; 6] = [
    Shape {
        name: "open",
        curls: [
            [0.0, 5.0, 5.0],
            [5.0, 5.0, 5.0],
            [5.0, 5.0, 5.0],
            [5.0, 5.0, 5.0],
            [5.0, 5.0, 5.0],
        ],
        thumb_across: 0.0,
    },
    Shape {
        name: "fist",
        curls: [
            [20.0, 40.0, 30.0],
            [90.0, 100.0, 70.0],
            [90.0, 100.0, 70.0],
            [90.0, 100.0, 70.0],
            [90.0, 100.0, 70.0],
        ],
        thumb_across: 35.0,
    },
    Shape {
        name: "point",
        curls: [
            [20.0, 40.0, 30.0],
            [0.0, 0.0, 0.0],
            [90.0, 100.0, 70.0],
            [90.0, 100.0, 70.0],
            [90.0, 100.0, 70.0],
        ],
        thumb_across: 35.0,
    },
    Shape {
        name: "pinch",
        curls: [
            [30.0, 25.0, 20.0],
            [35.0, 40.0, 30.0],
            [15.0, 15.0, 10.0],
            [15.0, 15.0, 10.0],
            [15.0, 15.0, 10.0],
        ],
        thumb_across: 25.0,
    },
    Shape {
        name: "grip_ball",
        curls: [
            [45.0, 35.0, 30.0],
            [70.0, 90.0, 80.0],
            [70.0, 90.0, 80.0],
            [70.0, 90.0, 80.0],
            [70.0, 90.0, 80.0],
        ],
        thumb_across: 30.0,
    },
    Shape {
        name: "grip_handle",
        curls: [
            [35.0, 50.0, 40.0],
            [95.0, 110.0, 90.0],
            [95.0, 110.0, 90.0],
            [95.0, 110.0, 90.0],
            [95.0, 110.0, 90.0],
        ],
        thumb_across: 45.0,
    },
];

fn main() {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "examples/assets/hand.glb".into());
    let b = bones();
    let at = |i: usize| rest_position(&b, i);
    let mut mesh = Mesh::default();
    // Palm: a flattened tube from the wrist to the knuckles.
    tube(
        &mut mesh,
        [0.0, -0.03, 0.0],
        [0.0, 0.088, 0.0],
        0,
        None,
        0.035,
        0.038,
        0.45,
    );
    for (k, (name, ..)) in FINGERS.iter().enumerate() {
        let first = 1 + k * 4;
        let r = if *name == "thumb" { 0.011 } else { 0.0095 };
        for j in 0..3 {
            let parent = if j == 0 { Some(0) } else { Some(first + j - 1) };
            tube(
                &mut mesh,
                at(first + j),
                at(first + j + 1),
                first + j,
                parent,
                r,
                r * 0.92,
                1.0,
            );
        }
    }

    let mut bin = Bin {
        data: Vec::new(),
        views: Vec::new(),
        accessors: Vec::new(),
    };
    let pos = bin.f32s(&mesh.positions.concat(), 3, "VEC3", true, Some(34962));
    let nrm = bin.f32s(&mesh.normals.concat(), 3, "VEC3", false, Some(34962));
    let jb: Vec<u8> = mesh
        .joints
        .iter()
        .flatten()
        .flat_map(|j| j.to_le_bytes())
        .collect();
    let jnt = bin.push(&jb, mesh.joints.len(), 5123, "VEC4", json!({}), Some(34962));
    let wgt = bin.f32s(&mesh.weights.concat(), 4, "VEC4", false, Some(34962));
    let ib: Vec<u8> = mesh.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
    let idx = bin.push(&ib, mesh.indices.len(), 5125, "SCALAR", json!({}), Some(34963));
    // The rest pose has no rotations, so each inverse bind matrix is a translation.
    let ibm: Vec<f32> = (0..b.len())
        .flat_map(|i| {
            let t = at(i);
            [
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -t[0], -t[1], -t[2], 1.0,
            ]
        })
        .collect();
    let ibm_acc = bin.f32s(&ibm, 16, "MAT4", false, None);

    let mut nodes: Vec<Value> = b
        .iter()
        .enumerate()
        .map(|(i, bone)| {
            let children: Vec<usize> = b
                .iter()
                .enumerate()
                .filter(|(_, c)| c.parent == Some(i))
                .map(|(j, _)| j)
                .collect();
            let mut n = json!({ "name": bone.name, "translation": bone.offset });
            if !children.is_empty() {
                n["children"] = json!(children);
            }
            n
        })
        .collect();
    let mesh_node = nodes.len();
    nodes.push(json!({ "name": "hand", "mesh": 0, "skin": 0 }));

    let time = bin.f32s(&[0.0], 1, "SCALAR", true, None);
    let mut animations = Vec::new();
    for shape in &SHAPES {
        let mut samplers = Vec::new();
        let mut channels = Vec::new();
        for (k, curls) in shape.curls.iter().enumerate() {
            for (j, deg) in curls.iter().enumerate() {
                let mut q = quat([1.0, 0.0, 0.0], *deg);
                if k == 0 && j == 0 {
                    q = qmul(quat([0.0, 0.0, 1.0], shape.thumb_across), q);
                }
                let output = bin.f32s(&q, 4, "VEC4", false, None);
                samplers.push(json!({ "input": time, "output": output, "interpolation": "LINEAR" }));
                channels.push(json!({ "sampler": samplers.len() - 1, "target": { "node": 1 + k * 4 + j, "path": "rotation" } }));
            }
        }
        animations.push(json!({ "name": shape.name, "samplers": samplers, "channels": channels }));
    }

    let gltf = json!({
        "asset": { "version": "2.0", "generator": "sproutyard make_hand example", "copyright": "CC0-1.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0, mesh_node] }],
        "nodes": nodes,
        "meshes": [{ "name": "hand", "primitives": [{ "attributes": { "POSITION": pos, "NORMAL": nrm, "JOINTS_0": jnt, "WEIGHTS_0": wgt }, "indices": idx, "material": 0 }] }],
        "skins": [{ "name": "hand", "joints": (0..b.len()).collect::<Vec<_>>(), "inverseBindMatrices": ibm_acc, "skeleton": 0 }],
        "materials": [{ "name": "skin", "pbrMetallicRoughness": { "baseColorFactor": [0.93, 0.62, 0.42, 1.0], "metallicFactor": 0.0, "roughnessFactor": 0.7 } }],
        "animations": animations,
        "accessors": bin.accessors,
        "bufferViews": bin.views,
        "buffers": [{ "byteLength": bin.data.len() }],
    });

    let mut json_bytes = serde_json::to_vec(&gltf).expect("serializes");
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(b' ');
    }
    let mut data = bin.data;
    while !data.len().is_multiple_of(4) {
        data.push(0);
    }
    let total = 12 + 8 + json_bytes.len() + 8 + data.len();
    let mut glb = Vec::with_capacity(total);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total as u32).to_le_bytes());
    glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"JSON");
    glb.extend_from_slice(&json_bytes);
    glb.extend_from_slice(&(data.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"BIN\0");
    glb.extend_from_slice(&data);
    std::fs::write(&out, glb).expect("writes the output file");
    println!("wrote {out}");
}
