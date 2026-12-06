//! Warnings from `scene_validate` and `project_validate` (decision 0425): a character on a
//! sharp box is flagged, with the fix, and the scene is still valid.

use marionette_agent::Agent;
use serde_json::{Value, json};

fn scene(shape: Value) -> String {
    let c = json!({ "speed": 4.0, "jump_speed": 5.0, "gravity": 9.81, "mass": 70.0,
                    "move_x": "", "move_forward": "", "jump": "" });
    json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } },
        "entities": [{ "id": 1, "name": "hero", "components": {
            "Transform": { "translation": { "x": 0, "y": 1, "z": 0 }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
                           "scale": { "x": 1, "y": 1, "z": 1 } },
            "RigidBody": { "kind": "Kinematic", "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": true },
            "Collider": { "shape": shape, "friction": 0.5, "restitution": 0, "density": 1, "sensor": false },
            "CharacterController": c } }]
    })
    .to_string()
}

fn project(tag: &str, shape: Value) -> (Agent, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("marionette-lint-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("hero.scene.json"), scene(shape)).unwrap();
    let mut agent = Agent::new(dir.clone(), false);
    agent
        .call("scene_format", json!({ "scene": "hero.scene.json" }))
        .unwrap();
    (agent, dir)
}

#[test]
fn a_character_on_a_sharp_box_gets_a_warning_in_both_validate_operations() {
    let cuboid = json!({ "Cuboid": { "half_extents": { "x": 0.5, "y": 1, "z": 0.5 } } });
    let (mut agent, dir) = project("bad", cuboid);
    let one = agent
        .call("scene_validate", json!({ "scene": "hero.scene.json" }))
        .unwrap();
    assert_eq!(one["entities"], 1);
    let w = &one["warnings"][0];
    assert_eq!(w["code"], "physics.character_cuboid");
    assert_eq!(w["severity"], "warning");
    assert!(w["fix"].as_str().unwrap().contains("RoundCuboid"));
    let all = agent.call("project_validate", json!({})).unwrap();
    assert_eq!(all["ok"], true, "a warning never fails validation: {all}");
    assert_eq!(
        all["files"][0]["diagnostics"][0]["code"],
        "physics.character_cuboid"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_character_on_a_capsule_or_rounded_box_is_quiet() {
    for (tag, shape) in [
        (
            "capsule",
            json!({ "Capsule": { "half_height": 0.5, "radius": 0.3 } }),
        ),
        (
            "round",
            json!({ "RoundCuboid": { "half_extents": { "x": 0.5, "y": 1, "z": 0.5 }, "border": 0.1 } }),
        ),
    ] {
        let (mut agent, dir) = project(tag, shape);
        let one = agent
            .call("scene_validate", json!({ "scene": "hero.scene.json" }))
            .unwrap();
        assert!(one.get("warnings").is_none(), "{tag}: {one}");
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// One fixture scene per lint code (decision 0635): each raises exactly its own code through
/// `scene_validate`, and `quiet.scene.json` (a camera, light, body on ground, a bound action,
/// an on-screen node) raises none.
#[test]
fn each_fixture_raises_exactly_its_own_code() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/lints");
    let mut agent = Agent::new(dir.clone(), true);
    let mut seen = Vec::new();
    for code in marionette_agent::lint::CODES {
        let file = format!("{code}.scene.json");
        assert!(dir.join(&file).exists(), "no fixture for `{code}`");
        let out = agent.call("scene_validate", json!({ "scene": file })).unwrap();
        let codes: Vec<&str> = out["warnings"]
            .as_array()
            .map(|w| w.iter().filter_map(|d| d["code"].as_str()).collect())
            .unwrap_or_default();
        assert_eq!(codes, [*code], "{file}: {out}");
        let w = &out["warnings"][0];
        assert!(w["fix"].as_str().is_some_and(|f| !f.is_empty()), "{file}: no fix");
        assert!(
            w["pointer"].as_str().is_some_and(|p| p.starts_with("/entities/")),
            "{file}: no pointer"
        );
        seen.push(*code);
    }
    let out = agent
        .call("scene_validate", json!({ "scene": "quiet.scene.json" }))
        .unwrap();
    assert!(out.get("warnings").is_none(), "quiet scene: {out}");
    assert_eq!(seen.len(), marionette_agent::lint::CODES.len());
}
