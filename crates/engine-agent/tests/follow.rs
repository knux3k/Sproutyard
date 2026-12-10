//! Decision 0730: a running world follows a newer version of its scene file. Changes go in
//! place where they can and leave the same saved and hashed state as a reload of the new
//! scene; a change that needs a reload falls back to one; a scene that does not load leaves
//! the world as it was.

use engine_agent::engine;
use engine_core::Sim;
use engine_core::live_edit::{Followed, follow};
use engine_core::scene::{self, Scene, SceneEntity};
use serde_json::json;
use std::path::Path;

const SCENE: &str = "../../examples/xr.scene.json";

fn load() -> (Sim, Scene) {
    let text = std::fs::read_to_string(SCENE).unwrap();
    let sim = engine::load_file(Path::new(SCENE), "xr.scene.json", 1).unwrap();
    (sim, scene::parse(&text).unwrap())
}

fn crate_at(id: u64, x: f32) -> SceneEntity {
    let mut e = SceneEntity {
        id,
        name: Some("made".into()),
        ..Default::default()
    };
    e.components.insert(
        "Transform".into(),
        json!({ "translation": { "x": x, "y": 0.5, "z": -1.0 },
                "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
                "scale": { "x": 0.3, "y": 0.3, "z": 0.3 } }),
    );
    e.components
        .insert("Model".into(), json!({ "asset": "primitive:cube" }));
    e.components.insert(
        "Material".into(),
        json!({ "base_color": { "r": 0.8, "g": 0.5, "b": 0.2, "a": 1.0 }, "metallic": 0.0, "roughness": 0.6 }),
    );
    e
}

#[test]
fn edits_go_in_place_and_match_a_reload() {
    let (mut a, old) = load();
    let (mut b, _) = load();
    let mut new = old.clone();
    let id = new.entities.iter().map(|e| e.id).max().unwrap() + 1;
    new.entities.push(crate_at(id, 0.4));
    new.entities.retain(|e| e.name.as_deref() != Some("block-3"));
    assert_eq!(follow(&mut a, &old, &old).unwrap(), Followed::Same);
    let got = follow(&mut a, &old, &new).unwrap();
    assert!(matches!(got, Followed::InPlace(n) if n >= 1), "{got:?}");
    b.reload_scene(&new).unwrap();
    assert_eq!(a.state_hash(), b.state_hash());
    a.run(30);
    b.run(30);
    assert_eq!(a.state_hash(), b.state_hash());
}

#[test]
fn a_scene_that_does_not_load_leaves_the_world_alone() {
    let (mut sim, old) = load();
    sim.run(10);
    let before = sim.state_hash();
    let mut bad = old.clone();
    bad.entities[0]
        .components
        .insert("NoSuchComponent".into(), json!({}));
    assert!(follow(&mut sim, &old, &bad).is_err());
    assert_eq!(sim.state_hash(), before);
}

#[test]
fn a_change_that_needs_a_reload_falls_back_to_one() {
    let (mut sim, old) = load();
    let mut new = old.clone();
    // The ui3d module reads the font when the world is built (decision 0351).
    new.resources.insert("UiFontConfig".into(), json!({ "font": "" }));
    assert_eq!(follow(&mut sim, &old, &new).unwrap(), Followed::Reloaded);
    let (mut fresh, _) = load();
    fresh.reload_scene(&new).unwrap();
    assert_eq!(sim.state_hash(), fresh.state_hash());
}
