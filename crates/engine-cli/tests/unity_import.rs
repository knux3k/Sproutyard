//! A Unity project round trip (package AST-3, decisions 0543 to 0545): the hand-made project
//! in `tests/fixtures/unity-yard` (text files written for this test, nothing third party) is
//! imported into a fresh owned library, then
//! - its scene becomes a scene file (`library_scene`) that draws within tolerance of
//!   `examples/reference/unity-yard.png` and keeps the hierarchy as `ChildOf`;
//! - its prefab is placed as linked copies that keep parents and the scene's overrides;
//! - its controller, the Unity twin of `examples/knight.animgraph.json`, becomes a graph that
//!   drives the knight through the same states at the same ticks as the hand-written graph;
//! - its clips, sound, layered and floating-point images come in, and what is left out is
//!   reported once per kind with a count.
//!
//! The sound, the layered image and the floating-point image are written by the test, so the
//! fixture stays text. GPU checks skip without an adapter unless SPROUTYARD_REQUIRE_GPU=1;
//! SPROUTYARD_UPDATE_REFERENCES=1 rewrites the reference image.
#![cfg(feature = "import")]

use engine_agent::{Agent, engine};
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{Gpu, Offscreen, extract};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const HUM: &str = "d0000000000000000000000000000001";
const SIGN: &str = "d0000000000000000000000000000002";
const SKY: &str = "d0000000000000000000000000000003";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), dest).unwrap();
        }
    }
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// A mono 16-bit WAV of a quiet 220 Hz hum, 0.1 s.
fn wav() -> Vec<u8> {
    let rate = 8000u32;
    let samples: Vec<i16> = (0..800)
        .map(|i| ((i as f32 * 220.0 * std::f32::consts::TAU / rate as f32).sin() * 3000.0) as i16)
        .collect();
    let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(data.len() as u32).to_le_bytes());
    b.extend_from_slice(&data);
    b
}

/// A 2 x 2 layered image (PackBits): red, green / blue, white, with an alpha channel.
fn psd() -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(b"8BPS");
    b.extend_from_slice(&1u16.to_be_bytes());
    b.extend_from_slice(&[0; 6]);
    b.extend_from_slice(&4u16.to_be_bytes());
    b.extend_from_slice(&2u32.to_be_bytes());
    b.extend_from_slice(&2u32.to_be_bytes());
    b.extend_from_slice(&8u16.to_be_bytes());
    b.extend_from_slice(&3u16.to_be_bytes());
    // Colour mode data, image resources, and a layer section that a reader must skip.
    b.extend_from_slice(&0u32.to_be_bytes());
    b.extend_from_slice(&0u32.to_be_bytes());
    b.extend_from_slice(&4u32.to_be_bytes());
    b.extend_from_slice(&[9, 9, 9, 9]);
    b.extend_from_slice(&1u16.to_be_bytes());
    let planes: [[u8; 4]; 4] = [
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [255, 255, 255, 128],
    ];
    for _ in 0..8 {
        b.extend_from_slice(&3u16.to_be_bytes());
    }
    for p in planes {
        for row in p.chunks(2) {
            b.push(1);
            b.extend_from_slice(row);
        }
    }
    b
}

struct Yard {
    base: PathBuf,
    project: PathBuf,
    library: String,
    agent: Agent,
    report: Value,
}

impl Drop for Yard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn by_path<'a>(report: &'a Value, path: &str) -> &'a Value {
    report["imported"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["path"] == path)
        .unwrap_or_else(|| panic!("{path} not imported: {report:#}"))
}

/// Copies the fixture, adds the written files, imports it into a fresh library.
fn yard(tag: &str) -> Yard {
    let base = std::env::temp_dir().join(format!("sproutyard-unity-yard-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let source = base.join("unity-yard");
    copy_tree(&fixture().join("unity-yard"), &source);
    std::fs::copy(
        fixture().join("unity-yard.license.json"),
        base.join("unity-yard.license.json"),
    )
    .unwrap();
    let meta = |guid: &str, body: &str| format!("fileFormatVersion: 2\nguid: {guid}\n{body}");
    write(&source.join("Assets/Audio/Hum.wav"), &wav());
    write(
        &source.join("Assets/Audio/Hum.wav.meta"),
        meta(
            HUM,
            "AudioImporter:\n  forceToMono: 1\n  loadInBackground: 0\n  defaultSettings:\n    loadType: 2\n    compressionFormat: 1\n    quality: 0.7\n  preloadAudioData: 1\n",
        )
        .as_bytes(),
    );
    write(&source.join("Assets/Textures/Sign.psd"), &psd());
    write(
        &source.join("Assets/Textures/Sign.psd.meta"),
        meta(SIGN, "").as_bytes(),
    );
    let sky: Vec<[f32; 3]> = vec![[4.0, 2.0, 1.0], [0.5, 0.25, 0.125]];
    write(
        &source.join("Assets/Textures/Sky.hdr"),
        &engine_render::assets::hdr::encode_radiance(2, 1, &sky),
    );
    write(
        &source.join("Assets/Textures/Sky.hdr.meta"),
        meta(SKY, "").as_bytes(),
    );

    let project = base.join("game");
    std::fs::create_dir_all(&project).unwrap();
    let library = base.join("owned").to_string_lossy().into_owned();
    let mut agent = Agent::new(&project, false);
    let report = call(
        &mut agent,
        "library_import",
        json!({ "source": source.to_string_lossy(), "library": library }),
    );
    assert_eq!(report["counts"]["refused"], 0, "{report:#}");
    Yard {
        base,
        project,
        library,
        agent,
        report,
    }
}

fn entity<'a>(scene: &'a Value, name: &str) -> &'a Value {
    scene["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == name)
        .unwrap_or_else(|| panic!("no entity `{name}`"))
}

fn v3(v: &Value) -> [f64; 3] {
    [
        v["x"].as_f64().unwrap(),
        v["y"].as_f64().unwrap(),
        v["z"].as_f64().unwrap(),
    ]
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < 1e-4)
}

#[test]
fn the_unity_scene_becomes_a_scene_with_its_hierarchy() {
    let mut y = yard("scene");
    let id = by_path(&y.report, "Assets/Scenes/Yard.unity")["id"]
        .as_str()
        .unwrap()
        .to_string();
    let out = call(
        &mut y.agent,
        "library_scene",
        json!({ "id": id, "scene": "yard.scene.json", "library": y.library }),
    );
    assert!(out["entities"].as_u64().unwrap() >= 13, "{out:#}");
    let scene: Value =
        serde_json::from_slice(&std::fs::read(y.project.join("yard.scene.json")).unwrap()).unwrap();
    // Unity's left-handed (x, y, z) is Sproutyard's (x, y, -z).
    let cube = &entity(&scene, "Red Cube")["components"];
    assert!(near(v3(&cube["Transform"]["translation"]), [-3.5, 0.5, -1.5]));
    // 30 degrees about Y in Unity turns the other way here.
    assert!((cube["Transform"]["rotation"]["y"].as_f64().unwrap() + 0.258819).abs() < 1e-5);
    assert!(cube["Collider"]["shape"]["Cuboid"].is_object());
    assert_eq!(cube["Model"]["asset"], "primitive:cube");
    // Unity's 10 m plane and 2 m cylinder.
    assert!(near(
        v3(&entity(&scene, "Ground")["components"]["Transform"]["scale"]),
        [20.0, 1.0, 20.0]
    ));
    assert!(near(
        v3(&entity(&scene, "Pillar")["components"]["Transform"]["scale"]),
        [0.6, 2.0, 0.6]
    ));
    // Children keep their parent.
    let stack = entity(&scene, "Stack");
    let top = &entity(&scene, "Top")["components"]["ChildOf"];
    assert_eq!(top["parent"], stack["id"]);
    assert!(near(v3(&top["translation"]), [0.0, 1.25, 0.0]));
    assert!(near(v3(&top["scale"]), [0.5, 0.5, 0.5]));
    assert!(near(
        v3(&entity(&scene, "Orb")["components"]["ChildOf"]["translation"]),
        [1.0, 0.5, 0.0]
    ));
    // The placed prefab keeps the scene's overrides: moved, renamed, lid raised.
    let crate_ = entity(&scene, "Crate (open)");
    assert!(near(
        v3(&crate_["components"]["Transform"]["translation"]),
        [1.5, 0.5, 1.5]
    ));
    let lid = &entity(&scene, "Lid")["components"]["ChildOf"];
    assert_eq!(lid["parent"], crate_["id"]);
    assert!(near(v3(&lid["translation"]), [0.0, 0.9, 0.0]));
    // Lights, camera, sound and the inactive object.
    let cam = &entity(&scene, "Main Camera")["components"];
    assert_eq!(cam["Camera"]["projection"]["Perspective"]["fov_y_degrees"], 50.0);
    assert!(near(v3(&cam["Transform"]["translation"]), [0.0, 3.0, 8.0]));
    let lamp = &entity(&scene, "Lamp")["components"]["PointLight"];
    assert_eq!(lamp["range"], 6.0);
    assert!(entity(&scene, "Sun")["components"]["DirectionalLight"].is_object());
    let speaker = &entity(&scene, "Speaker")["components"];
    let sound = speaker["AudioSource"]["sound"].as_str().unwrap();
    assert!(
        sound.starts_with("library/") && sound.ends_with("/sound.wav"),
        "{sound}"
    );
    assert!(y.project.join(sound).is_file());
    assert_eq!(speaker["AudioSource"]["looping"], true);
    assert_eq!(speaker["SoundSpatial"]["rolloff"], "Linear");
    assert!(entity(&scene, "Hidden Marker")["components"]["Inactive"].is_object());
    // Scene-wide light: gradient ambient and the sun's shadows.
    assert!(
        scene["resources"]["SkyLight"].is_object(),
        "{:#}",
        scene["resources"]
    );
    assert!(scene["resources"]["Shadows"].is_object());
    // Scripts are listed for port_scan, beside the scene.
    let side: Value =
        serde_json::from_slice(&std::fs::read(y.project.join(out["sidecar"].as_str().unwrap())).unwrap())
            .unwrap();
    let hero = side["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["path"] == "Hero")
        .unwrap();
    assert_eq!(hero["scripts"][0]["path"], "Assets/Scripts/Spin.cs");
    assert_eq!(hero["scripts"][0]["fields"]["speed"], "45");

    // It loads and runs: the engine places every child from its parent.
    let run = call(
        &mut y.agent,
        "observe_entity",
        json!({ "scene": "yard.scene.json", "seed": 1, "ticks": 1, "id": entity(&scene, "Top")["id"] }),
    );
    let t = v3(&run["components"]["Transform"]["translation"]);
    // Stack at (0, 0, -3) turned 45 degrees: Top is straight above it.
    assert!(near(t, [0.0, 1.25, -3.0]), "{t:?}");
    let orb = call(
        &mut y.agent,
        "observe_entity",
        json!({ "scene": "yard.scene.json", "seed": 1, "ticks": 1, "id": entity(&scene, "Orb")["id"] }),
    );
    let o = v3(&orb["components"]["Transform"]["translation"]);
    let h = std::f64::consts::FRAC_1_SQRT_2;
    // Unity: Stack turned +45 about Y moves local +X to (cos 45, 0, -sin 45); mirrored on Z.
    assert!(near(o, [h, 0.5, -3.0 + h]), "{o:?}");

    // It draws like the reference.
    let Some(gpu) = gpu() else { return };
    let path = y.project.join("yard.scene.json");
    let size = (320, 180);
    let mut sim = engine::load_file(&path, "unity-yard", 1).unwrap();
    sim.run(1);
    let mut off = Offscreen::new(&gpu, size.0, size.1, 4, y.project.clone());
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    let pixels = off.read_pixels(&gpu).unwrap();
    let reference = repo().join("examples/reference/unity-yard.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(size.0, size.1, &pixels)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    let d = diff(&pixels, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "unity-yard.png: {d:?}");
}

fn gpu() -> Option<Gpu> {
    match Gpu::headless() {
        Ok(g) => Some(g),
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    }
}

#[test]
fn the_prefab_is_placed_linked_with_parents_and_overrides() {
    let mut y = yard("prefab");
    let id = by_path(&y.report, "Assets/Prefabs/Crate.prefab")["id"]
        .as_str()
        .unwrap()
        .to_string();
    call(
        &mut y.agent,
        "scene_create",
        json!({ "scene": "crates.scene.json" }),
    );
    let at = json!({ "translation": { "x": 3.0, "y": 0.5, "z": 0.0 },
                     "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
                     "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } });
    let out = call(
        &mut y.agent,
        "prefab_instantiate",
        json!({ "prefab": id, "linked": true, "scene": "crates.scene.json", "at": at, "library": y.library }),
    );
    let placed = out["entities"].as_array().unwrap();
    assert_eq!(placed.len(), 2, "{out:#}");
    let file = format!("library/{id}/unity.prefab.json");
    assert!(
        out["copied"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c == file.as_str()),
        "{out:#}"
    );
    let lid = placed[1]["id"].clone();
    let e = call(
        &mut y.agent,
        "observe_entity",
        json!({ "scene": "crates.scene.json", "seed": 1, "ticks": 1, "id": lid }),
    );
    let c = &e["components"];
    assert_eq!(c["ChildOf"]["parent"], placed[0]["id"]);
    assert_eq!(c["PrefabLink"]["prefab"], file.as_str());
    // The lid sits 0.55 m above the crate's centre, wherever the crate goes.
    assert!(
        near(v3(&c["Transform"]["translation"]), [3.0, 1.05, 0.0]),
        "{c:#}"
    );
    let status = call(
        &mut y.agent,
        "prefab_status",
        json!({ "scene": "crates.scene.json" }),
    );
    assert_eq!(status["copies"][0]["state"], "current", "{status:#}");
}

/// Every transition of the hand-written knight graph's run (`tests/animation.rs`).
#[rustfmt::skip]
const KNIGHT_EVENTS: [(u64, &str, &str, &str); 6] = [
    (180, "base", "move", "jump"),
    (213, "base", "jump", "fall"),
    (260, "base", "fall", "land"),
    (292, "base", "land", "move"),
    (330, "upper", "none", "cheer"),
    (431, "upper", "cheer", "none"),
];

#[test]
fn the_controller_drives_the_knight_through_the_same_states() {
    let mut y = yard("controller");
    let graph = by_path(&y.report, "Assets/Animation/Knight.controller");
    let notes = graph["notes"].to_string();
    assert!(notes.contains("8 transitions"), "{notes}");
    let gid = graph["id"].as_str().unwrap();
    let file = Path::new(&y.library)
        .join("assets")
        .join(gid)
        .join("graph.animgraph.json");
    let doc: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(doc["layers"][1]["mask"], json!(["chest"]), "{doc:#}");

    // The knight example, driven by the converted graph instead of the hand-written one.
    let dir = y.project.join("knight");
    for sub in ["assets", "scripts"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    for f in ["assets/knight.glb", "scripts/knight-driver.ts"] {
        std::fs::copy(repo().join("examples").join(f), dir.join(f)).unwrap();
    }
    std::fs::copy(&file, dir.join("converted.animgraph.json")).unwrap();
    let text = std::fs::read_to_string(repo().join("examples/knight-graph.scene.json"))
        .unwrap()
        .replace("knight.animgraph.json", "converted.animgraph.json");
    assert!(text.contains("converted.animgraph.json"));
    std::fs::write(dir.join("knight-graph.scene.json"), text).unwrap();
    let scene = "knight/knight-graph.scene.json";
    let check = call(
        &mut y.agent,
        "anim_graph_check",
        json!({ "scene": scene, "id": 4 }),
    );
    assert_eq!(check["ok"], true, "{check:#}");
    let events = call(
        &mut y.agent,
        "observe_events",
        json!({ "scene": scene, "seed": 1, "ticks": 480, "kind": "anim_state" }),
    );
    let got: Vec<(u64, String, String, String)> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let d = &e["detail"];
            let s = |k: &str| d[k].as_str().unwrap().to_string();
            (e["tick"].as_u64().unwrap(), s("layer"), s("from"), s("to"))
        })
        .collect();
    let want: Vec<(u64, String, String, String)> = KNIGHT_EVENTS
        .iter()
        .map(|(t, l, f, to)| (*t, l.to_string(), f.to_string(), to.to_string()))
        .collect();
    assert_eq!(got, want);
}

#[test]
fn clips_sounds_and_images_come_in_and_the_rest_is_counted() {
    let y = yard("assets");
    let lib = Path::new(&y.library).join("assets");
    // The transform clip: a glTF clip of the lid's nodes; the material curve is counted.
    let open = by_path(&y.report, "Assets/Animation/Open.anim");
    assert_eq!(open["kind"], "clip");
    let glb = std::fs::read(lib.join(open["id"].as_str().unwrap()).join("clip.glb")).unwrap();
    let rig = engine_render::assets::rig::rig_from_glb(&glb).unwrap();
    assert_eq!(rig.clips[0].name, "Open");
    assert_eq!(rig.clips[0].channels.len(), 2);
    assert!(rig.nodes.iter().any(|n| n.name == "Lid"));
    // The sound, kept with its settings.
    let hum = by_path(&y.report, "Assets/Audio/Hum.wav");
    assert_eq!(hum["kind"], "sound");
    let settings: Value = serde_json::from_slice(
        &std::fs::read(lib.join(hum["id"].as_str().unwrap()).join("sound.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(settings["load"], "streaming");
    assert_eq!(settings["force_mono"], true);
    // The layered image's merged picture.
    let sign = by_path(&y.report, "Assets/Textures/Sign.psd");
    assert_eq!(sign["engine_ready"], true);
    let png = decode_png(&std::fs::read(lib.join(sign["id"].as_str().unwrap()).join("texture.png")).unwrap())
        .unwrap();
    assert_eq!(&png.rgba[..4], &[255, 0, 0, 255]);
    assert_eq!(&png.rgba[12..16], &[255, 255, 255, 128]);
    // The floating-point image keeps its range.
    let sky = by_path(&y.report, "Assets/Textures/Sky.hdr");
    let hdr = std::fs::read(lib.join(sky["id"].as_str().unwrap()).join("environment.hdr")).unwrap();
    let img = engine_render::assets::hdr::decode_radiance(&hdr).unwrap();
    assert!((img.rgb[0][0] - 4.0).abs() < 0.05, "{:?}", img.rgb);
    // Left out, once per kind with a count.
    let kinds = &y.report["unsupported"];
    let find = |k: &str| {
        kinds
            .as_array()
            .unwrap()
            .iter()
            .find(|u| u["kind"].as_str().unwrap().contains(k))
            .unwrap_or_else(|| panic!("no `{k}` in {kinds:#}"))
            .clone()
    };
    assert_eq!(find("scripts (listed for port_scan)")["count"], 1);
    assert_eq!(find("material and renderer property curves")["count"], 1);
    assert_eq!(find(".cs files")["count"], 1);
    assert!(find("Animator on an object without")["count"].as_u64().unwrap() >= 1);
}
