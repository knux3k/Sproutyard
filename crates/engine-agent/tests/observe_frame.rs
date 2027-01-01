//! `observe_frame` (decision 0420) against a scene counted by hand, and the debug views of
//! `observe_screenshot` through the agent. Needs a GPU; skips without one unless
//! SPROUTYARD_REQUIRE_GPU=1.

use bevy_ecs::world::World;
use engine_agent::{Agent, EngineBuilder};
use engine_core::module::Module;
use engine_core::spatial::{BulkDraw, BulkDrawHooks};
use serde_json::{Value, json};

fn cube(id: u64, x: f64, z: f64) -> Value {
    json!({
        "id": id,
        "name": format!("cube{id}"),
        "components": {
            "Model": { "asset": "primitive:cube" },
            "Material": { "base_color": { "r": 0.8, "g": 0.4, "b": 0.2, "a": 1.0 }, "metallic": 0.0, "roughness": 0.5 },
            "Transform": {
                "translation": { "x": x, "y": 0.0, "z": z },
                "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
                "scale": { "x": 1.0, "y": 1.0, "z": 1.0 }
            }
        }
    })
}

/// A camera at z = 10 looking at the origin, four cubes in front of it and two behind it.
fn counted_scene() -> Value {
    let mut entities = vec![json!({
        "id": 1,
        "name": "camera",
        "components": {
            "Camera": {
                "clear_color": { "r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0 },
                "projection": { "Perspective": { "far": 100.0, "fov_y_degrees": 50.0, "near": 0.1 } }
            },
            "LookAt": { "target": { "x": 0.0, "y": 0.0, "z": 0.0 }, "up": { "x": 0.0, "y": 1.0, "z": 0.0 } },
            "Transform": {
                "translation": { "x": 0.0, "y": 0.0, "z": 10.0 },
                "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
                "scale": { "x": 1.0, "y": 1.0, "z": 1.0 }
            }
        }
    })];
    for (i, x) in [-3.0, -1.0, 1.0, 3.0].into_iter().enumerate() {
        entities.push(cube(2 + i as u64, x, 0.0));
    }
    entities.push(cube(6, -2.0, 30.0));
    entities.push(cube(7, 2.0, 30.0));
    json!({ "format": "marionette.scene", "version": 1, "entities": entities, "resources": {} })
}

fn project() -> (engine_host::TempDir, Agent) {
    let dir = engine_host::temp_dir("observe-frame").unwrap();
    std::fs::write(
        dir.path().join("marionette.json"),
        r#"{ "format": "marionette.project", "version": 1, "name": "fixture" }"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("counted.scene.json"),
        serde_json::to_string(&counted_scene()).unwrap(),
    )
    .unwrap();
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

#[test]
fn frame_numbers_match_a_scene_counted_by_hand() {
    let (_dir, mut agent) = project();
    let first = agent.call("observe_frame", json!({ "scene": "counted.scene.json" }));
    if no_gpu(&first) {
        return;
    }
    let f = first.unwrap();
    // One model with one material override: one instanced draw of the four cubes in view.
    // The two behind the camera are culled. A cube is 12 triangles. No shadows, lights or
    // textures.
    assert_eq!(f["views"], 1, "{f}");
    assert_eq!(f["draw_calls"], 1, "{f}");
    assert_eq!(f["instances_drawn"], 4, "{f}");
    assert_eq!(f["instances_culled"], 2, "{f}");
    assert_eq!(f["triangles"], 48, "{f}");
    assert_eq!(f["shadow_instances"], 0, "{f}");
    assert_eq!(f["local_lights"], 0, "{f}");
    assert_eq!(f["textures"], 0, "{f}");
    assert_eq!(f["texture_bytes"], 0, "{f}");
    if f["pass_timing"] == true {
        let passes = f["passes"].as_array().unwrap();
        assert_eq!(passes.len(), 1, "one view, no shadow maps: {f}");
        assert_eq!(passes[0]["name"], "main");
    }
    assert!(serde_json::to_string(&f).unwrap().len() < 2048);

    // A live session keeps its renderer between calls and counts the same.
    let started = agent
        .call(
            "session_start",
            json!({ "scene": "counted.scene.json", "seed": 1 }),
        )
        .unwrap();
    let session = started["session"].as_str().unwrap().to_string();
    for _ in 0..2 {
        let s = agent
            .call("observe_frame", json!({ "session": session }))
            .unwrap();
        for k in ["draw_calls", "instances_drawn", "instances_culled", "triangles"] {
            assert_eq!(s[k], f[k], "{k}: {s}");
        }
    }
}

#[test]
fn textures_are_listed_largest_first_and_paged() {
    let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut agent = Agent::new(examples, false);
    let first = agent.call(
        "observe_frame",
        json!({ "scene": "showcase.scene.json", "limit": 1 }),
    );
    if no_gpu(&first) {
        return;
    }
    let f = first.unwrap();
    let list = f["texture_list"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{f}");
    let listed: u64 = list.iter().map(|t| t["bytes"].as_u64().unwrap()).sum();
    assert!(
        listed > 0 && listed <= f["texture_bytes"].as_u64().unwrap(),
        "{f}"
    );
}

#[test]
fn every_debug_view_draws_and_leaves_the_session_lit() {
    let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut agent = Agent::new(examples, false);
    let started = agent
        .call(
            "session_start",
            json!({ "scene": "showcase.scene.json", "seed": 1 }),
        )
        .unwrap();
    let session = started["session"].as_str().unwrap().to_string();
    let out = std::env::temp_dir().join(format!("sproutyard-debug-view-{}.png", std::process::id()));
    let shot = |agent: &mut Agent, view: &str| {
        agent.call(
            "observe_screenshot",
            json!({ "session": session, "size": "160x90", "view": view, "out": out.to_string_lossy() }),
        )
    };
    let lit = shot(&mut agent, "lit");
    if no_gpu(&lit) {
        return;
    }
    let lit = lit.unwrap();
    let mut hashes = vec![lit["sha256"].clone()];
    for view in [
        "base_colour",
        "normals",
        "depth",
        "roughness_metallic",
        "light_count",
        "shadow_cascade",
        "lod",
        "overdraw",
        "wireframe",
    ] {
        match shot(&mut agent, view) {
            Ok(v) => {
                assert_eq!(v["state_hash"], lit["state_hash"], "{view} changed the world");
                hashes.push(v["sha256"].clone());
            }
            // A GPU without line drawing refuses the wireframe view, and says so.
            Err(e) if view == "wireframe" => {
                assert!(format!("{e:?}").contains("render.unsupported"), "{e:?}");
            }
            Err(e) => panic!("{view}: {e:?}"),
        }
    }
    let again = shot(&mut agent, "lit").unwrap();
    let _ = std::fs::remove_file(&out);
    assert_eq!(
        again["sha256"], lit["sha256"],
        "the next lit picture is as before"
    );
    let distinct: std::collections::BTreeSet<String> = hashes.iter().map(|h| h.to_string()).collect();
    assert!(distinct.len() >= 9, "views look different: {hashes:?}");
}

/// A module whose draw hook adds one cube, but only for an eye beyond z = 11.
struct FarEyeCube;

impl Module for FarEyeCube {
    fn name(&self) -> &'static str {
        "far-eye-cube"
    }

    fn init(&self, world: &mut World) -> engine_core::Result<()> {
        BulkDrawHooks::add(world, |_, ctx, out| {
            if ctx.eye.is_some_and(|e| e[2] > 11.0) {
                out.push(BulkDraw {
                    asset: "primitive:cube".into(),
                    transforms: vec![[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 2.0, 0.0]],
                    ..BulkDraw::default()
                });
            }
        });
        Ok(())
    }
}

/// A tool drawing from a named camera gives the draw hooks that camera's eye (decision
/// 1002), not the first camera's.
#[test]
fn a_named_camera_is_the_eye_of_the_draw_hooks() {
    let (dir, _) = project();
    let mut scene = counted_scene();
    let mut second = scene["entities"][0].clone();
    second["id"] = json!(8);
    second["name"] = json!("far camera");
    second["components"]["Transform"]["translation"]["z"] = json!(12.0);
    scene["entities"].as_array_mut().unwrap().push(second);
    std::fs::write(
        dir.path().join("two.scene.json"),
        serde_json::to_string(&scene).unwrap(),
    )
    .unwrap();
    let engine = EngineBuilder::standard().module(FarEyeCube).build().unwrap();
    let mut agent = Agent::with_engine(dir.path(), false, engine);
    let far = agent.call("observe_frame", json!({ "scene": "two.scene.json", "camera": 8 }));
    if no_gpu(&far) {
        return;
    }
    let near = agent
        .call("observe_frame", json!({ "scene": "two.scene.json", "camera": 1 }))
        .unwrap();
    // The four cubes of the scene are 48 triangles; the hook's cube adds 12.
    assert_eq!(near["triangles"], 48, "{near}");
    assert_eq!(far.unwrap()["triangles"], 60);
}
