//! Retargeting and the shared clip library (decisions 0458 to 0460, roadmap ANI-5). In a
//! temporary project: the library `examples/assets/humanoid-clips.glb` is copied by
//! `anim_retarget` into two CC0 characters with other skeletons or shapes (the KayKit
//! skeleton minion, the code-made puppet standing in an I pose) and reaches a generated model
//! that the mock provider rigged, by the recipe's `model.clips` step. Checked: the same bytes
//! twice, feet that do not slide more than 3 cm per planted step, limbs that stay on their
//! side of the body and out of the chest in pinned poses, the locomotion kit's graph and
//! scenario on all three, refusals, and one picture. The picture check skips without an
//! adapter unless SPROUTYARD_REQUIRE_GPU=1. Set SPROUTYARD_UPDATE_REFERENCES=1 to rewrite
//! `examples/reference/retarget.png`.

#![cfg(all(
    feature = "anim",
    feature = "generate",
    feature = "script",
    feature = "physics"
))]

use engine_agent::{Agent, engine};
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{Gpu, Offscreen, extract};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The library's clips.
const CLIPS: [&str; 15] = [
    "carry",
    "cheer",
    "die",
    "fall",
    "hit",
    "idle",
    "interact",
    "jump",
    "land",
    "pick_up",
    "run",
    "sit",
    "walk",
    "walk_back",
    "wave",
];

/// The three characters, as written into the temporary project.
const MINION: &str = "assets/minion-clips.glb";
const PUPPET: &str = "assets/puppet-clips.glb";
const HERO: &str = "gen/hero.glb";

/// Most a planted foot may slide per step, in centimetres (the target's own size).
const SLIDE_CM: f64 = 3.0;

/// SHA-256 of the minion, the puppet and the generated hero with the library's clips. A change
/// here changes what retargeting writes.
const HASHES: [&str; 3] = [
    "6cf63052bf240334c7cc70873aed01364a897c749634909a0058cce28dd64d53",
    "a0c6df2ec62f470099b643ac3d91834e046039d405b37a55f36479b18e8ba8c4",
    "9d3c2d591bdbbaca80a7674718ee91a12b4b68463de1571434c13b67d30590fd",
];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {}", serde_json::to_string(&e).unwrap()))
}

fn refused(agent: &mut Agent, op: &str, input: Value) -> String {
    match agent.call(op, input.clone()) {
        Ok(v) => panic!("{op} {input} should fail, gave {v}"),
        Err(e) => serde_json::to_string(&e).unwrap(),
    }
}

fn temp_project(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-retarget-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("assets")).unwrap();
    std::fs::create_dir_all(d.join("gen")).unwrap();
    for f in ["humanoid-clips.glb", "skeleton-minion.glb", "puppet.glb"] {
        std::fs::copy(repo().join("examples/assets").join(f), d.join("assets").join(f)).unwrap();
    }
    let recipe = json!({
        "format": "marionette.recipe/1",
        "name": "hero",
        "output": "model",
        "prompt": "a friendly explorer in overalls",
        "model": { "facing": "+x", "height_m": 1.7, "rig": true,
                   "clips": { "library": "../assets/humanoid-clips.glb" } },
        "provider": { "provider": "mock", "model": "mock-model" }
    });
    std::fs::write(
        d.join("gen/hero.recipe.json"),
        serde_json::to_string_pretty(&recipe).unwrap(),
    )
    .unwrap();
    d
}

/// Retargets the library into the two CC0 characters and generates the rigged hero.
fn build(agent: &mut Agent) -> Vec<Value> {
    let mut out = Vec::new();
    for (target, file) in [
        ("assets/skeleton-minion.glb", MINION),
        ("assets/puppet.glb", PUPPET),
    ] {
        out.push(call(
            agent,
            "anim_retarget",
            json!({ "source": "assets/humanoid-clips.glb", "target": target, "out": file, "keep": false }),
        ));
    }
    out.push(call(agent, "generate_run", json!({ "dir": "gen" })));
    out
}

/// The written files' hashes, as the operations report them.
fn hashes(results: &[Value]) -> [String; 3] {
    [
        results[0]["sha256"].as_str().unwrap().to_string(),
        results[1]["sha256"].as_str().unwrap().to_string(),
        results[2]["built"][0]["sha256"].as_str().unwrap().to_string(),
    ]
}

#[test]
fn the_library_reaches_three_characters_the_same_way_twice() {
    let root = temp_project("three");
    let mut agent = Agent::new(&root, false);
    let first = build(&mut agent);
    let bytes: Vec<Vec<u8>> = [MINION, PUPPET, HERO]
        .iter()
        .map(|f| std::fs::read(root.join(f)).unwrap())
        .collect();
    // Without the built model, the next run takes the provider's file from the cache and
    // does the clips step again.
    std::fs::remove_file(root.join(HERO)).unwrap();
    let again = build(&mut agent);
    for (k, f) in [MINION, PUPPET, HERO].iter().enumerate() {
        assert!(
            std::fs::read(root.join(f)).unwrap() == bytes[k],
            "{f}: same input, same bytes"
        );
    }
    assert_eq!(hashes(&first), hashes(&again));
    assert_eq!(hashes(&first), HASHES.map(String::from));
    for r in first.iter().take(2).chain(again.iter().take(2)) {
        let names: Vec<&str> = r["clips"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, CLIPS, "{r}");
        for c in r["clips"].as_array().unwrap() {
            assert!(c["slide_cm"].as_f64().unwrap() <= SLIDE_CM, "{c}");
        }
        assert!(
            serde_json::to_string(r).unwrap().len() < 2048,
            "output is bounded"
        );
    }
    // The generated model: rigged by the mock, given the library by its recipe step.
    let built = &first[2]["built"][0];
    let note = built["notes"][0].as_str().unwrap();
    assert!(
        note.starts_with("clips: 15 from `../assets/humanoid-clips.glb`"),
        "{note}"
    );
    assert_eq!(built["measured"]["facing"], "-z");
    let clips = call(&mut agent, "anim_clips", json!({ "asset": HERO }));
    let names: Vec<&str> = clips["clips"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, CLIPS);
    assert_eq!(again[2]["built"][0]["how"], "cached");
    // A changed library makes the model stale: here the knight with its 8 clips.
    std::fs::copy(
        repo().join("examples/assets/knight.glb"),
        root.join("assets/humanoid-clips.glb"),
    )
    .unwrap();
    let third = call(&mut agent, "generate_run", json!({ "dir": "gen" }));
    assert_eq!(third["built"][0]["how"], "cached", "{third}");
    assert!(
        third["built"][0]["notes"][0]
            .as_str()
            .unwrap()
            .starts_with("clips: 8 "),
        "{third}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// World position of each named node of a model playing `clip` held at `t` seconds.
fn pose_at(agent: &mut Agent, model: &str, clip: &str, t: f32, nodes: &[String]) -> Vec<[f64; 3]> {
    let scene = json!({ "format": "marionette.scene", "version": 1, "entities": [
        { "id": 1, "name": "who", "components": {
            "Model": { "asset": format!("../{model}") },
            "Animator": { "layers": [{ "clip": clip, "fade": 0.0, "looping": true, "speed": 0.0,
                                        "target_weight": 1.0, "time": t, "weight": 1.0 }] },
            "Transform": { "translation": { "x": 0.0, "y": 0.0, "z": 0.0 },
                           "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
                           "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } } } }
    ]});
    let root = agent.resolve(".").unwrap();
    std::fs::create_dir_all(root.join("scenes")).unwrap();
    std::fs::write(root.join("scenes/pose.scene.json"), scene.to_string()).unwrap();
    let r = call(
        agent,
        "anim_pose",
        json!({ "scene": "scenes/pose.scene.json", "id": 1, "ticks": 1, "nodes": nodes }),
    );
    nodes
        .iter()
        .map(|n| {
            let row = r["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["name"] == n.as_str())
                .unwrap();
            let p = &row["position"];
            [
                p[0].as_f64().unwrap(),
                p[1].as_f64().unwrap(),
                p[2].as_f64().unwrap(),
            ]
        })
        .collect()
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Distance from `p` to the segment `a`..`b`.
fn to_segment(p: [f64; 3], a: [f64; 3], b: [f64; 3]) -> f64 {
    let ab = sub(b, a);
    let t = (dot(sub(p, a), ab) / dot(ab, ab)).clamp(0.0, 1.0);
    let q = [a[0] + ab[0] * t, a[1] + ab[1] * t, a[2] + ab[2] * t];
    dot(sub(p, q), sub(p, q)).sqrt()
}

#[test]
fn pinned_poses_keep_limbs_on_their_side_and_out_of_the_body() {
    let root = temp_project("poses");
    let mut agent = Agent::new(&root, false);
    build(&mut agent);
    let poses: [(&str, f32); 10] = [
        ("idle", 0.5),
        ("walk", 0.25),
        ("walk", 0.75),
        ("run", 0.2),
        ("run", 0.6),
        ("wave", 0.5),
        ("carry", 0.5),
        ("jump", 0.3),
        ("land", 0.3),
        ("cheer", 0.8),
    ];
    for model in [MINION, PUPPET, HERO] {
        let h = call(&mut agent, "anim_humanoid", json!({ "asset": model }));
        let bone = |r: &str| h["bones"][r].as_str().unwrap().to_string();
        let names: Vec<String> = [
            "hips",
            "head",
            "upperarm_l",
            "upperarm_r",
            "lowerarm_l",
            "lowerarm_r",
            "upperleg_l",
            "upperleg_r",
            "foot_l",
            "foot_r",
        ]
        .iter()
        .map(|r| bone(r))
        .collect();
        let up: Vec<f64> = h["up"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        let fw: Vec<f64> = h["forward"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        // left = up x forward
        let left = [
            up[1] * fw[2] - up[2] * fw[1],
            up[2] * fw[0] - up[0] * fw[2],
            up[0] * fw[1] - up[1] * fw[0],
        ];
        let rest = pose_at(&mut agent, model, "idle", 0.0, &names);
        let shoulders = dot(sub(rest[2], rest[3]), left).abs();
        for (clip, t) in poses {
            let p = pose_at(&mut agent, model, clip, t, &names);
            let (hips, head) = (p[0], p[1]);
            // Elbows and feet keep their side of the body's middle plane, by 2 cm at least.
            for (l, r, what) in [(4, 5, "elbows"), (8, 9, "feet")] {
                let (dl, dr) = (dot(sub(p[l], hips), left), dot(sub(p[r], hips), left));
                assert!(
                    dl > 0.02 && dr < -0.02,
                    "{model} {clip} {t}: {what} crossed ({dl:.3}, {dr:.3})"
                );
            }
            // Elbows stay out of the chest: farther from the hips-to-head line than half the
            // shoulder width.
            for e in [4, 5] {
                let d = to_segment(p[e], hips, head);
                assert!(
                    d > 0.5 * shoulders,
                    "{model} {clip} {t}: elbow inside the body ({d:.3})"
                );
            }
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_locomotion_kit_graph_runs_on_all_three() {
    let root = temp_project("kit");
    let mut agent = Agent::new(&root, false);
    build(&mut agent);
    let kit = repo().join("kits/locomotion");
    let rename = json!({ "idle": "Idle", "walk": "Walking_A", "run": "Running_A",
                         "jump": "Jump_Start", "fall": "Jump_Idle", "land": "Jump_Land" });
    let only = ["idle", "walk", "run", "jump", "fall", "land"];
    let scenario: Value =
        serde_json::from_str(&std::fs::read_to_string(kit.join("tests/kit-locomotion.test.json")).unwrap())
            .unwrap();
    for model in [MINION, PUPPET, HERO] {
        // The kit's own scene and graph, with its knight swapped for this character carrying
        // the library's locomotion clips under the names the graph uses.
        let k = root.join("kit");
        let _ = std::fs::remove_dir_all(&k);
        copy_dir(&kit, &k);
        let target = "kit/scenes/kits/locomotion/knight.glb";
        std::fs::copy(root.join(model), root.join(target)).unwrap();
        call(
            &mut agent,
            "anim_retarget",
            json!({ "source": "assets/humanoid-clips.glb", "target": target, "clips": only,
                    "rename": rename, "keep": false }),
        );
        let check = call(
            &mut agent,
            "anim_graph_check",
            json!({ "file": "kit/scenes/kits/locomotion/locomotion.animgraph.json", "asset": target }),
        );
        assert_eq!(check["problems"], json!([]), "{model}: {check}");
        // Every graph transition fires on the same tick as with the knight (the library's
        // clips last as long as the knight's); only the state hash differs (other poses).
        let mut s = scenario.clone();
        s["scene"] = json!("kit/scenes/kit-locomotion.scene.json");
        let asserts = s["assertions"].as_array_mut().unwrap();
        asserts.retain(|a| a.get("state_hash").is_none());
        let r = call(&mut agent, "test_run", json!({ "scenario": s }));
        assert_eq!(r["results"][0]["passed"], true, "{model}: {}", r["results"][0]);
    }
    let _ = std::fs::remove_dir_all(&root);
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let p = e.unwrap().path();
        let dest = to.join(p.file_name().unwrap());
        if p.is_dir() {
            copy_dir(&p, &dest);
        } else {
            std::fs::copy(&p, &dest).unwrap();
        }
    }
}

#[test]
fn bad_input_is_refused_with_its_reason() {
    let root = temp_project("refusals");
    std::fs::copy(
        repo().join("examples/assets/gem.glb"),
        root.join("assets/gem.glb"),
    )
    .unwrap();
    let mut agent = Agent::new(&root, false);
    let lib = "assets/humanoid-clips.glb";
    let e = refused(
        &mut agent,
        "anim_retarget",
        json!({ "source": lib, "target": "assets/gem.glb" }),
    );
    assert!(e.contains("anim.humanoid"), "{e}");
    let e = refused(
        &mut agent,
        "anim_retarget",
        json!({ "source": lib, "target": "assets/puppet.glb", "clips": ["moonwalk"] }),
    );
    assert!(e.contains("anim.retarget") && e.contains("moonwalk"), "{e}");
    let e = refused(
        &mut agent,
        "anim_retarget",
        json!({ "source": lib, "target": "assets/puppet.glb", "clips": ["walk"], "rename": { "run": "Run" } }),
    );
    assert!(e.contains("anim.retarget") && e.contains("rename"), "{e}");
    let e = refused(
        &mut agent,
        "anim_retarget",
        json!({ "source": lib, "target": "assets/puppet.glb", "out": "a.gltf" }),
    );
    assert!(e.contains("anim.retarget") && e.contains(".glb"), "{e}");
    // A humanoid file naming a bone the model lacks, then an unknown role.
    std::fs::write(
        root.join("assets/puppet.humanoid.json"),
        r#"{"format":"sproutyard.humanoid","version":1,"bones":{"hand_l":"palm.L"}}"#,
    )
    .unwrap();
    let e = refused(
        &mut agent,
        "anim_retarget",
        json!({ "source": lib, "target": "assets/puppet.glb" }),
    );
    assert!(e.contains("anim.humanoid_file") && e.contains("palm.L"), "{e}");
    std::fs::write(
        root.join("assets/puppet.humanoid.json"),
        r#"{"format":"sproutyard.humanoid","version":1,"bones":{"tail":"x"}}"#,
    )
    .unwrap();
    let e = refused(
        &mut agent,
        "anim_humanoid",
        json!({ "asset": "assets/puppet.glb" }),
    );
    assert!(e.contains("anim.humanoid_file") && e.contains("tail"), "{e}");
    std::fs::remove_file(root.join("assets/puppet.humanoid.json")).unwrap();
    // `write` saves what was found, to correct by hand; a second write is refused.
    let w = call(
        &mut agent,
        "anim_humanoid",
        json!({ "asset": "assets/puppet.glb", "write": true }),
    );
    assert_eq!(w["file"], "assets/puppet.humanoid.json");
    assert_eq!(w["bones"]["upperarm_l"], "upper_arm.L");
    let e = refused(
        &mut agent,
        "anim_humanoid",
        json!({ "asset": "assets/puppet.glb", "write": true }),
    );
    assert!(e.contains("exists"), "{e}");
    // project_validate reads humanoid files too.
    std::fs::write(
        root.join("assets/puppet.humanoid.json"),
        r#"{"format":"sproutyard.humanoid","version":1,"bones":{"tail":"x"}}"#,
    )
    .unwrap();
    let v = call(&mut agent, "project_validate", json!({}));
    assert!(v.to_string().contains("anim.humanoid_file"), "{v}");
    let _ = std::fs::remove_dir_all(&root);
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
fn three_characters_wave_and_walk_in_the_reference_picture() {
    let Some(gpu) = gpu() else { return };
    let root = temp_project("picture");
    let mut agent = Agent::new(&root, false);
    build(&mut agent);
    let t = |x: f64, flip: bool| {
        json!({ "translation": { "x": x, "y": 0.0, "z": 0.0 },
                "rotation": if flip { json!({ "x": 0.0, "y": 1.0, "z": 0.0, "w": 0.0 }) }
                            else { json!({ "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 }) },
                "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } })
    };
    let who = |id: u64, model: &str, clip: &str, x: f64, flip: bool| {
        json!({ "id": id, "name": model, "components": {
            "Model": { "asset": format!("../{model}") },
            "Animator": { "layers": [{ "clip": clip, "fade": 0.0, "looping": true, "speed": 1.0,
                                        "target_weight": 1.0, "time": 0.0, "weight": 1.0 }] },
            "Transform": t(x, flip) } })
    };
    let scene = json!({ "format": "marionette.scene", "version": 1,
    "resources": { "AmbientLight": { "color": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 }, "intensity": 0.35 } },
    "entities": [
        { "id": 1, "name": "camera", "components": {
            "Camera": { "clear_color": { "r": 0.55, "g": 0.68, "b": 0.85, "a": 1.0 },
                        "projection": { "Perspective": { "far": 100.0, "fov_y_degrees": 40.0, "near": 0.1 } } },
            "LookAt": { "target": { "x": 0.0, "y": 0.85, "z": 0.0 }, "up": { "x": 0.0, "y": 1.0, "z": 0.0 } },
            "Transform": t(0.0, false) } },
        { "id": 2, "name": "sun", "components": { "DirectionalLight": {
            "color": { "r": 1.0, "g": 0.96, "b": 0.9, "a": 1.0 },
            "direction": { "x": -0.5, "y": -1.0, "z": -0.6 }, "illuminance": 1.1 } } },
        { "id": 3, "name": "ground", "components": {
            "Material": { "base_color": { "r": 0.42, "g": 0.5, "b": 0.4, "a": 1.0 }, "metallic": 0.0, "roughness": 0.9 },
            "Model": { "asset": "primitive:plane" },
            "Transform": { "translation": { "x": 0.0, "y": 0.0, "z": 0.0 },
                           "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
                           "scale": { "x": 12.0, "y": 12.0, "z": 12.0 } } } },
        who(10, MINION, "wave", -2.95, false),
        who(11, MINION, "walk", -1.75, false),
        who(12, PUPPET, "wave", -0.55, false),
        who(13, PUPPET, "walk", 0.45, false),
        who(14, HERO, "wave", 1.5, true),
        who(15, HERO, "walk", 2.5, true)
    ]});
    let mut scene = scene;
    scene["entities"][0]["components"]["Transform"]["translation"] = json!({ "x": 0.0, "y": 1.6, "z": 7.5 });
    std::fs::create_dir_all(root.join("scenes")).unwrap();
    let path = root.join("scenes/retarget.scene.json");
    std::fs::write(&path, scene.to_string()).unwrap();
    let size = (480u32, 220u32);
    let render = || {
        let mut sim = engine::load_file(&path, "retarget", 1).unwrap();
        sim.run(12);
        let mut off = Offscreen::new(&gpu, size.0, size.1, 4, root.join("scenes"));
        off.render(&gpu, &extract(&sim.world), None).unwrap();
        off.read_pixels(&gpu).unwrap()
    };
    let image = render();
    assert!(image == render(), "two renders differ");
    let reference = repo().join("examples/reference/retarget.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(size.0, size.1, &image)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    let d = diff(&image, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "retarget.png: {d:?}");
    let _ = std::fs::remove_dir_all(&root);
}
