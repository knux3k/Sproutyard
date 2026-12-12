//! `observe_look` and sheets (package AI-10, decision 0669) through the agent: four fixtures
//! (black frame, blown-out frame, tiny object, low-contrast text) raise exactly their codes,
//! a reference comparison answers rectangles, and a sheet's PNG hash is pinned on the
//! software GPU. The pixel analysis itself is unit-tested without a GPU in
//! `src/observe_look.rs`. Needs a GPU; skips without one unless SPROUTYARD_REQUIRE_GPU=1.

use engine_agent::Agent;
use serde_json::{Value, json};

/// SHA-256 of the sheet PNG of [`a_sheet_is_pinned_on_the_software_gpu`] on lavapipe (the
/// software Vulkan driver CI runs). FILL IN from the first software GPU run: the test prints
/// the value it measured. Until then it fails on lavapipe with that value in its message.
const SHEET_SHA256_LAVAPIPE: &str = "c50ab0bcdbf432a88d5984bdb0b9212ba923a488a73446eddfa606f98fa4a477";

fn colour(v: f64) -> Value {
    json!({ "r": v, "g": v, "b": v, "a": 1.0 })
}

fn transform(x: f64, y: f64, z: f64) -> Value {
    json!({
        "translation": { "x": x, "y": y, "z": z },
        "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
        "scale": { "x": 1.0, "y": 1.0, "z": 1.0 }
    })
}

/// A camera at z = 10 looking at the origin, clearing to grey `clear`.
fn camera(clear: f64) -> Value {
    json!({
        "id": 1,
        "name": "camera",
        "components": {
            "Camera": {
                "clear_color": colour(clear),
                "projection": { "Perspective": { "far": 100.0, "fov_y_degrees": 50.0, "near": 0.1 } }
            },
            "LookAt": { "target": { "x": 0.0, "y": 0.0, "z": 0.0 }, "up": { "x": 0.0, "y": 1.0, "z": 0.0 } },
            "Transform": transform(0.0, 0.0, 10.0)
        }
    })
}

/// A glowing cube (it shows without lights) of grey `v` at `(x, y, z)`.
fn cube(id: u64, v: f64, (x, y, z): (f64, f64, f64)) -> Value {
    json!({
        "id": id,
        "name": format!("cube{id}"),
        "components": {
            "Model": { "asset": "primitive:cube" },
            "Material": { "base_color": colour(v), "metallic": 0.0, "roughness": 1.0 },
            "Emissive": { "color": colour(v), "intensity": 1.0 },
            "Transform": transform(x, y, z)
        }
    })
}

fn scene(entities: Vec<Value>) -> Value {
    json!({ "format": "marionette.scene", "version": 1, "entities": entities, "resources": {} })
}

/// The fixtures, by file name.
fn fixtures() -> Vec<(&'static str, Value)> {
    let text = json!({
        "id": 2,
        "name": "hint",
        "components": {
            "UiNode": { "anchor": "TopLeft", "offset": { "x": 20.0, "y": 20.0 },
                        "size": { "x": 200.0, "y": 30.0 }, "layer": 0 },
            "UiText": { "text": "PRESS START", "size": 24.0, "color": colour(0.55) }
        }
    });
    vec![
        ("black.scene.json", scene(vec![camera(0.0)])),
        ("blown.scene.json", scene(vec![camera(1.0)])),
        (
            "tiny.scene.json",
            scene(vec![camera(0.02), cube(2, 1.0, (0.0, 0.0, -30.0))]),
        ),
        ("text.scene.json", scene(vec![camera(0.5), text])),
        ("empty.scene.json", scene(vec![camera(0.1)])),
        (
            "cubes.scene.json",
            scene(vec![
                camera(0.1),
                cube(2, 0.8, (-1.5, 0.0, 0.0)),
                cube(3, 0.4, (1.5, 0.0, 0.0)),
            ]),
        ),
    ]
}

fn project() -> (engine_host::TempDir, Agent) {
    let dir = engine_host::temp_dir("observe-look").unwrap();
    std::fs::write(
        dir.path().join("marionette.json"),
        r#"{ "format": "marionette.project", "version": 1, "name": "fixture" }"#,
    )
    .unwrap();
    for (name, doc) in fixtures() {
        std::fs::write(dir.path().join(name), serde_json::to_string(&doc).unwrap()).unwrap();
    }
    let agent = Agent::new(dir.path(), false);
    (dir, agent)
}

fn no_gpu(result: &Result<Value, engine_core::Errors>) -> bool {
    if result.is_ok() {
        return false;
    }
    assert_ne!(
        std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref(),
        Ok("1"),
        "GPU required: {result:?}"
    );
    eprintln!("skipping: no GPU");
    true
}

fn codes(look: &Value) -> Vec<String> {
    look["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["code"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn each_fixture_raises_exactly_its_code() {
    let (_dir, mut agent) = project();
    let first = agent.call(
        "observe_look",
        json!({ "scene": "black.scene.json", "size": "320x180" }),
    );
    if no_gpu(&first) {
        return;
    }
    let black = first.unwrap();
    assert_eq!(codes(&black), ["look.black_frame"], "{black}");
    assert_eq!(black["clipped"][0], 1.0, "{black}");

    let look = |agent: &mut Agent, scene: &str| {
        agent
            .call("observe_look", json!({ "scene": scene, "size": "320x180" }))
            .unwrap()
    };
    let blown = look(&mut agent, "blown.scene.json");
    assert_eq!(codes(&blown), ["look.blown_out"], "{blown}");

    let tiny = look(&mut agent, "tiny.scene.json");
    assert_eq!(codes(&tiny), ["look.tiny_object"], "{tiny}");
    assert_eq!(tiny["warnings"][0]["id"], 2, "{tiny}");
    let item = &tiny["entities"]["items"][0];
    assert_eq!(item["id"], 2, "{tiny}");
    assert_eq!(item["name"], "cube2", "{tiny}");
    let px = item["px"].as_u64().unwrap();
    assert!((1..64).contains(&px), "{tiny}");

    let text = look(&mut agent, "text.scene.json");
    assert_eq!(codes(&text), ["look.low_contrast"], "{text}");
    assert_eq!(text["warnings"][0]["id"], 2, "{text}");
    assert_eq!(text["texts"][0]["px"], 24.0, "{text}");

    for v in [&black, &blown, &tiny, &text] {
        assert!(serde_json::to_string(v).unwrap().len() <= 2048, "{v}");
    }
}

#[test]
fn entities_are_counted_paged_and_compared_with_a_reference() {
    let (_dir, mut agent) = project();
    // Screenshots and looks both default to MSAA 4, so the reference matches edge for edge.
    let shot = agent.call(
        "observe_screenshot",
        json!({ "scene": "cubes.scene.json", "size": "320x180", "out": ".sproutyard/ref.png" }),
    );
    if no_gpu(&shot) {
        return;
    }
    let same = agent
        .call(
            "observe_look",
            json!({ "scene": "cubes.scene.json", "size": "320x180", "limit": 1, "reference": ".sproutyard/ref.png" }),
        )
        .unwrap();
    assert_eq!(same["entities"]["total"], 2, "{same}");
    assert_eq!(same["entities"]["items"].as_array().unwrap().len(), 1, "{same}");
    assert_eq!(same["entities"]["next_offset"], 1, "{same}");
    assert_eq!(same["changed"]["passed"], true, "{same}");
    assert_eq!(same["changed"]["regions"], json!([]), "{same}");
    // The two cubes are the same size on screen.
    let page2 = agent
        .call(
            "observe_look",
            json!({ "scene": "cubes.scene.json", "size": "320x180", "offset": 1 }),
        )
        .unwrap();
    let (a, b) = (
        same["entities"]["items"][0]["px"].as_u64().unwrap(),
        page2["entities"]["items"][0]["px"].as_u64().unwrap(),
    );
    assert!(a.abs_diff(b) <= a / 20, "{same} {page2}");

    // Against the same view without the cubes, each cube is one changed region.
    agent
        .call(
            "observe_screenshot",
            json!({ "scene": "empty.scene.json", "size": "320x180", "out": ".sproutyard/empty.png" }),
        )
        .unwrap();
    let diff = agent
        .call(
            "observe_look",
            json!({ "scene": "cubes.scene.json", "size": "320x180", "reference": ".sproutyard/empty.png" }),
        )
        .unwrap();
    assert_eq!(diff["changed"]["passed"], false, "{diff}");
    let regions = diff["changed"]["regions"].as_array().unwrap();
    assert_eq!(regions.len(), 2, "{diff}");
    let mut lefts: Vec<u64> = regions.iter().map(|r| r[0].as_u64().unwrap()).collect();
    lefts.sort_unstable();
    assert!(lefts[0] < 160 && lefts[1] >= 160, "{diff}");

    // A reference of another size is refused with a code.
    let bad = agent.call(
        "observe_look",
        json!({ "scene": "cubes.scene.json", "size": "160x90", "reference": ".sproutyard/ref.png" }),
    );
    let e = serde_json::to_value(bad.unwrap_err()).unwrap();
    assert!(e.to_string().contains("agent.bad_input"), "{e}");
}

#[test]
fn looking_at_a_session_changes_nothing() {
    let (_dir, mut agent) = project();
    let started = agent
        .call("session_start", json!({ "scene": "cubes.scene.json", "seed": 1 }))
        .unwrap();
    let session = started["session"].as_str().unwrap().to_string();
    let before = agent.call("observe_screenshot", json!({ "session": session }));
    if no_gpu(&before) {
        return;
    }
    let first = agent.call("observe_look", json!({ "session": session })).unwrap();
    let again = agent.call("observe_look", json!({ "session": session })).unwrap();
    assert_eq!(first["entities"], again["entities"]);
    let after = agent
        .call("observe_screenshot", json!({ "session": session }))
        .unwrap();
    assert_eq!(after["state_hash"], before.unwrap()["state_hash"], "{after}");
}

#[test]
fn a_sheet_is_pinned_on_the_software_gpu() {
    let (_dir, mut agent) = project();
    let views = json!([
        { "view": "lit" },
        { "view": "base_colour" },
        { "view": "normals" },
        { "view": "depth", "tick": 5 }
    ]);
    let first = agent.call(
        "observe_screenshot",
        json!({ "scene": "cubes.scene.json", "size": "160x90", "msaa": 1, "views": views,
                "out": ".sproutyard/sheet.png" }),
    );
    if no_gpu(&first) {
        return;
    }
    let sheet = first.unwrap();
    // Two by two tiles, each under a 12-pixel label strip.
    assert_eq!(
        (sheet["width"].as_u64(), sheet["height"].as_u64()),
        (Some(320), Some(204)),
        "{sheet}"
    );
    assert_eq!(
        sheet["tiles"],
        json!(["lit c1 t0", "base_colour c1 t0", "normals c1 t0", "depth c1 t5"]),
        "{sheet}"
    );
    let again = agent
        .call(
            "observe_screenshot",
            json!({ "scene": "cubes.scene.json", "size": "160x90", "msaa": 1, "views": views,
                    "out": ".sproutyard/sheet2.png" }),
        )
        .unwrap();
    assert_eq!(sheet["sha256"], again["sha256"], "the same sheet twice");
    let gpu = sheet["gpu"].as_str().unwrap_or("");
    let hash = sheet["sha256"].as_str().unwrap_or("");
    eprintln!("sheet sha256 on {gpu}: {hash}");
    if gpu.contains("llvmpipe") {
        assert_eq!(
            hash, SHEET_SHA256_LAVAPIPE,
            "pin SHEET_SHA256_LAVAPIPE in crates/engine-agent/tests/observe_look.rs to this run's value"
        );
    }
    // A session draws only its own tick.
    let started = agent
        .call("session_start", json!({ "scene": "cubes.scene.json" }))
        .unwrap();
    let refused = agent.call(
        "observe_screenshot",
        json!({ "session": started["session"], "views": [{ "tick": 3 }] }),
    );
    assert!(refused.is_err());
}
