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
/// mesh node per `(node name, tube)` and, when `clip`, a one-second bend of `mid` and a clip that
/// lies down.
fn write_gltf(dir: &Path, name: &str, meshes: &[(&str, Tube)], clip: bool) {
    write_painted(dir, name, meshes, clip, &[]);
}

/// [`write_gltf`] with glTF material `materials[i]` on mesh `i` (none past the list); a
/// material naming texture 0 reads `stripes.png` beside the file.
fn write_painted(dir: &Path, name: &str, meshes: &[(&str, Tube)], clip: bool, materials: &[Value]) {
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
        // Around the tube in u (0 to 11/12), up it in v (0.1 to 0.6, clear of the edges a
        // repeating sampler would blend with the other side).
        let uv: Vec<f32> = p
            .iter()
            .enumerate()
            .flat_map(|(i, q)| [(i as u32 % SIDES) as f32 / SIDES as f32, 0.1 + q[1] * 0.25])
            .collect();
        let tex = push(
            &mut bin,
            f32s(&uv),
            json!({ "componentType": 5126, "count": count, "type": "VEC2" }),
            Some(34962),
        );
        let ib: Vec<u8> = idx.iter().flat_map(|v| v.to_le_bytes()).collect();
        let ind = push(
            &mut bin,
            ib,
            json!({ "componentType": 5125, "count": idx.len(), "type": "SCALAR" }),
            Some(34963),
        );
        let mut prim = json!({ "attributes": { "POSITION": pos, "NORMAL": nrm, "TEXCOORD_0": tex, "JOINTS_0": jnt, "WEIGHTS_0": wts }, "indices": ind });
        if gl_meshes.len() < materials.len() {
            prim["material"] = json!(gl_meshes.len());
        }
        gl_meshes.push(json!({ "primitives": [prim] }));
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
        // The whole creature on its side, head toward +X.
        let q = std::f32::consts::FRAC_1_SQRT_2;
        let down = push(
            &mut bin,
            f32s(&[0.0, 0.0, -q, q, 0.0, 0.0, -q, q]),
            json!({ "componentType": 5126, "count": 2, "type": "VEC4" }),
            None,
        );
        doc["animations"] = json!([{ "name": "bend", "samplers": [{ "input": t, "output": r }],
            "channels": [{ "sampler": 0, "target": { "node": 1, "path": "rotation" } }] },
            { "name": "lying", "samplers": [{ "input": t, "output": down }],
            "channels": [{ "sampler": 0, "target": { "node": 0, "path": "rotation" } }] }]);
    }
    if !materials.is_empty() {
        doc["materials"] = json!(materials.iter().take(meshes.len()).collect::<Vec<_>>());
        doc["images"] = json!([{ "uri": "stripes.png" }]);
        doc["textures"] = json!([{ "source": 0 }]);
        // Yellow up to a quarter of v, purple above: bands up the tube, the same all round,
        // so the tube's seam (where u wraps) samples nothing else.
        let px: Vec<u8> = (0..256)
            .flat_map(|i| {
                if i < 64 {
                    [230, 200, 40, 255]
                } else {
                    [120, 40, 160, 255]
                }
            })
            .collect();
        std::fs::write(dir.join("stripes.png"), engine_assets::encode_png(16, 16, &px)).unwrap();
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
    scene_of(dir, parts, "creature")
}

/// [`parts_scene`] drawing bake `assets/{bake}.crowd`.
fn scene_of(dir: &Path, parts: bool, bake: &str) -> PathBuf {
    let at = |x: f64, y: f64, z: f64| json!({ "x": x, "y": y, "z": z });
    let place = |t: Value| json!({ "translation": t, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } });
    let copies: Vec<Value> = (0..30)
        .map(|i| {
            json!({ "position": at(-2.5 + 1.0 * (i % 6) as f64, 0.0, -2.0 - 1.2 * (i / 6) as f64),
            "yaw_degrees": 0.0, "scale": 1.0, "clip": 0, "phase": (i * 7 % 10) as f64 / 10.0, "speed": 1.0,
            "tint": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 }, "blend_clip": 0, "blend": 0.0 })
        })
        .collect();
    let mut crowd = json!({ "CrowdDraw": { "bake": format!("assets/{bake}.crowd"), "near": 30.0, "mid": 60.0, "far": 0.0,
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
    let path = dir.join(format!("parts-{parts}-{bake}.scene.json"));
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

/// Sets every copy's body to `bytes` (bodies 1 to 30, plain shape).
fn every_body(bytes: &'static [u8]) -> impl Fn(&mut bevy_ecs::world::World) {
    move |w| {
        let mut table = engine_core::spatial::BodyTable::default();
        let mut q = w.query::<&mut engine_core::spatial::CrowdDraw>();
        for mut draw in q.iter_mut(w) {
            for (i, c) in draw.copies.iter_mut().enumerate() {
                c.body = i as u32 + 1;
                table.set(c.body, engine_core::spatial::Body::default()).unwrap();
                table.set_parts(c.body, bytes).unwrap();
            }
        }
        w.insert_resource(table);
    }
}

/// Every copy in clip 1 (lying), with the parts of `bytes` when there are any.
fn lie_down(bytes: &'static [u8]) -> impl Fn(&mut bevy_ecs::world::World) {
    move |w| {
        if !bytes.is_empty() {
            every_body(bytes)(w);
        }
        let mut q = w.query::<&mut engine_core::spatial::CrowdDraw>();
        for mut draw in q.iter_mut(w) {
            for c in &mut draw.copies {
                c.clip = 1;
            }
        }
    }
}

#[test]
fn a_cut_limb_and_a_worn_part_draw_as_whole_models_do() {
    let Some(gpu) = gpu() else { return };
    let dir = project("cut");
    let a = dir.join("assets");
    // The lower piece's cap: the creature ends at its middle joint.
    let stump = || Tube {
        ys: vec![(0.0, 0), (1.0, 1)],
        r: 0.2,
        closed: true,
    };
    // A sleeve over the lower piece, 5 cm out.
    let sleeve = || Tube {
        ys: vec![(0.1, 0), (0.9, 1)],
        r: 0.25,
        closed: false,
    };
    let body = || Tube {
        ys: vec![(0.0, 0), (1.0, 1), (2.0, 2)],
        r: 0.2,
        closed: true,
    };
    write_gltf(&a.join("parts/low"), "none", &[("p", stump())], false);
    std::fs::create_dir_all(a.join("parts/@over/low")).unwrap();
    write_gltf(&a.join("parts/@over/low"), "sleeve", &[("p", sleeve())], false);
    // Whole models of the same skeleton, to compare against.
    write_gltf(&a, "stump", &[("body", stump())], true);
    write_gltf(&a, "coated", &[("body", body()), ("sleeve", sleeve())], true);
    write_gltf(
        &a,
        "stump-coated",
        &[("body", stump()), ("sleeve", sleeve())],
        true,
    );
    let mut agent = Agent::new(dir.clone(), false);
    // The creature's bake has a body (a channel left at its neutral value), so parts draw on it.
    call(
        &mut agent,
        "anim_bake_crowd",
        json!({ "asset": "assets/creature.gltf",
        "channels": [{ "name": "girth", "kind": "girth", "bones": ["root"], "min": 0.5, "max": 2.0 }] }),
    );
    for m in ["stump", "coated", "stump-coated"] {
        call(
            &mut agent,
            "anim_bake_crowd",
            json!({ "asset": format!("assets/{m}.gltf") }),
        );
    }
    let r = call(
        &mut agent,
        "anim_bake_parts",
        json!({ "bake": "assets/creature.crowd", "surface": "assets/surface.gltf", "parts": "assets/parts" }),
    );
    // The top is past the lower piece on the chain; the sleeve is on the over layer.
    assert_eq!(r["places"][0]["place"], "low", "{r}");
    assert_eq!(r["places"][0]["past"], json!(["top"]), "{r}");
    assert_eq!(r["places"][0]["over"], json!(["sleeve"]), "{r}");
    // Places low and top, then the under and over layers: cap at low, nothing at top.
    let cases: [(&str, &'static [u8], u32); 3] = [
        ("stump", &[1, 255], 30),
        ("coated", &[0, 0, 0, 0, 1, 0], 90),
        ("stump-coated", &[1, 255, 0, 0, 1, 0], 60),
    ];
    for (model, bytes, instances) in cases {
        let (want, want_stats) = render_parts(&gpu, &scene_of(&dir, false, model), |_| {});
        let (got, got_stats) = render_parts(&gpu, &parts_scene(&dir, true), every_body(bytes));
        let d = engine_render::compare::diff(&want, &got, engine_render::compare::REFERENCE_THRESHOLD);
        println!("{model}: parts against the whole model: {d:?}, {got_stats:?}");
        if let Ok(out) = std::env::var("PARTS_DUMP") {
            for (tag, px) in [("want", &want), ("got", &got)] {
                std::fs::write(
                    format!("{out}/{model}-{tag}.png"),
                    engine_render::assets::encode_png(240, 160, px),
                )
                .unwrap();
            }
        }
        assert!(d.over_threshold < 0.002, "{model}: {d:?}");
        // The same in a clip that lies down (decision 0953).
        let (flat, _) = render_parts(&gpu, &scene_of(&dir, false, model), lie_down(&[]));
        let (laid, laid_stats) = render_parts(&gpu, &parts_scene(&dir, true), lie_down(bytes));
        let d = engine_render::compare::diff(&flat, &laid, engine_render::compare::REFERENCE_THRESHOLD);
        println!("{model}, lying: parts against the whole model: {d:?}");
        assert!(d.over_threshold < 0.002, "{model}, lying: {d:?}");
        assert_eq!(laid_stats.draw_calls, got_stats.draw_calls, "{model}, lying");
        let moved = engine_render::compare::diff(&got, &laid, engine_render::compare::REFERENCE_THRESHOLD);
        assert!(moved.over_threshold > 0.05, "{model} lies down: {moved:?}");
        assert_eq!(got_stats.instances, instances, "{model}: {got_stats:?}");
        assert!(
            got_stats.draw_calls <= want_stats.draw_calls,
            "{model}: {got_stats:?} {want_stats:?}"
        );
    }
}

#[test]
fn parts_of_different_materials_draw_from_one_atlas_as_whole_models_do() {
    let Some(gpu) = gpu() else { return };
    let dir = project("atlas");
    let a = dir.join("assets");
    let striped =
        json!({ "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 }, "roughnessFactor": 0.8 } });
    let red = json!({ "pbrMetallicRoughness": { "baseColorFactor": [0.8, 0.1, 0.1, 1.0], "metallicFactor": 0.6, "roughnessFactor": 0.3 } });
    let glowing = json!({ "emissiveFactor": [1.0, 0.5, 0.0] });
    let low = || Tube {
        ys: vec![(0.0, 0), (1.0, 1)],
        r: 0.2,
        closed: false,
    };
    let top = || Tube {
        ys: vec![(1.0, 1), (2.0, 2)],
        r: 0.2,
        closed: true,
    };
    // The surface painted: striped low piece, red top. The whole model painted the same.
    write_painted(
        &a,
        "surface",
        &[("low", low()), ("top", top())],
        false,
        &[striped.clone(), red.clone()],
    );
    write_painted(
        &a,
        "painted",
        &[("low", low()), ("top", top())],
        true,
        &[striped, red],
    );
    write_painted(&a.join("parts/top"), "lamp", &[("p", top())], false, &[glowing]);
    let mut agent = Agent::new(dir.clone(), false);
    call(
        &mut agent,
        "anim_bake_crowd",
        json!({ "asset": "assets/creature.gltf",
        "channels": [{ "name": "girth", "kind": "girth", "bones": ["root"], "min": 0.5, "max": 2.0 }] }),
    );
    call(
        &mut agent,
        "anim_bake_crowd",
        json!({ "asset": "assets/painted.gltf" }),
    );
    let r = call(
        &mut agent,
        "anim_bake_parts",
        json!({ "bake": "assets/creature.crowd", "surface": "assets/surface.gltf", "parts": "assets/parts", "atlas": 64 }),
    );
    assert_eq!(r["atlas"], 64, "{r}");
    assert_eq!(r["slots"], json!(["opaque", "opaque, glowing"]), "{r}");
    let (want, want_stats) = render_parts(&gpu, &scene_of(&dir, false, "painted"), |_| {});
    let (got, got_stats) = render_parts(&gpu, &parts_scene(&dir, true), every_body(&[0, 0]));
    let d = engine_render::compare::diff(&want, &got, engine_render::compare::REFERENCE_THRESHOLD);
    println!("painted surface against the painted model: {d:?}, {got_stats:?} {want_stats:?}");
    if let Ok(out) = std::env::var("PARTS_DUMP") {
        for (tag, px) in [("want", &want), ("got", &got)] {
            std::fs::write(
                format!("{out}/painted-{tag}.png"),
                engine_render::assets::encode_png(240, 160, px),
            )
            .unwrap();
        }
    }
    assert!(d.over_threshold < 0.002, "{d:?}");
    // Two materials, one slot: one multi-draw, where the model draws one per part.
    assert!(
        got_stats.draw_calls < want_stats.draw_calls,
        "{got_stats:?} {want_stats:?}"
    );
    // The lamp top glows: a second slot, one more multi-draw, and a brighter image.
    let (lit, lit_stats) = render_parts(&gpu, &parts_scene(&dir, true), every_body(&[0, 1]));
    assert_eq!(lit_stats.draw_calls, got_stats.draw_calls + 1, "{lit_stats:?}");
    let sum = |px: &[u8]| px.iter().map(|&b| u64::from(b)).sum::<u64>();
    assert!(sum(&lit) > sum(&got), "the glowing tops add light");
}

/// [`parts_scene`] with its copies past `near`, so they draw at mid, from middle library
/// `mid` when there is one.
fn mid_scene(dir: &Path, bake: &str, parts: bool, near: f64, mid: Option<&str>) -> PathBuf {
    let path = scene_of(dir, parts, bake);
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let crowd = &mut doc["entities"][2]["components"];
    crowd["CrowdDraw"]["near"] = json!(near);
    if let Some(m) = mid {
        crowd["CrowdMidParts"] = json!({ "library": m });
    }
    let path = dir.join(format!("mid-{bake}-{near}-{}.scene.json", mid.is_some()));
    std::fs::write(&path, doc.to_string()).unwrap();
    path
}

/// [`every_body`] with a row for the middle library too.
fn both_rows(bytes: &'static [u8], mid: &'static [u8]) -> impl Fn(&mut bevy_ecs::world::World) {
    move |w| {
        every_body(bytes)(w);
        let mut table = w.resource_mut::<engine_core::spatial::BodyTable>();
        for i in 1..=30 {
            table.set_mid_parts(i, mid).unwrap();
        }
    }
}

#[test]
fn a_middle_library_draws_between_near_and_mid_and_keeps_limbs_ended() {
    let Some(gpu) = gpu() else { return };
    let dir = project("middle");
    let a = dir.join("assets");
    let stump = || Tube {
        ys: vec![(0.0, 0), (1.0, 1)],
        r: 0.2,
        closed: true,
    };
    let body = || Tube {
        ys: vec![(0.0, 0), (1.0, 1), (2.0, 2)],
        r: 0.2,
        closed: true,
    };
    let sleeve = || Tube {
        ys: vec![(0.1, 0), (0.9, 1)],
        r: 0.25,
        closed: false,
    };
    // A piece the simplifier would take, were it to run: eight straight rings of 24 triangles
    // and a top of 12.
    let fine = Tube {
        ys: (0..9).map(|i| (i as f32 * 0.25, (i / 4) as u16)).collect(),
        r: 0.2,
        closed: true,
    };
    write_gltf(&a.join("parts/low"), "none_a", &[("p", stump())], false);
    write_gltf(&a, "coated", &[("body", body()), ("sleeve", sleeve())], true);
    write_gltf(&a, "stump", &[("body", stump())], true);
    // The middle library: the whole creature is one place, with a stump of its own.
    write_gltf(&a, "surface-mid", &[("all", body())], false);
    std::fs::create_dir_all(a.join("parts-mid/all")).unwrap();
    write_gltf(&a.join("parts-mid/all"), "fine", &[("p", fine)], false);
    write_gltf(&a.join("parts-mid/all"), "stump", &[("p", stump())], false);
    std::fs::create_dir_all(a.join("parts-mid/@over/all")).unwrap();
    write_gltf(
        &a.join("parts-mid/@over/all"),
        "sleeve",
        &[("p", sleeve())],
        false,
    );
    let mut agent = Agent::new(dir.clone(), false);
    call(
        &mut agent,
        "anim_bake_crowd",
        json!({ "asset": "assets/creature.gltf",
        "channels": [{ "name": "girth", "kind": "girth", "bones": ["root"], "min": 0.5, "max": 2.0 }] }),
    );
    for m in ["stump", "coated"] {
        call(
            &mut agent,
            "anim_bake_crowd",
            json!({ "asset": format!("assets/{m}.gltf") }),
        );
    }
    // `large` past every part: none is large, yet the cap and the middle pieces must draw.
    for tag in ["", "-mid"] {
        call(
            &mut agent,
            "anim_bake_parts",
            json!({ "bake": "assets/creature.crowd", "surface": format!("assets/surface{tag}.gltf"),
                "parts": format!("assets/parts{tag}"), "out": format!("assets/parts{tag}.parts"), "large": 10.0 }),
        );
    }
    let library = Some("assets/parts-mid.parts");
    let same = |a: &[u8], b: &[u8]| {
        engine_render::compare::diff(a, b, engine_render::compare::REFERENCE_THRESHOLD).over_threshold < 0.002
    };
    let whole = render_parts(&gpu, &mid_scene(&dir, "creature", false, 0.1, None), |_| {});
    let short = render_parts(&gpu, &mid_scene(&dir, "stump", false, 0.1, None), |_| {});
    let coated = render_parts(&gpu, &mid_scene(&dir, "coated", false, 0.1, None), |_| {});
    let nothing = render_parts(
        &gpu,
        &mid_scene(&dir, "creature", true, 0.1, library),
        both_rows(&[255, 255], &[0]),
    );
    assert_eq!(nothing.1.instances, 0, "every place ended: {:?}", nothing.1);
    assert!(!same(&whole.0, &short.0) && !same(&short.0, &nothing.0));
    // Full bytes, middle row, the model it must look like and the parts drawn for 30 copies.
    type Case<'a> = (&'static [u8], &'static [u8], &'a [u8], u32);
    let cases: [Case; 7] = [
        // No choices at all: the middle surface.
        (&[], &[], &whole.0, 30),
        (&[0, 0], &[0], &whole.0, 30),
        // A worn part of the middle library, in the row's block for the over layer.
        (&[0, 0], &[0, 0, 1], &coated.0, 60),
        // Parts and no middle row: the full library, as without a middle one.
        (&[0, 0], &[], &whole.0, 60),
        // The top ended: the middle row's own stump, or the full library's cap.
        (&[1, 255], &[2], &short.0, 30),
        (&[1, 255], &[0], &short.0, 30),
        (&[1, 255], &[], &short.0, 30),
    ];
    for (bytes, mid, want, instances) in cases {
        let (px, stats) = render_parts(
            &gpu,
            &mid_scene(&dir, "creature", true, 0.1, library),
            both_rows(bytes, mid),
        );
        assert!(same(want, &px), "{bytes:?} {mid:?}: not the whole model's image");
        assert_eq!(stats.instances, instances, "{bytes:?} {mid:?}: {stats:?}");
        assert_eq!(
            stats.draw_calls, short.1.draw_calls,
            "{bytes:?} {mid:?}: {stats:?}"
        );
    }
    let row = both_rows(&[0, 0], &[1]);
    let (_, stats) = render_parts(&gpu, &mid_scene(&dir, "creature", true, 0.1, library), row);
    assert_eq!(
        stats.triangles,
        30 * 204,
        "middle pieces draw as given: {stats:?}"
    );
    // Nearer than `near` nothing changes; with copies on both sides each level is one draw.
    let rows = || both_rows(&[1, 255], &[2]);
    let with = render_parts(&gpu, &mid_scene(&dir, "creature", true, 30.0, library), rows());
    let without = render_parts(&gpu, &mid_scene(&dir, "creature", true, 30.0, None), rows());
    assert_eq!(with.0, without.0);
    assert_eq!(with.1.draw_calls, without.1.draw_calls);
    let split = render_parts(
        &gpu,
        &mid_scene(&dir, "creature", true, 7.0, library),
        both_rows(&[0, 0], &[0]),
    );
    assert!(same(&whole.0, &split.0));
    assert!((31..60).contains(&split.1.instances), "{:?}", split.1);
    assert_eq!(split.1.draw_calls, whole.1.draw_calls + 1, "{:?}", split.1);
    // The two the wrong way round: the check names the place that lies across.
    let mut doc: Value = serde_json::from_str(
        &std::fs::read_to_string(mid_scene(&dir, "creature", true, 0.1, library)).unwrap(),
    )
    .unwrap();
    let crowd = &mut doc["entities"][2]["components"];
    crowd["CrowdParts"] = json!({ "library": "assets/parts-mid.parts" });
    crowd["CrowdMidParts"] = json!({ "library": "assets/parts.parts" });
    std::fs::write(dir.join("swapped.scene.json"), doc.to_string()).unwrap();
    let r = call(
        &mut agent,
        "scene_validate",
        json!({ "scene": "swapped.scene.json" }),
    );
    let text = r.to_string();
    assert!(
        text.contains("crowd.parts_unusable") && text.contains("place `all` lies across"),
        "{text}"
    );
}

/// A tube piece for the cost table: rings at `ys` (joint by height), radius 0.2, 12 sides.
fn piece(ys: &[f32]) -> engine_assets::MeshData {
    let mut m = engine_assets::MeshData::default();
    for &y in ys {
        let joint = (y.clamp(0.0, 2.0)).round() as u16;
        for i in 0..SIDES {
            let a = i as f32 / SIDES as f32 * std::f32::consts::TAU;
            m.positions.push([0.2 * a.cos(), y, 0.2 * a.sin()]);
            m.normals.push([a.cos(), 0.0, a.sin()]);
            m.uvs.push([0.0, 0.0]);
            m.joints.push([joint, 0, 0, 0]);
            m.weights.push([1.0, 0.0, 0.0, 0.0]);
        }
    }
    for ring in 0..ys.len() as u32 - 1 {
        let o = ring * SIDES;
        for i in 0..SIDES {
            let (a, b) = (o + i, o + (i + 1) % SIDES);
            m.indices.extend([a, SIDES + a, b, b, SIDES + a, SIDES + b]);
        }
    }
    m
}

/// The bytes of a library whose surface is `places` pieces up the creature; each place has
/// two variants of three rings (wider in the middle), welded to its piece.
fn cost_library(places: usize) -> Vec<u8> {
    let step = 2.0 / places as f32;
    let mut src = engine_assets::parts::Sources::default();
    for p in 0..places {
        let (y0, y1) = (p as f32 * step, (p + 1) as f32 * step);
        let name = format!("p{p:03}");
        src.surface.push((name.clone(), piece(&[y0, y1])));
        for v in 0..2 {
            let mut m = piece(&[y0, (y0 + y1) / 2.0, y1]);
            for q in &mut m.positions[SIDES as usize..2 * SIDES as usize] {
                q[0] *= 1.2 + 0.2 * v as f32;
                q[2] *= 1.2 + 0.2 * v as f32;
            }
            src.parts.push((format!("{name}/v{v}"), m));
        }
    }
    engine_assets::parts::PartLibrary::build("creature.crowd", src, Default::default())
        .unwrap()
        .to_bytes()
}

/// The cost of decision 0993: 1,000 bodies of 200 parts, 50 near, 350 at mid and the rest
/// cards, drawn with one library, with a middle library of 25 places, and as two crowds whose
/// copies the test sorts itself.
#[test]
#[ignore = "timing: run in a release build with --ignored --nocapture"]
fn middle_library_cost() {
    let Some(gpu) = gpu() else { return };
    let dir = project("midcost");
    let mut agent = Agent::new(dir.clone(), false);
    call(
        &mut agent,
        "anim_bake_crowd",
        json!({ "asset": "assets/creature.gltf",
        "channels": [{ "name": "girth", "kind": "girth", "bones": ["root"], "min": 0.5, "max": 2.0 }] }),
    );
    std::fs::write(dir.join("assets/full.parts"), cost_library(200)).unwrap();
    std::fs::write(dir.join("assets/coarse.parts"), cost_library(25)).unwrap();
    let at = |x: f64, y: f64, z: f64| json!({ "x": x, "y": y, "z": z });
    // Copies in a line away from the camera, 0.1 m apart: near to 5 m, mid to 40 m.
    let copies = |r: std::ops::Range<usize>| -> Vec<Value> {
        r.map(|i| {
            json!({ "position": at((i % 5) as f64 - 2.0, 0.0, -0.1 * i as f64),
            "yaw_degrees": 0.0, "scale": 1.0, "clip": 0, "phase": (i % 10) as f64 / 10.0, "speed": 1.0,
            "tint": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 }, "blend_clip": 0, "blend": 0.0 })
        })
        .collect()
    };
    let crowd = |near: f64, r: std::ops::Range<usize>, library: &str, coarse: bool| {
        let mut c = json!({ "CrowdDraw": { "bake": "assets/creature.crowd", "near": near, "mid": 40.0,
            "far": 0.0, "shadows": false, "copies": copies(r) },
            "CrowdParts": { "library": library } });
        if coarse {
            c["CrowdMidParts"] = json!({ "library": "assets/coarse.parts" });
        }
        c
    };
    let (full, coarse) = ("assets/full.parts", "assets/coarse.parts");
    let ways: [(&str, Vec<Value>); 3] = [
        ("one library", vec![crowd(5.0, 0..1000, full, false)]),
        ("a middle library", vec![crowd(5.0, 0..1000, full, true)]),
        (
            "two crowds",
            vec![
                crowd(5.0, 0..50, full, false),
                crowd(0.0, 50..1000, coarse, false),
            ],
        ),
    ];
    let mut scenes = Vec::new();
    for (k, (name, crowds)) in ways.into_iter().enumerate() {
        let mut entities = vec![json!({ "id": 1, "name": "camera", "components": {
            "Camera": { "clear_color": { "r": 0.5, "g": 0.6, "b": 0.8, "a": 1.0 },
                "projection": { "Perspective": { "far": 300.0, "fov_y_degrees": 60.0, "near": 0.1 } } },
            "Transform": { "translation": at(0.0, 0.0, 0.0), "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
                "scale": { "x": 1, "y": 1, "z": 1 } } } })];
        for (i, c) in crowds.into_iter().enumerate() {
            entities.push(json!({ "id": i + 2, "name": format!("crowd{i}"), "components": c }));
        }
        let s = json!({ "format": "marionette.scene", "version": 1, "resources": {}, "entities": entities });
        let path = dir.join(format!("way{k}.scene.json"));
        std::fs::write(&path, s.to_string()).unwrap();
        let mut sim = engine_agent::engine::load_file(&path, "cost", 1).unwrap();
        sim.run(2);
        let mut table = engine_core::spatial::BodyTable::default();
        let mut q = sim
            .world
            .query::<(&engine_core::scene::SceneId, &mut engine_core::spatial::CrowdDraw)>();
        for (id, mut draw) in q.iter_mut(&mut sim.world) {
            for (i, c) in draw.copies.iter_mut().enumerate() {
                let body = i + if id.0 == 3 { 50 } else { 0 };
                c.body = body as u32 + 1;
                table.set(c.body, engine_core::spatial::Body::default()).unwrap();
                let row = |n: usize| -> Vec<u8> { (0..n).map(|p| ((body + p) % 3) as u8).collect() };
                // The second of two crowds names the coarse places as its only parts.
                table
                    .set_parts(c.body, &row(if id.0 == 3 { 25 } else { 200 }))
                    .unwrap();
                table.set_mid_parts(c.body, &row(25)).unwrap();
            }
        }
        sim.world.insert_resource(table);
        let off = engine_render::Offscreen::new(&gpu, 64, 64, 1, dir.clone());
        scenes.push((name, sim, off, Vec::new(), engine_render::RenderStats::default()));
    }
    // The ways take turns, so a busy moment falls on all of them.
    for k in 0..42 {
        for (_, sim, off, times, stats) in &mut scenes {
            let t = std::time::Instant::now();
            let f = engine_render::extract(&sim.world);
            let extract = t.elapsed().as_secs_f64() * 1000.0;
            *stats = off.render_eyes(&gpu, &f, None, 2, 0.064).unwrap();
            if k >= 2 {
                times.push(extract + off.last_timing.record_ms);
            }
        }
    }
    println!("| way | render CPU, median | least | draws | instances | triangles |");
    for (name, _, _, times, stats) in &mut scenes {
        times.sort_by(f64::total_cmp);
        println!(
            "| {name} | {:.3} ms | {:.3} ms | {} | {} | {} |",
            times[times.len() / 2],
            times[0],
            stats.draw_calls,
            stats.instances,
            stats.triangles
        );
    }
}

/// The cost table of decision 0835: render CPU (extract, prepare and record, both eyes),
/// instances and memory for 1,000 bodies of 25 to 400 parts at near, mid and far.
#[test]
#[ignore = "timing: run in a release build with --ignored --nocapture"]
fn part_cost_table() {
    let Some(gpu) = gpu() else { return };
    let dir = project("cost");
    let mut agent = Agent::new(dir.clone(), false);
    call(
        &mut agent,
        "anim_bake_crowd",
        json!({ "asset": "assets/creature.gltf",
        "channels": [{ "name": "girth", "kind": "girth", "bones": ["root"], "min": 0.5, "max": 2.0 }] }),
    );
    // 1,000 copies on a 32 by 32 grid seen from 60 m up, every one in view.
    let at = |x: f64, y: f64, z: f64| json!({ "x": x, "y": y, "z": z });
    let copies: Vec<Value> = (0..1000)
        .map(|i| {
            json!({ "position": at((i % 32) as f64 - 16.0, 0.0, (i / 32) as f64 - 16.0),
            "yaw_degrees": 0.0, "scale": 1.0, "clip": 0, "phase": (i % 10) as f64 / 10.0, "speed": 1.0,
            "tint": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 }, "blend_clip": 0, "blend": 0.0 })
        })
        .collect();
    let scene = |parts: bool, near: f64, mid: f64| {
        let mut crowd = json!({ "CrowdDraw": { "bake": "assets/creature.crowd", "near": near, "mid": mid,
            "far": 0.0, "shadows": false, "copies": copies }, "CrowdFarMesh": {} });
        if parts {
            crowd["CrowdParts"] = json!({ "library": "assets/cost.parts" });
        }
        let s = json!({ "format": "marionette.scene", "version": 1, "resources": {}, "entities": [
            { "id": 1, "name": "camera", "components": {
                "Camera": { "clear_color": { "r": 0.5, "g": 0.6, "b": 0.8, "a": 1.0 },
                    "projection": { "Perspective": { "far": 300.0, "fov_y_degrees": 60.0, "near": 0.1 } } },
                "LookAt": { "target": at(0.0, 0.0, 0.0), "up": at(0.0, 0.0, -1.0) },
                "Transform": { "translation": at(0.0, 60.0, 0.1), "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
                    "scale": { "x": 1, "y": 1, "z": 1 } } } },
            { "id": 2, "name": "crowd", "components": crowd }
        ] });
        let path = dir.join(format!("cost-{parts}-{near}-{mid}.scene.json"));
        std::fs::write(&path, s.to_string()).unwrap();
        path
    };
    let median = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    // Render CPU per frame (median of 10 after 2 warm-up frames) and the frame's stats.
    let frame = |path: &Path, bodies: Option<usize>| {
        let mut sim = engine_agent::engine::load_file(path, "cost", 1).unwrap();
        sim.run(2);
        if let Some(places) = bodies {
            let mut table = engine_core::spatial::BodyTable::default();
            let mut q = sim.world.query::<&mut engine_core::spatial::CrowdDraw>();
            for mut draw in q.iter_mut(&mut sim.world) {
                for (i, c) in draw.copies.iter_mut().enumerate() {
                    c.body = i as u32 + 1;
                    table.set(c.body, engine_core::spatial::Body::default()).unwrap();
                    let bytes: Vec<u8> = (0..places).map(|p| ((i + p) % 3) as u8).collect();
                    table.set_parts(c.body, &bytes).unwrap();
                }
            }
            sim.world.insert_resource(table);
        }
        let mut off = engine_render::Offscreen::new(&gpu, 64, 64, 1, dir.clone());
        let mut times = Vec::new();
        let mut stats = engine_render::RenderStats::default();
        for k in 0..12 {
            let t = std::time::Instant::now();
            let f = engine_render::extract(&sim.world);
            let extract = t.elapsed().as_secs_f64() * 1000.0;
            stats = off.render_eyes(&gpu, &f, None, 2, 0.064).unwrap();
            if k >= 2 {
                times.push(extract + off.last_timing.record_ms);
            }
        }
        (median(&mut times), stats)
    };
    let (plain, plain_stats) = frame(&scene(false, 200.0, 250.0), None);
    println!(
        "| 1,000 copies of the plain model | {plain:.3} ms | {} draws | {} instances |",
        plain_stats.draw_calls, plain_stats.instances
    );
    println!(
        "| parts per body | level | render CPU | draws | instances | triangles | library file | instance bytes |"
    );
    for places in [25usize, 50, 100, 200, 400] {
        let bytes = cost_library(places);
        std::fs::write(dir.join("assets/cost.parts"), &bytes).unwrap();
        for (level, near, mid) in [("near", 200.0, 250.0), ("mid", 1.0, 250.0), ("far", 1.0, 2.0)] {
            let (ms, stats) = frame(&scene(true, near, mid), Some(places));
            // Near and mid part instances are 4-byte copy indices beside the 1,000 copies
            // (76 bytes each, decision 0848); far copies are whole instances.
            let sent = if level == "far" {
                stats.instances as usize * 76
            } else {
                1000 * 76 + stats.instances as usize * 4
            };
            println!(
                "| {places} | {level} | {ms:.3} ms | {} | {} | {} | {} KB | {} KB |",
                stats.draw_calls,
                stats.instances,
                stats.triangles,
                bytes.len() / 1024,
                sent / 1024
            );
        }
    }
}
