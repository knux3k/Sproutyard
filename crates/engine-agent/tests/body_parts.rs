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

fn gpu() -> Option<engine_render::Gpu> {
    match engine_render::Gpu::headless() {
        Ok(g) => Some(g),
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    }
}

/// 30 creatures in rows in front of the camera, drawn from the bake, with the part library
/// when `parts`.
fn parts_scene(dir: &Path, parts: bool) -> PathBuf {
    let at = |x: f64, y: f64, z: f64| json!({ "x": x, "y": y, "z": z });
    let place = |t: Value| json!({ "translation": t, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } });
    let copies: Vec<Value> = (0..30)
        .map(|i| {
            json!({ "position": at(-2.5 + 1.0 * (i % 6) as f64, 0.0, -2.0 - 1.2 * (i / 6) as f64),
            "yaw_degrees": 0.0, "scale": 1.0, "clip": 0, "phase": (i * 7 % 10) as f64 / 10.0, "speed": 1.0,
            "tint": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 }, "blend_clip": 0, "blend": 0.0 })
        })
        .collect();
    let mut crowd = json!({ "CrowdDraw": { "bake": "assets/creature.crowd", "near": 30.0, "mid": 60.0, "far": 0.0,
        "shadows": false, "copies": copies } });
    if parts {
        crowd["CrowdParts"] = json!({ "library": "assets/parts.parts" });
    }
    let scene = json!({ "format": "marionette.scene", "version": 1,
        "resources": { "AmbientLight": { "color": { "r": 0.6, "g": 0.7, "b": 1.0, "a": 1.0 }, "intensity": 0.4 } },
        "entities": [
            { "id": 1, "name": "camera", "components": {
                "Camera": { "clear_color": { "r": 0.55, "g": 0.68, "b": 0.85, "a": 1.0 },
                    "projection": { "Perspective": { "far": 100.0, "fov_y_degrees": 55.0, "near": 0.1 } } },
                "LookAt": { "target": at(0.0, 1.2, -4.0), "up": at(0.0, 1.0, 0.0) },
                "Transform": place(at(0.0, 2.5, 3.0)) } },
            { "id": 2, "name": "sun", "components": { "DirectionalLight": {
                "color": { "r": 1.0, "g": 0.96, "b": 0.9, "a": 1.0 }, "direction": at(-0.5, -1.0, -0.6), "illuminance": 1.1 } } },
            { "id": 3, "name": "crowd", "components": crowd }
        ] });
    let path = dir.join(format!("parts-{parts}.scene.json"));
    std::fs::write(&path, serde_json::to_string_pretty(&scene).unwrap()).unwrap();
    path
}

fn render_parts(
    gpu: &engine_render::Gpu,
    scene: &Path,
    shape: impl Fn(&mut bevy_ecs::world::World),
) -> (Vec<u8>, engine_render::RenderStats) {
    let mut sim = engine_agent::engine::load_file(scene, "parts", 1).unwrap();
    sim.run(5);
    shape(&mut sim.world);
    let mut off = engine_render::Offscreen::new(gpu, 240, 160, 4, scene.parent().unwrap().to_path_buf());
    let stats = off
        .render(gpu, &engine_render::extract(&sim.world), None)
        .unwrap();
    (off.read_pixels(gpu).unwrap(), stats)
}

#[test]
fn bodies_of_different_parts_draw_in_one_multi_draw() {
    let Some(gpu) = gpu() else { return };
    let dir = project("draw");
    let a = dir.join("assets/parts");
    write_gltf(
        &a.join("top"),
        "long",
        &[(
            "p",
            Tube {
                ys: vec![(1.0, 1), (1.05, 2), (2.8, 2)],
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
                ys: vec![(1.0, 1), (1.02, 1)],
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
        json!({ "asset": "assets/creature.gltf",
        "channels": [{ "name": "girth", "kind": "girth", "bones": ["root"], "min": 0.5, "max": 2.0 }] }),
    );
    call(
        &mut agent,
        "anim_bake_parts",
        json!({ "bake": "assets/creature.crowd", "surface": "assets/surface.gltf", "parts": "assets/parts" }),
    );
    let (model, model_stats) = render_parts(&gpu, &parts_scene(&dir, false), |_| {});
    // Every body unset: each place draws its own piece of the surface, the same shape as the
    // model, in one draw.
    let (surface, surface_stats) = render_parts(&gpu, &parts_scene(&dir, true), |_| {});
    let d = engine_render::compare::diff(&model, &surface, engine_render::compare::REFERENCE_THRESHOLD);
    println!("surface pieces against the model: {d:?}");
    if let Ok(out) = std::env::var("PARTS_DUMP") {
        std::fs::write(
            format!("{out}/model.png"),
            engine_render::assets::encode_png(240, 160, &model),
        )
        .unwrap();
        std::fs::write(
            format!("{out}/surface.png"),
            engine_render::assets::encode_png(240, 160, &surface),
        )
        .unwrap();
    }
    assert!(d.over_threshold < 0.002, "{d:?}");
    assert_eq!(
        surface_stats.draw_calls, model_stats.draw_calls,
        "{surface_stats:?} {model_stats:?}"
    );
    // Thirty bodies: a long top, a cap or the surface's own, and each a girth of its own.
    let (varied, varied_stats) = render_parts(&gpu, &parts_scene(&dir, true), |w| {
        let mut table = engine_core::spatial::BodyTable::default();
        let mut q = w.query::<&mut engine_core::spatial::CrowdDraw>();
        for mut draw in q.iter_mut(w) {
            for (i, c) in draw.copies.iter_mut().enumerate() {
                let body = i as u32 + 1;
                c.body = body;
                let mut b = engine_core::spatial::Body {
                    set: 1,
                    ..Default::default()
                };
                b.channels[0] = (i * 37 % 256) as u8;
                table.set(body, b).unwrap();
                table.set_parts(body, &[0, (i % 3) as u8]).unwrap();
            }
        }
        w.insert_resource(table);
    });
    let d = engine_render::compare::diff(&surface, &varied, engine_render::compare::REFERENCE_THRESHOLD);
    println!("varied bodies against the surface: {d:?}");
    if let Ok(out) = std::env::var("PARTS_DUMP") {
        std::fs::write(
            format!("{out}/varied.png"),
            engine_render::assets::encode_png(240, 160, &varied),
        )
        .unwrap();
    }
    assert!(d.over_threshold > 0.02, "{d:?}");
    assert_eq!(
        varied_stats.draw_calls, surface_stats.draw_calls,
        "{varied_stats:?}"
    );
    // Two places a copy: 60 part instances.
    assert_eq!(varied_stats.instances, 60, "{varied_stats:?}");
}
