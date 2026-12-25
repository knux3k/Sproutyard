//! The asset list and checks (package AST-7, decision 0551): each check has a stable code and
//! a fixture here, outputs stay small, and a sidecar `.import.json` changes what loaders read.

use engine_agent::Agent;
use engine_agent::asset_list::CODES;
use serde_json::{Value, json};
use std::path::Path;

fn png(path: &Path, w: u32, h: u32) {
    std::fs::write(
        path,
        engine_assets::encode_png(w, h, &vec![200; (w * h * 4) as usize]),
    )
    .unwrap();
}

/// A 16-bit mono WAV of `n` samples, all at full scale when `loud`.
fn wav(path: &Path, loud: bool) {
    let samples: Vec<i16> = (0..400)
        .map(|i| if loud { i16::MAX } else { (i % 50) as i16 * 100 })
        .collect();
    let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut b = Vec::new();
    b.extend(b"RIFF");
    b.extend((36 + data.len() as u32).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend([1, 0, 1, 0]);
    b.extend(8000u32.to_le_bytes());
    b.extend(16000u32.to_le_bytes());
    b.extend([2, 0, 16, 0]);
    b.extend(b"data");
    b.extend((data.len() as u32).to_le_bytes());
    b.extend(data);
    std::fs::write(path, b).unwrap();
}

/// A one-triangle `.gltf` with its buffer inline, with or without a normal attribute.
fn gltf(path: &Path, normals: bool) {
    use std::fmt::Write;
    let mut bytes: Vec<u8> = [0f32, 0., 0., 1., 0., 0., 0., 1., 0.]
        .iter()
        .flat_map(|f| f.to_le_bytes())
        .collect();
    let mut attrs = String::from(r#""POSITION":0"#);
    let mut accessors = String::from(
        r#"{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}"#,
    );
    let mut views = String::from(r#"{"buffer":0,"byteOffset":0,"byteLength":36}"#);
    if normals {
        bytes.extend(
            [0f32, 0., 1., 0., 0., 1., 0., 0., 1.]
                .iter()
                .flat_map(|f| f.to_le_bytes()),
        );
        attrs.push_str(r#","NORMAL":1"#);
        accessors.push_str(r#",{"bufferView":1,"componentType":5126,"count":3,"type":"VEC3"}"#);
        views.push_str(r#",{"buffer":0,"byteOffset":36,"byteLength":36}"#);
    }
    let b64 = {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut s = String::new();
        for c in bytes.chunks(3) {
            let n = (u32::from(c[0]) << 16)
                | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
                | u32::from(*c.get(2).unwrap_or(&0));
            for i in 0..4 {
                if i <= c.len() {
                    s.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
                } else {
                    s.push('=');
                }
            }
        }
        s
    };
    let mut doc = String::new();
    write!(
        doc,
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],
"meshes":[{{"primitives":[{{"attributes":{{{attrs}}},"mode":4}}]}}],
"accessors":[{accessors}],"bufferViews":[{views}],
"buffers":[{{"byteLength":{},"uri":"data:application/octet-stream;base64,{b64}"}}]}}"#,
        bytes.len()
    )
    .unwrap();
    std::fs::write(path, doc).unwrap();
}

fn scene_using(names: &[&str]) -> String {
    let entities: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(i, n)| json!({ "id": i + 1, "name": format!("e{i}"), "components": { "Model": { "asset": n } } }))
        .collect();
    json!({ "format": "marionette.scene", "version": 1, "entities": entities }).to_string()
}

struct Fx {
    agent: Agent,
    dir: engine_host::TempDir,
}

fn fixture() -> Fx {
    let dir = engine_host::temp_dir("asset-list").unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("art")).unwrap();
    png(&d.join("art/big.png"), 64, 40); // large when the limit is 32
    png(&d.join("art/odd.png"), 10, 10); // not a multiple of 4
    png(&d.join("art/fine.png"), 8, 8);
    png(&d.join("art/unused.png"), 8, 8);
    gltf(&d.join("art/flat.gltf"), false);
    gltf(&d.join("art/ok.gltf"), true);
    wav(&d.join("art/loud.wav"), true);
    wav(&d.join("art/quiet.wav"), false);
    std::fs::write(d.join("art/broken.png.import.json"), "{\"max_size\": 1}").unwrap();
    png(&d.join("art/broken.png"), 8, 8);
    std::fs::write(d.join("art/odd.png.import.json"), "{}").unwrap();
    // Everything but `odd.png` and `big.png` has a licence line.
    std::fs::write(
        d.join("LICENSE.md"),
        "fine.png unused.png flat.gltf ok.gltf loud.wav quiet.wav broken.png CC0\n",
    )
    .unwrap();
    std::fs::write(d.join("art/big.png.provenance.json"), "{}").unwrap();
    std::fs::write(
        d.join("level.scene.json"),
        scene_using(&[
            "art/big.png",
            "art/odd.png",
            "art/fine.png",
            "art/flat.gltf",
            "art/ok.gltf",
            "art/loud.wav",
            "art/quiet.wav",
            "art/broken.png",
            "art/gone.glb",
        ]),
    )
    .unwrap();
    let agent = Agent::new(d.to_path_buf(), false);
    Fx { agent, dir }
}

fn codes_for(report: &Value, file: &str) -> Vec<String> {
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["file"] == file)
        .map(|f| f["code"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn every_check_fires_with_its_stable_code() {
    let mut fx = fixture();
    let r = fx
        .agent
        .call("asset_check", json!({ "max_texture": 32, "limit": 100 }))
        .unwrap();
    assert!(
        !codes_for(&r, "art/big.png").contains(&"asset.no_provenance".to_string()),
        "{r}"
    );
    assert!(
        codes_for(&r, "art/big.png").contains(&"asset.texture_large".to_string()),
        "{r}"
    );
    assert!(
        codes_for(&r, "art/odd.png").contains(&"asset.texture_block".to_string()),
        "{r}"
    );
    assert!(
        codes_for(&r, "art/odd.png").contains(&"asset.no_provenance".to_string()),
        "{r}"
    );
    assert!(
        codes_for(&r, "art/unused.png").contains(&"asset.unused".to_string()),
        "{r}"
    );
    assert!(
        codes_for(&r, "art/flat.gltf").contains(&"asset.mesh_no_normals".to_string()),
        "{r}"
    );
    assert!(codes_for(&r, "art/ok.gltf").is_empty(), "{r}");
    assert!(
        codes_for(&r, "art/loud.wav").contains(&"asset.sound_clips".to_string()),
        "{r}"
    );
    assert!(codes_for(&r, "art/quiet.wav").is_empty(), "{r}");
    assert!(
        codes_for(&r, "art/broken.png").contains(&"asset.bad_import".to_string()),
        "{r}"
    );
    assert!(
        codes_for(&r, "level.scene.json").contains(&"asset.missing".to_string()),
        "{r}"
    );
    // Every code the check can return is in the table.
    for c in r["by_code"].as_object().unwrap().keys() {
        assert!(CODES.contains(&c.as_str()), "{c}");
    }
    assert_eq!(r["by_code"].as_object().unwrap().len(), CODES.len(), "{r}");
}

#[test]
fn answers_stay_under_two_kilobytes_by_default() {
    let mut fx = fixture();
    for (op, input) in [
        ("asset_list", json!({})),
        ("asset_check", json!({ "max_texture": 32 })),
        ("asset_info", json!({ "path": "art/odd.png" })),
    ] {
        let r = fx.agent.call(op, input).unwrap();
        let n = r.to_string().len();
        assert!(n < 2048, "{op} answered {n} bytes: {r}");
    }
    let first = fx
        .agent
        .call("asset_check", json!({ "max_texture": 32, "limit": 3 }))
        .unwrap();
    assert_eq!(first["findings"].as_array().unwrap().len(), 3);
    assert_eq!(first["next_offset"], 3, "a page, with more behind it: {first}");
    assert_eq!(first["total"], 8);
}

#[test]
fn list_and_info_say_what_the_file_is_and_who_uses_it() {
    let mut fx = fixture();
    let all = fx.agent.call("asset_list", json!({ "limit": 50 })).unwrap();
    assert_eq!(all["total"], 9);
    assert_eq!(all["kinds"]["texture"], 5);
    let fine = all["assets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["path"] == "art/fine.png")
        .unwrap();
    assert_eq!(fine["size"], "8x8");
    assert_eq!(fine["uses"], 1);
    let tri = all["assets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["path"] == "art/ok.gltf")
        .unwrap();
    assert_eq!(tri["size"], "1 tris");
    let unused = fx
        .agent
        .call("asset_list", json!({ "unused": true, "kind": "texture" }))
        .unwrap();
    assert_eq!(unused["total"], 1);
    let info = fx
        .agent
        .call("asset_info", json!({ "path": "art/loud.wav" }))
        .unwrap();
    assert_eq!(info["facts"]["rate"], 8000);
    assert_eq!(info["facts"]["clipped"], 400);
    assert_eq!(info["used_by"][0], "level.scene.json");
    assert!(
        fx.agent
            .call("asset_info", json!({ "path": "nope.png" }))
            .is_err()
    );
}

#[test]
fn project_validate_runs_the_cheap_checks_only() {
    let mut fx = fixture();
    let r = fx.agent.call("project_validate", json!({})).unwrap();
    let text = r.to_string();
    assert!(text.contains("asset.texture_block"), "{text}");
    assert!(text.contains("asset.bad_import"), "{text}");
    // Housekeeping and the decoding checks belong to asset_check.
    for c in [
        "asset.unused",
        "asset.no_provenance",
        "asset.mesh_no_normals",
        "asset.sound_clips",
    ] {
        assert!(!text.contains(c), "{c}: {text}");
    }
}

#[test]
fn a_sidecar_changes_what_the_loaders_read() {
    let fx = fixture();
    let d = fx.dir.path();
    // Colour space and maximum size.
    let plain = engine_assets::load_image("art/big.png", d).unwrap();
    assert_eq!((plain.width, plain.height, plain.srgb), (64, 40, true));
    std::fs::write(
        d.join("art/big.png.import.json"),
        r#"{"colour_space":"linear","max_size":16}"#,
    )
    .unwrap();
    let small = engine_assets::load_image("art/big.png", d).unwrap();
    assert_eq!((small.width, small.height, small.srgb), (16, 10, false));
    // A broken sidecar is an error that names it.
    let err = engine_assets::load_image("art/broken.png", d).unwrap_err();
    assert!(err.contains("broken.png.import.json"), "{err}");
    // Scale and up axis on a model: the triangle (0,0,0) (1,0,0) (0,1,0) at scale 2, Z up.
    std::fs::write(
        d.join("art/ok.gltf.import.json"),
        r#"{"scale":2.0,"up_axis":"z"}"#,
    )
    .unwrap();
    let m = engine_assets::load_model("art/ok.gltf", d).unwrap();
    let p = &m.parts[0].mesh.positions;
    // Z up to Y up: (x, y, z) -> (x, z, -y), then scaled: (0,1,0) -> (0, 0, -2).
    assert!(
        (p[2][0]).abs() < 1e-5 && (p[2][1]).abs() < 1e-5 && (p[2][2] + 2.0).abs() < 1e-5,
        "{p:?}"
    );
    assert!((p[1][0] - 2.0).abs() < 1e-5);
    let n = &m.parts[0].mesh.normals[0];
    assert!((n[1] - 1.0).abs() < 1e-5, "the normal (0,0,1) is now up: {n:?}");
    let (lo, hi) = engine_assets::load_bounds("art/ok.gltf", d).unwrap();
    assert!(
        (hi.x - 2.0).abs() < 1e-5 && (lo.z + 2.0).abs() < 1e-5,
        "{lo:?} {hi:?}"
    );
}

/// A model named with a piece (`file.gltf#Node#only`, as `gltf_instantiate` writes) is in use,
/// and so is a texture a `.gltf` names by `uri`; a piece of a file that is not there is missing.
#[test]
fn pieces_and_textures_inside_a_gltf_count_as_uses() {
    let dir = engine_host::temp_dir("asset-list-pieces").unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("art")).unwrap();
    gltf(&d.join("art/kit.gltf"), true);
    let mut kit: Value = serde_json::from_slice(&std::fs::read(d.join("art/kit.gltf")).unwrap()).unwrap();
    kit["images"] = json!([{ "uri": "kit_color.png" }]);
    std::fs::write(d.join("art/kit.gltf"), kit.to_string()).unwrap();
    png(&d.join("art/kit_color.png"), 8, 8);
    std::fs::write(d.join("LICENSE.md"), "kit.gltf kit_color.png CC0\n").unwrap();
    std::fs::write(
        d.join("level.scene.json"),
        scene_using(&["art/kit.gltf#Floor-col#only", "art/gone.gltf#Wall"]),
    )
    .unwrap();
    let mut agent = Agent::new(d.to_path_buf(), false);
    let r = agent.call("asset_check", json!({ "limit": 100 })).unwrap();
    assert!(codes_for(&r, "art/kit.gltf").is_empty(), "{r}");
    assert!(codes_for(&r, "art/kit_color.png").is_empty(), "{r}");
    assert!(
        codes_for(&r, "level.scene.json").contains(&"asset.missing".to_string()),
        "{r}"
    );
}

/// `sfx_make` writes only into a folder whose licence record is its own (or none): another
/// asset's record keeps its source and licence, and no sound is added under it.
#[test]
fn sfx_make_leaves_another_assets_licence_alone() {
    let d = engine_host::temp_dir("sfx-record").unwrap();
    let folder = d.path().join("sounds");
    std::fs::create_dir_all(&folder).unwrap();
    let theirs = json!({ "format": "marionette.pool_asset/1", "name": "Bought pack",
        "source": { "origin": "bought", "author": "Someone", "url": "https://example.invalid" },
        "license": "LicenseRef-Proprietary", "files": [{ "path": "door.wav" }] });
    let text = serde_json::to_string_pretty(&theirs).unwrap();
    std::fs::write(folder.join("asset.json"), &text).unwrap();
    let mut agent = Agent::new(d.path(), false);
    let r = agent.call("sfx_make", json!({ "recipe": "coin", "dir": "sounds" }));
    assert!(r.is_err(), "{r:?}");
    assert_eq!(std::fs::read_to_string(folder.join("asset.json")).unwrap(), text);
    assert!(!folder.join("coin.wav").exists());
    // Its own folder takes more sounds.
    agent
        .call("sfx_make", json!({ "recipe": "coin", "dir": "made" }))
        .unwrap();
    agent
        .call("sfx_make", json!({ "recipe": "jump", "dir": "made" }))
        .unwrap();
    let record: Value =
        serde_json::from_str(&std::fs::read_to_string(d.path().join("made/asset.json")).unwrap()).unwrap();
    assert_eq!(record["files"].as_array().unwrap().len(), 2);
}
