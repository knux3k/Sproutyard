//! Part libraries welded to a body surface (package ANI-14, decision 0833), on a small
//! three-joint creature written by the test itself.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input)
        .unwrap_or_else(|e| panic!("{op} failed: {e}"))
}

/// A skinned tube: rings at `ys` (each with the joint its ring follows), radius `r`, closed at
/// the top when `closed`.
struct Tube {
    ys: Vec<(f32, u16)>,
    r: f32,
    closed: bool,
}

const SIDES: u32 = 12;

/// Positions, normals, joints and triangle indices of one mesh.
type Mesh = (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<[u16; 4]>, Vec<u32>);

impl Tube {
    fn mesh(&self) -> Mesh {
        let (mut p, mut n, mut j, mut idx) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for &(y, joint) in &self.ys {
            for i in 0..SIDES {
                let a = i as f32 / SIDES as f32 * std::f32::consts::TAU;
                p.push([self.r * a.cos(), y, self.r * a.sin()]);
                n.push([a.cos(), 0.0, a.sin()]);
                j.push([joint, 0, 0, 0]);
            }
        }
        for ring in 0..self.ys.len() as u32 - 1 {
            let o = ring * SIDES;
            for i in 0..SIDES {
                let (a, b) = (o + i, o + (i + 1) % SIDES);
                idx.extend([a, SIDES + a, b, b, SIDES + a, SIDES + b]);
            }
        }
        if self.closed {
            let top = p.len() as u32;
            let &(y, joint) = self.ys.last().unwrap();
            p.push([0.0, y, 0.0]);
            n.push([0.0, 1.0, 0.0]);
            j.push([joint, 0, 0, 0]);
            let o = (self.ys.len() as u32 - 1) * SIDES;
            for i in 0..SIDES {
                idx.extend([o + i, top, o + (i + 1) % SIDES]);
            }
        }
        (p, n, j, idx)
    }
}

/// Writes `name.gltf` and `name.bin`: joints root, mid (1 up) and top (1 more), one skinned
/// mesh node per `(node name, tube)` and, when `clip`, a one-second bend of `mid`.
fn write_gltf(dir: &Path, name: &str, meshes: &[(&str, Tube)], clip: bool) {
    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut push = |bin: &mut Vec<u8>, bytes: Vec<u8>, accessor: Value, target: Option<u32>| -> usize {
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let mut view = json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len() });
        if let Some(t) = target {
            view["target"] = json!(t);
        }
        bin.extend(bytes);
        views.push(view);
        let mut a = accessor;
        a["bufferView"] = json!(views.len() - 1);
        accessors.push(a);
        accessors.len() - 1
    };
    let f32s = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let mut gl_meshes = Vec::new();
    let mut nodes = vec![
        json!({ "name": "root", "children": [1] }),
        json!({ "name": "mid", "translation": [0.0, 1.0, 0.0], "children": [2] }),
        json!({ "name": "top", "translation": [0.0, 1.0, 0.0] }),
    ];
    for (node, tube) in meshes {
        let (p, n, j, idx) = tube.mesh();
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for q in &p {
            for k in 0..3 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        let count = p.len();
        let pos = push(
            &mut bin,
            f32s(&p.concat()),
            json!({ "componentType": 5126, "count": count, "type": "VEC3", "min": lo, "max": hi }),
            Some(34962),
        );
        let nrm = push(
            &mut bin,
            f32s(&n.concat()),
            json!({ "componentType": 5126, "count": count, "type": "VEC3" }),
            Some(34962),
        );
        let jb: Vec<u8> = j
            .iter()
            .flat_map(|q| q.iter().flat_map(|v| v.to_le_bytes()))
            .collect();
        let jnt = push(
            &mut bin,
            jb,
            json!({ "componentType": 5123, "count": count, "type": "VEC4" }),
            Some(34962),
        );
        let w: Vec<f32> = (0..count).flat_map(|_| [1.0, 0.0, 0.0, 0.0]).collect();
        let wts = push(
            &mut bin,
            f32s(&w),
            json!({ "componentType": 5126, "count": count, "type": "VEC4" }),
            Some(34962),
        );
        let ib: Vec<u8> = idx.iter().flat_map(|v| v.to_le_bytes()).collect();
        let ind = push(
            &mut bin,
            ib,
            json!({ "componentType": 5125, "count": idx.len(), "type": "SCALAR" }),
            Some(34963),
        );
        gl_meshes.push(json!({ "primitives": [{ "attributes": { "POSITION": pos, "NORMAL": nrm, "JOINTS_0": jnt, "WEIGHTS_0": wts }, "indices": ind }] }));
        nodes.push(json!({ "name": node, "mesh": gl_meshes.len() - 1, "skin": 0 }));
    }
    let ibm: Vec<f32> = [0.0f32, -1.0, -2.0]
        .iter()
        .flat_map(|&y| {
            [
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, y, 0.0, 1.0,
            ]
        })
        .collect();
    let ibm = push(
        &mut bin,
        f32s(&ibm),
        json!({ "componentType": 5126, "count": 3, "type": "MAT4" }),
        None,
    );
    let mut doc = json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": (0..nodes.len()).filter(|&i| i == 0 || i >= 3).collect::<Vec<_>>() }],
        "nodes": nodes,
        "meshes": gl_meshes,
        "skins": [{ "joints": [0, 1, 2], "inverseBindMatrices": ibm }],
    });
    if clip {
        let t = push(
            &mut bin,
            f32s(&[0.0, 1.0]),
            json!({ "componentType": 5126, "count": 2, "type": "SCALAR", "min": [0.0], "max": [1.0] }),
            None,
        );
        let s = (0.3f32).sin();
        let c = (0.3f32).cos();
        let r = push(
            &mut bin,
            f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, s, c]),
            json!({ "componentType": 5126, "count": 2, "type": "VEC4" }),
            None,
        );
        doc["animations"] = json!([{ "name": "bend", "samplers": [{ "input": t, "output": r }],
            "channels": [{ "sampler": 0, "target": { "node": 1, "path": "rotation" } }] }]);
    }
    doc["buffers"] = json!([{ "byteLength": bin.len(), "uri": format!("{name}.bin") }]);
    doc["bufferViews"] = json!(views);
    doc["accessors"] = json!(accessors);
    std::fs::write(dir.join(format!("{name}.bin")), &bin).unwrap();
    std::fs::write(
        dir.join(format!("{name}.gltf")),
        serde_json::to_string(&doc).unwrap(),
    )
    .unwrap();
}

fn project(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sproutyard-parts-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("assets/parts/top")).unwrap();
    std::fs::create_dir_all(dir.join("assets/parts/low")).unwrap();
    let a = dir.join("assets");
    // The creature: a tube up both bones.
    write_gltf(
        &a,
        "creature",
        &[(
            "body",
            Tube {
                ys: vec![(0.0, 0), (1.0, 1), (2.0, 2)],
                r: 0.2,
                closed: true,
            },
        )],
        true,
    );
    // Its surface: a lower piece (open at the top) and a top piece (closed), meeting at y 1.
    write_gltf(
        &a,
        "surface",
        &[
            (
                "low",
                Tube {
                    ys: vec![(0.0, 0), (1.0, 1)],
                    r: 0.2,
                    closed: false,
                },
            ),
            (
                "top",
                Tube {
                    ys: vec![(1.0, 1), (2.0, 2)],
                    r: 0.2,
                    closed: true,
                },
            ),
        ],
        false,
    );
    dir
}

#[test]
fn parts_weld_to_their_places_and_a_part_off_its_edge_is_named() {
    let dir = project("weld");
    let a = dir.join("assets/parts");
    // Two variants of the top: long, and a cap. Both start 1 mm off the surface's edge.
    write_gltf(
        &a.join("top"),
        "long",
        &[(
            "p",
            Tube {
                ys: vec![(1.001, 1), (1.02, 2), (2.6, 2)],
                r: 0.2,
                closed: true,
            },
        )],
        false,
    );
    write_gltf(
        &a.join("top"),
        "none",
        &[(
            "p",
            Tube {
                ys: vec![(1.0, 1), (1.05, 1)],
                r: 0.2,
                closed: true,
            },
        )],
        false,
    );
    let mut agent = Agent::new(dir.clone(), false);
    call(
        &mut agent,
        "anim_bake_crowd",
        json!({ "asset": "assets/creature.gltf" }),
    );
    let r = call(
        &mut agent,
        "anim_bake_parts",
        json!({ "bake": "assets/creature.crowd", "surface": "assets/surface.gltf", "parts": "assets/parts" }),
    );
    assert_eq!(r["file"], "assets/parts.parts");
    assert_eq!(r["places"][1]["place"], "top");
    assert_eq!(r["places"][1]["variants"], json!(["long", "none"]));
    let gap = r["places"][1]["gap"].as_f64().unwrap();
    assert!((gap - 0.001).abs() < 1e-4, "{r}");
    let lib = engine_assets::parts::PartLibrary::from_bytes(
        &std::fs::read(dir.join("assets/parts.parts")).unwrap(),
    )
    .unwrap();
    assert_eq!(lib.bake, "creature.crowd");
    // Every welded edge vertex sits exactly on a surface vertex and shades with its normal.
    let top = &lib.places[1];
    let long = &top.variants[0].mesh;
    for v in engine_assets::parts::open_edge_vertices(long) {
        let p = long.positions[v as usize];
        let s = top
            .surface
            .positions
            .iter()
            .position(|q| *q == p)
            .expect("an edge vertex is a surface vertex");
        assert_eq!(long.normals[v as usize], top.surface.normals[s]);
        assert_eq!(long.joints[v as usize], top.surface.joints[s]);
    }
    // A part 5 cm off its place is refused with its name, and nothing is written.
    write_gltf(
        &a.join("low"),
        "short",
        &[(
            "p",
            Tube {
                ys: vec![(1.05, 1), (1.5, 2)],
                r: 0.2,
                closed: true,
            },
        )],
        false,
    );
    let e = agent
        .call("anim_bake_parts", json!({ "bake": "assets/creature.crowd", "surface": "assets/surface.gltf", "parts": "assets/parts", "out": "x.parts" }))
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("anim.parts") && e.contains("low/short") && e.contains("tolerance"),
        "{e}"
    );
    assert!(!dir.join("x.parts").exists());
}
