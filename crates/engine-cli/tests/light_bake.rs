//! `light_bake` (REN-11, decisions 0398 and 0399) as an agent uses it: `check` says a bake
//! is missing, the bake writes the file beside the scene, `check` then says current, a second
//! bake gives the same hash, and a changed floor makes the bake stale. A scene without
//! `LightProbes` is an error with its code. The bake draws: skipped without a GPU unless
//! `SPROUTYARD_REQUIRE_GPU=1`.

use engine_agent::Agent;
use engine_render::Gpu;
use serde_json::{Value, json};
use std::path::PathBuf;

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-light-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn has_gpu() -> bool {
    match Gpu::headless() {
        Ok(_) => true,
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU part: {e}");
            false
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    }
}

/// A small room with a red floor, a sun through the open east side and a probe grid.
fn scene(floor_red: f32, grid: bool) -> String {
    let cube = |id: u32, at: [f32; 3], size: [f32; 3], r: f32| {
        json!({"id": id, "components": {
            "Model": {"asset": "primitive:cube"},
            "Material": {"base_color": {"r": r, "g": 0.2, "b": 0.1, "a": 1}, "metallic": 0.0, "roughness": 0.9},
            "Transform": {"translation": {"x": at[0], "y": at[1], "z": at[2]},
                "rotation": {"x": 0, "y": 0, "z": 0, "w": 1},
                "scale": {"x": size[0], "y": size[1], "z": size[2]}}}})
    };
    let mut entities = vec![
        json!({"id": 1, "components": {
            "Camera": {"clear_color": {"r": 0.5, "g": 0.6, "b": 0.9, "a": 1},
              "projection": {"Perspective": {"far": 40.0, "fov_y_degrees": 60.0, "near": 0.1}}},
            "Transform": {"translation": {"x": -1.5, "y": 1.5, "z": 1.5}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 1, "y": 1, "z": 1}}}}),
        json!({"id": 2, "components": {"DirectionalLight": {"direction": {"x": -0.7, "y": -0.6, "z": 0.1},
            "color": {"r": 1, "g": 1, "b": 1, "a": 1}, "illuminance": 4.0}}}),
        cube(10, [0.0, -0.1, 0.0], [4.0, 0.2, 4.0], floor_red),
        cube(11, [0.0, 2.1, 0.0], [4.0, 0.2, 4.0], 0.7),
        cube(12, [-2.1, 1.0, 0.0], [0.2, 2.0, 4.0], 0.7),
    ];
    if grid {
        entities.push(json!({"id": 30, "components": {
            "LightProbes": {"extent": {"x": 1.8, "y": 0.9, "z": 1.8}, "spacing": 1.2, "file": "room.light", "bounces": 1},
            "Transform": {"translation": {"x": 0, "y": 1.0, "z": 0}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 1, "y": 1, "z": 1}}}}));
    }
    serde_json::to_string_pretty(&json!({
        "format": "marionette.scene", "version": 1,
        "resources": {"AmbientLight": {"color": {"r": 1, "g": 1, "b": 1, "a": 1}, "intensity": 0.05}},
        "entities": entities
    }))
    .unwrap()
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input}: {}", serde_json::to_string(&e).unwrap()))
}

#[test]
fn an_agent_bakes_checks_and_sees_a_bake_go_stale() {
    let dir = temp_dir("bake");
    std::fs::write(dir.join("room.scene.json"), scene(0.8, true)).unwrap();
    let mut a = Agent::new(dir.clone(), false);
    let check = || json!({"scene": "room.scene.json", "check": true});
    let first = call(&mut a, "light_bake", check());
    assert_eq!(first["state"], "missing", "{first}");
    assert_eq!(first["probes"], json!([4, 2, 4]));
    if !has_gpu() {
        return;
    }
    let baked = call(&mut a, "light_bake", json!({"scene": "room.scene.json"}));
    assert_eq!(baked["state"], "baked", "{baked}");
    assert_eq!(baked["bytes"], 48 + 4 * 2 * 4 * 12 * 2);
    assert!(dir.join("room.light").is_file());
    assert!(serde_json::to_string(&baked).unwrap().len() < 2048);
    let now = call(&mut a, "light_bake", check());
    assert_eq!(now["state"], "current", "{now}");
    assert_eq!(now["sha256"], baked["sha256"]);
    let again = call(&mut a, "light_bake", json!({"scene": "room.scene.json"}));
    assert_eq!(
        again["sha256"], baked["sha256"],
        "the same scene bakes to the same bytes"
    );
    // A changed floor colour: the bake no longer matches what it would see.
    std::fs::write(dir.join("room.scene.json"), scene(0.3, true)).unwrap();
    let stale = call(&mut a, "light_bake", check());
    assert_eq!(stale["state"], "stale", "{stale}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_scene_without_probes_is_refused_with_a_code() {
    let dir = temp_dir("none");
    std::fs::write(dir.join("plain.scene.json"), scene(0.8, false)).unwrap();
    let mut a = Agent::new(dir.clone(), false);
    let err = a
        .call("light_bake", json!({"scene": "plain.scene.json", "check": true}))
        .unwrap_err();
    assert!(serde_json::to_string(&err).unwrap().contains("light.no_grid"));
    let _ = std::fs::remove_dir_all(&dir);
}
