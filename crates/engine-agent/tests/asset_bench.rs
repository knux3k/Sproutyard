//! The asset bench (package AST-16, decisions 0564 and 0628): a fixture model for each planted
//! fault is named by `asset_stats` or shows in a pinned `asset_view` sheet; `asset_compare`
//! lists exactly the planted differences; a verdict given in the viewer by a scripted key is
//! read by `asset_list`, and no operation can write `approved`; answers stay under 2 KB.
//! The drawing tests need a GPU and skip without one unless SPROUTYARD_REQUIRE_GPU=1.

use engine_agent::Agent;
use engine_agent::asset_bench::{CHANGES, CODES};
use engine_agent::asset_view::Viewer;
use serde_json::{Value, json};
use std::path::Path;

/// One mesh of a fixture file, under a node of the same name.
struct Mesh {
    name: String,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colours: Option<Vec<[f32; 4]>>,
    indices: Vec<u32>,
}

/// A unit cube centred over the origin's floor (y from 0 to `s`), four vertices per face.
fn cube(name: &str, s: f32) -> Mesh {
    // (normal, right, up) per face.
    let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
        ([0., 0., 1.], [1., 0., 0.], [0., 1., 0.]),
        ([0., 0., -1.], [-1., 0., 0.], [0., 1., 0.]),
        ([1., 0., 0.], [0., 0., -1.], [0., 1., 0.]),
        ([-1., 0., 0.], [0., 0., 1.], [0., 1., 0.]),
        ([0., 1., 0.], [1., 0., 0.], [0., 0., -1.]),
        ([0., -1., 0.], [1., 0., 0.], [0., 0., 1.]),
    ];
    let mut m = Mesh {
        name: name.into(),
        positions: vec![],
        normals: vec![],
        uvs: vec![],
        colours: None,
        indices: vec![],
    };
    for (n, r, u) in faces {
        let base = m.positions.len() as u32;
        for (a, b) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
            let p = [0, 1, 2].map(|i| (n[i] + r[i] * a + u[i] * b) * 0.5 * s);
            m.positions.push([p[0], p[1] + 0.5 * s, p[2]]);
            m.normals.push(n);
            m.uvs.push([(a + 1.) * 0.5, (1. - b) * 0.5]);
        }
        m.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    m
}

fn b64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            s.push(if i <= c.len() {
                T[((n >> (18 - 6 * i)) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    s
}

/// Writes a `.gltf` (buffer inline) with one node per mesh, all using one material named
/// `material`, whose base colour texture is `texture` when given.
fn write_gltf(path: &Path, meshes: &[Mesh], material: &str, texture: Option<&str>) {
    let mut bytes: Vec<u8> = Vec::new();
    let (mut views, mut accessors, mut gl_meshes, mut nodes) = (vec![], vec![], vec![], vec![]);
    let mut view = |bytes: &mut Vec<u8>, data: Vec<u8>| {
        let at = bytes.len();
        let len = data.len();
        bytes.extend(data);
        views.push(json!({"buffer": 0, "byteOffset": at, "byteLength": len}));
        views.len() - 1
    };
    for (i, m) in meshes.iter().enumerate() {
        let f = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in &m.positions {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let n = m.positions.len();
        let pv = view(&mut bytes, f(m.positions.as_flattened()));
        accessors.push(json!({"bufferView": pv, "componentType": 5126, "count": n, "type": "VEC3", "min": lo, "max": hi}));
        let mut attrs = json!({"POSITION": accessors.len() - 1});
        let nv = view(&mut bytes, f(m.normals.as_flattened()));
        accessors.push(json!({"bufferView": nv, "componentType": 5126, "count": n, "type": "VEC3"}));
        attrs["NORMAL"] = json!(accessors.len() - 1);
        let uv = view(&mut bytes, f(m.uvs.as_flattened()));
        accessors.push(json!({"bufferView": uv, "componentType": 5126, "count": n, "type": "VEC2"}));
        attrs["TEXCOORD_0"] = json!(accessors.len() - 1);
        if let Some(c) = &m.colours {
            let cv = view(&mut bytes, f(c.as_flattened()));
            accessors.push(json!({"bufferView": cv, "componentType": 5126, "count": n, "type": "VEC4"}));
            attrs["COLOR_0"] = json!(accessors.len() - 1);
        }
        let iv = view(
            &mut bytes,
            m.indices.iter().flat_map(|x| x.to_le_bytes()).collect(),
        );
        accessors.push(
            json!({"bufferView": iv, "componentType": 5125, "count": m.indices.len(), "type": "SCALAR"}),
        );
        gl_meshes.push(json!({"name": m.name, "primitives": [{"attributes": attrs, "indices": accessors.len() - 1, "material": 0, "mode": 4}]}));
        nodes.push(json!({"name": m.name, "mesh": i}));
    }
    let mut mat = json!({"name": material, "pbrMetallicRoughness": {"baseColorFactor": [0.8, 0.6, 0.4, 1.0], "metallicFactor": 0.0, "roughnessFactor": 0.7}});
    let mut doc = json!({
        "asset": {"version": "2.0"}, "scene": 0,
        "scenes": [{"nodes": (0..meshes.len()).collect::<Vec<_>>()}],
        "nodes": nodes, "meshes": gl_meshes, "accessors": accessors, "bufferViews": views,
        "buffers": [{"byteLength": bytes.len(), "uri": format!("data:application/octet-stream;base64,{}", b64(&bytes))}],
    });
    if let Some(t) = texture {
        mat["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index": 0});
        doc["textures"] = json!([{"source": 0}]);
        doc["images"] = json!([{"uri": t}]);
    }
    doc["materials"] = json!([mat]);
    std::fs::write(path, serde_json::to_string(&doc).unwrap()).unwrap();
}

/// The fixtures: one model per planted fault and per planted difference.
fn project(tag: &str) -> (Agent, engine_host::TempDir) {
    let dir = engine_host::temp_dir(&format!("asset-bench-{tag}")).unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("art")).unwrap();
    let art = |n: &str| d.join("art").join(n);
    write_gltf(&art("crate.gltf"), &[cube("Crate", 1.0)], "wood", None);
    write_gltf(&art("crate_copy.gltf"), &[cube("Crate", 1.0)], "wood", None);
    // A flipped face: two triangles wound against their normals.
    let mut flipped = cube("Crate", 1.0);
    flipped.indices[..6].copy_from_slice(&[0, 2, 1, 0, 3, 2]);
    write_gltf(&art("flipped.gltf"), &[flipped], "wood", None);
    // A texture that is not there.
    write_gltf(
        &art("untextured.gltf"),
        &[cube("Crate", 1.0)],
        "wood",
        Some("crate_albedo.png"),
    );
    // Level 1 heavier than level 0: the same cube with every triangle twice.
    let mut heavy = cube("Crate_LOD1", 1.0);
    let twice: Vec<u32> = heavy
        .indices
        .iter()
        .chain(heavy.indices.clone().iter())
        .copied()
        .collect();
    heavy.indices = twice;
    write_gltf(&art("lods.gltf"), &[cube("Crate_LOD0", 1.0), heavy], "wood", None);
    // Ten times too large: shows on the grid.
    write_gltf(&art("huge.gltf"), &[cube("Crate", 10.0)], "wood", None);
    write_gltf(&art("giant.gltf"), &[cube("Crate", 300.0)], "wood", None);
    // Planted differences from crate.gltf, one each.
    write_gltf(&art("crate_x2.gltf"), &[cube("Crate", 2.0)], "wood", None);
    let mut extra = cube("Crate", 1.0);
    extra.indices.extend([0, 5, 10]);
    write_gltf(&art("crate_extra.gltf"), &[extra], "wood", None);
    write_gltf(&art("crate_metal.gltf"), &[cube("Crate", 1.0)], "metal", None);
    let mut painted = cube("Crate", 1.0);
    painted.colours = Some(
        (0..24)
            .map(|i| [(i % 3) as f32 * 0.5, 0.3, 1.0 - (i % 2) as f32, 1.0])
            .collect(),
    );
    write_gltf(&art("painted.gltf"), &[painted], "wood", None);
    (Agent::new(d.to_path_buf(), false), dir)
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    let out = agent.call(op, input).unwrap_or_else(|e| panic!("{op}: {e}"));
    let text = out.to_string();
    assert!(text.len() < 2048, "{op} answer is {} bytes: {text}", text.len());
    out
}

fn codes_of(stats: &Value) -> Vec<String> {
    stats["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn stats_name_each_planted_fault() {
    let (mut agent, _dir) = project("stats");
    let good = call(&mut agent, "asset_stats", json!({"path": "art/crate.gltf"}));
    assert_eq!(good["triangles"], 12);
    assert_eq!(good["vertices"], 24);
    assert_eq!(good["draws"], 1);
    assert_eq!(good["materials"], 1);
    assert_eq!(good["bounds"]["size"], json!([1.0, 1.0, 1.0]));
    assert_eq!(good["vertex_colours"], false);
    assert_eq!(good["levels"][0]["triangles"], 12, "{good}");
    assert!(codes_of(&good).is_empty(), "{good}");
    // 24 vertices of 36 bytes, 36 indices of 4 bytes.
    assert_eq!(good["memory_bytes"], 24 * 36 + 36 * 4);

    let one =
        |agent: &mut Agent, file: &str| call(agent, "asset_stats", json!({"path": format!("art/{file}")}));
    let s = one(&mut agent, "flipped.gltf");
    assert_eq!(codes_of(&s), ["asset.normals_flipped"], "{s}");
    let s = one(&mut agent, "untextured.gltf");
    assert_eq!(codes_of(&s), ["asset.texture_missing"], "{s}");
    assert_eq!(s["material_list"][0]["textures"], json!(["base_color missing"]));
    let s = one(&mut agent, "lods.gltf");
    assert_eq!(codes_of(&s), ["asset.lod_heavier"], "{s}");
    assert_eq!(
        s["levels"],
        json!([{"level": 0, "triangles": 12, "authored": true}, {"level": 1, "triangles": 24, "authored": true}])
    );
    let s = one(&mut agent, "giant.gltf");
    assert_eq!(codes_of(&s), ["asset.size_unusual"], "{s}");
    // Ten times too large is a size, not a fault: the stats give it and the sheet shows it.
    let s = one(&mut agent, "huge.gltf");
    assert!(codes_of(&s).is_empty());
    assert_eq!(s["bounds"]["size"], json!([10.0, 10.0, 10.0]));
    let s = one(&mut agent, "painted.gltf");
    assert_eq!(s["vertex_colours"], true);

    // Every finding code has its fixture above.
    let seen = [
        "asset.normals_flipped",
        "asset.texture_missing",
        "asset.lod_heavier",
        "asset.size_unusual",
    ];
    assert_eq!(CODES, seen);

    let err = agent
        .call("asset_stats", json!({"path": "art/nothing.gltf"}))
        .unwrap_err()
        .to_string();
    assert!(err.contains("agent.not_found"), "{err}");
}

#[test]
fn compare_lists_exactly_the_planted_differences() {
    let (mut agent, _dir) = project("compare");
    let mut changes = |b: &str| {
        let out = call(
            &mut agent,
            "asset_compare",
            json!({"a": "art/crate.gltf", "b": format!("art/{b}"), "images": false}),
        );
        out["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["code"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(changes("crate_copy.gltf"), Vec::<String>::new());
    assert_eq!(changes("crate_x2.gltf"), ["compare.bounds"]);
    assert_eq!(changes("crate_extra.gltf"), ["compare.triangles"]);
    assert_eq!(changes("crate_metal.gltf"), ["compare.materials"]);
    assert_eq!(changes("painted.gltf"), ["compare.vertex_colours"]);
    assert_eq!(changes("flipped.gltf"), ["compare.findings"]);
    assert!(CHANGES.contains(&"compare.bounds"));
}

fn has_gpu(e: &str) -> bool {
    if e.contains("gpu") || e.contains("GPU") || e.contains("adapter") {
        assert_ne!(
            std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref(),
            Ok("1"),
            "GPU required: {e}"
        );
        eprintln!("skipping: no GPU");
        return false;
    }
    true
}

fn read_png(path: &Path) -> (u32, u32, Vec<u8>) {
    let img = engine_assets::decode_png(&std::fs::read(path).unwrap()).unwrap();
    (img.width, img.height, img.rgba)
}

#[test]
fn sheets_show_size_and_flipped_faces_against_a_pinned_sheet() {
    let (mut agent, dir) = project("view");
    let sheet = |agent: &mut Agent, file: &str, mode: &str| {
        agent.call(
            "asset_view",
            json!({"path": format!("art/{file}"), "mode": mode, "size": "96x96"}),
        )
    };
    let good = match sheet(&mut agent, "crate.gltf", "lit") {
        Ok(v) => v,
        Err(e) if !has_gpu(&e.to_string()) => return,
        Err(e) => panic!("{e}"),
    };
    assert!(good.to_string().len() < 2048);
    assert_eq!(good["picture"]["width"], 384);
    assert_eq!(good["picture"]["height"], 288);
    assert_eq!(good["tiles"].as_array().unwrap().len(), 12);
    let pinned = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/asset-bench/crate-lit-sheet.png");
    let file = |v: &Value| dir.path().join(v["picture"]["path"].as_str().unwrap());
    if std::env::var("SPROUTYARD_BLESS").as_deref() == Ok("1") {
        std::fs::create_dir_all(pinned.parent().unwrap()).unwrap();
        std::fs::copy(file(&good), &pinned).unwrap();
    }
    let (_, _, reference) = read_png(&pinned);
    let within = |v: &Value, r: &[u8]| {
        let (_, _, px) = read_png(&file(v));
        let d = engine_render::compare::diff(&px, r, engine_render::compare::REFERENCE_THRESHOLD);
        (engine_render::compare::within_reference_tolerance(&d), d)
    };
    let (ok, d) = within(&good, &reference);
    assert!(ok, "the crate's sheet moved from the pinned one: {d:?}");
    // Ten times too large: the same framing, but the grid squares and the 1 m bar shrink.
    let huge = sheet(&mut agent, "huge.gltf", "lit").unwrap();
    let (ok, d) = within(&huge, &reference);
    assert!(
        !ok && d.over_threshold > 0.05,
        "a ten times larger crate must look different: {d:?}"
    );
    // A flipped face shows in the normals sheet.
    let normals = sheet(&mut agent, "crate.gltf", "normals").unwrap();
    let flipped = sheet(&mut agent, "flipped.gltf", "normals").unwrap();
    let (_, _, n) = read_png(&file(&normals));
    let (ok, d) = within(&flipped, &n);
    assert!(!ok, "the flipped face must change the normals sheet: {d:?}");
    // The same call draws the same picture.
    let again = sheet(&mut agent, "crate.gltf", "lit").unwrap();
    assert_eq!(again["picture"]["sha256"], good["picture"]["sha256"]);
    // Every mode and a forced detail level draw.
    for mode in ["unlit", "vertex_colours", "uv_checker"] {
        let v = agent
            .call(
                "asset_view",
                json!({"path": "art/painted.gltf", "mode": mode, "shot": "front", "size": "64x64"}),
            )
            .unwrap();
        assert!(v["picture"]["path"].as_str().unwrap().contains(mode));
    }
    let v = agent
        .call(
            "asset_view",
            json!({"path": "art/lods.gltf", "lod": 1, "shot": "three_quarter", "size": "64x64"}),
        )
        .unwrap();
    assert!(v["picture"]["path"].as_str().unwrap().contains("lod1"));
    // A difference image per shot.
    let c = agent
        .call(
            "asset_compare",
            json!({"a": "art/crate.gltf", "b": "art/crate_x2.gltf", "size": "64x64"}),
        )
        .unwrap();
    assert_eq!(c["shots"].as_array().unwrap().len(), 4, "{c}");
    assert!(c["shots"][0]["changed"].as_f64().unwrap() > 0.0, "{c}");
    let c = agent
        .call(
            "asset_compare",
            json!({"a": "art/crate.gltf", "b": "art/crate_copy.gltf", "size": "64x64"}),
        )
        .unwrap();
    assert_eq!(c["same"], true, "{c}");
}

#[test]
fn a_person_approves_in_the_viewer_and_no_operation_can() {
    let (mut agent, dir) = project("verdict");
    // The operation takes no `approved`.
    let err = agent
        .call(
            "asset_verdict",
            json!({"path": "art/crate.gltf", "verdict": "approved"}),
        )
        .unwrap_err()
        .to_string();
    assert!(err.contains("agent.bad_input"), "{err}");
    // Nor does any file write: the write helper refuses an approving verdict file.
    let approving =
        br#"{"format":"sproutyard.verdict","verdict":"approved","asset_sha256":"x","by":"person"}"#;
    let err = agent
        .write_file("art/crate.gltf.verdict.json", approving)
        .unwrap_err()
        .to_string();
    assert!(err.contains("asset.verdict_approve_refused"), "{err}");
    let odd = br#"{"verdict":" Approved "}"#;
    assert!(agent.write_file("art/crate.gltf.verdict.json", odd).is_err());
    // No operation's input offers `approved` except the list's filter, which only reads.
    let offering: Vec<&str> = agent
        .operations()
        .filter(|o| o.input_schema.to_string().contains("\"approved\""))
        .map(|o| o.name)
        .collect();
    assert_eq!(offering, ["asset_list"]);

    // An agent's verdict.
    let v = call(
        &mut agent,
        "asset_verdict",
        json!({"path": "art/flipped.gltf", "verdict": "needs_work", "note": "one face is flipped"}),
    );
    assert_eq!(v["by"], "agent");
    let list = |agent: &mut Agent, verdict: &str| {
        let out = call(agent, "asset_list", json!({"kind": "model", "verdict": verdict}));
        out["assets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["path"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(list(&mut agent, "needs_work"), ["art/flipped.gltf"]);

    // A person's verdict, by a scripted key in the viewer.
    let mut viewer = Viewer::open(&agent, "art/crate.gltf").unwrap();
    let row = viewer.key(&agent, "KeyY").unwrap().unwrap();
    assert_eq!(serde_json::to_value(&row).unwrap()["by"], "person");
    assert_eq!(list(&mut agent, "approved"), ["art/crate.gltf"]);
    // An agent does not replace it.
    let err = agent
        .call(
            "asset_verdict",
            json!({"path": "art/crate.gltf", "verdict": "rejected"}),
        )
        .unwrap_err()
        .to_string();
    assert!(err.contains("asset.verdict_person"), "{err}");
    // A changed file takes a new verdict: the old one is stale and no longer counts.
    let mut changed = cube("Crate", 1.0);
    changed.indices.extend([0, 5, 10]);
    write_gltf(&dir.path().join("art/crate.gltf"), &[changed], "wood", None);
    assert!(list(&mut agent, "approved").is_empty());
    assert!(list(&mut agent, "none").contains(&"art/crate.gltf".to_string()));
    let s = call(&mut agent, "asset_stats", json!({"path": "art/crate.gltf"}));
    assert_eq!(s["verdict"]["stale"], true, "{s}");
    // The scan does not take a verdict file for a text that names assets.
    let check = call(&mut agent, "asset_check", json!({"code": "asset.missing"}));
    assert_eq!(check["total"], 0, "{check}");
}

#[test]
fn an_agent_sets_and_reads_what_the_viewer_shows() {
    let (mut agent, dir) = project("control");
    let mut viewer = Viewer::open(&agent, "art/crate.gltf").unwrap();
    viewer.poll(&agent);
    let read = call(&mut agent, "asset_view_control", json!({}));
    assert_eq!(read["open"], true, "{read}");
    assert_eq!(read["window"]["model"], "art/crate.gltf");
    assert_eq!(read["window"]["mode"], "lit");
    let sent = call(
        &mut agent,
        "asset_view_control",
        json!({"model": "art/flipped.gltf", "mode": "normals", "shot": "top"}),
    );
    let seq = sent["sent"].as_u64().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    viewer.poll(&agent);
    let read = call(&mut agent, "asset_view_control", json!({}));
    let w = &read["window"];
    assert_eq!(w["applied"], seq, "{read}");
    assert_eq!(w["model"], "art/flipped.gltf");
    assert_eq!(w["mode"], "normals");
    assert_eq!(w["orbit"]["pitch"], 90.0);
    // The window follows the file: a new version reloads (AST-1) and shows a new version.
    let before = w["version"].clone();
    write_gltf(
        &dir.path().join("art/flipped.gltf"),
        &[cube("Crate", 1.5)],
        "wood",
        None,
    );
    std::thread::sleep(std::time::Duration::from_millis(300));
    viewer.poll(&agent);
    let read = call(&mut agent, "asset_view_control", json!({}));
    assert_ne!(read["window"]["version"], before, "{read}");
    // Modes and shots on keys.
    viewer.key(&agent, "Digit3").unwrap();
    viewer.key(&agent, "KeyS").unwrap();
    assert_eq!(serde_json::to_value(viewer.state()).unwrap()["mode"], "wireframe");
    assert_eq!(viewer.state().orbit.yaw, 90.0);
    let err = agent
        .call("asset_view_control", json!({"model": "art/none.gltf"}))
        .unwrap_err()
        .to_string();
    assert!(err.contains("agent.not_found"), "{err}");
}
