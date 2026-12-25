//! `Scene::to_text` writes the scene straight from borrowed fields (decision 0882). These
//! pin its bytes to what the old `json!` document gave, which every state hash depends on.

use engine_core::scene::{FORMAT, Scene, SceneEntity, VERSION};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// The text as `to_text` built it before 0882: a `json!` copy of the whole scene.
fn old_text(scene: &Scene) -> String {
    let mut entities: Vec<&SceneEntity> = scene.entities.iter().collect();
    entities.sort_by_key(|e| e.id);
    let entities: Vec<Value> = entities
        .into_iter()
        .map(|e| {
            let mut obj = Map::new();
            obj.insert("id".into(), json!(e.id));
            if let Some(name) = &e.name {
                obj.insert("name".into(), json!(name));
            }
            obj.insert("components".into(), json!(e.components));
            Value::Object(obj)
        })
        .collect();
    let doc = json!({
        "format": FORMAT,
        "version": VERSION,
        "resources": scene.resources,
        "entities": entities,
    });
    let mut text = serde_json::to_string_pretty(&doc).unwrap();
    text.push('\n');
    text
}

fn entity(id: u64, name: Option<&str>, components: Value) -> SceneEntity {
    let components: BTreeMap<String, Value> = serde_json::from_value(components).unwrap();
    SceneEntity {
        id,
        name: name.map(str::to_string),
        components,
    }
}

#[test]
fn scene_text_is_byte_for_byte_the_old_text() {
    let mut resources = BTreeMap::new();
    resources.insert("Zeta".to_string(), json!({"b": 1, "a": [0.1, -2.5e-8, 3]}));
    resources.insert("Alpha".to_string(), json!({}));
    let scenes = [
        Scene::default(),
        Scene {
            resources,
            entities: vec![
                entity(
                    9,
                    Some("last \"quoted\" é"),
                    json!({"Transform": {"translation": [1.0, 2.0, 3.0]}}),
                ),
                entity(2, None, json!({})),
                entity(5, Some(""), json!({"B": null, "A": {"z": true, "y": "~/"}})),
            ],
        },
    ];
    for scene in &scenes {
        assert_eq!(scene.to_text(), old_text(scene));
    }
}
