//! Decision 0777: copies carry the components a game declares in its `components.json`
//! (decision 0365), with their entity references moved to the copies.

use engine_core::game_data::{GameData, GameTypes, GameValue, part_to_json};
use engine_core::{Sim, copy, prefab, scene};
use serde_json::json;
use std::sync::Arc;

const COMPONENTS: &str = r#"{"version":1,"components":{
    "Health":{"fields":{"hp":{"type":"integer","default":10}}},
    "Squad":{"fields":{"leader":{"type":"entity"},"others":{"type":"entity[]"}}}}}"#;
const GUARDS: &str = r#"{"format":"marionette.prefab","version":1,"entities":[
    {"id":1,"name":"guard","components":{"Health":{"hp":3},"Squad":{"leader":2,"others":[1,2]}}},
    {"id":2,"name":"captain","components":{"ChildOf":{"parent":1,"translation":{"x":0,"y":0,"z":0},"rotation":{"x":0,"y":0,"z":0,"w":1},"scale":{"x":1,"y":1,"z":1}},"Health":{}}}]}"#;
const SCENE: &str = r#"{"format":"marionette.scene","version":1,
    "resources":{"PrefabSet":{"files":["guards.prefab.json"]}},
    "entities":[{"id":1,"name":"gate","components":{"Health":{"hp":50}}}]}"#;

#[test]
fn a_prefab_spawns_its_declared_components() {
    let dir = engine_host::temp_dir("declared-prefab").unwrap();
    std::fs::write(dir.path().join("marionette.json"), "{}").unwrap();
    std::fs::write(dir.path().join("components.json"), COMPONENTS).unwrap();
    std::fs::write(dir.path().join("guards.prefab.json"), GUARDS).unwrap();
    let mut sim = Sim::with_modules(SCENE, None, 1, Arc::new(Vec::new()), dir.path().into()).unwrap();
    // As a script host's: it does not know the game's components, the world does.
    let registry = engine_core::default_registry();
    let overrides = json!({ "Health": { "hp": 7 } });
    let made = prefab::spawn(
        &mut sim.world,
        &registry,
        &prefab::SpawnRequest {
            file: "guards.prefab.json",
            at: None,
            overrides: overrides.as_object(),
            name: None,
        },
        1,
    )
    .unwrap();
    assert_eq!(made.iter().map(|m| m.0).collect::<Vec<_>>(), [2, 3]);
    let root = sim.world.get::<GameData>(made[0].1).unwrap();
    assert_eq!(part_to_json(root.get("Health").unwrap()), json!({ "hp": 7 }));
    assert_eq!(
        part_to_json(root.get("Squad").unwrap()),
        json!({ "leader": 3, "others": [2, 3] })
    );
    let captain = sim.world.get::<GameData>(made[1].1).unwrap();
    let hp = &captain.get("Health").unwrap().fields[0].value;
    assert_eq!(*hp, GameValue::Integer(10), "a field left out takes its default");
    // A tick, so that the captain has the `Transform` its place under the guard gives.
    sim.step();
    let saved = sim.save_state();
    let mut again =
        Sim::with_modules(&saved.scene, None, 1, Arc::new(Vec::new()), dir.path().into()).unwrap();
    again.restore(&saved).unwrap();
    assert_eq!(again.snapshot().to_text(), sim.snapshot().to_text());
    assert_eq!(again.state_hash(), sim.state_hash());
}

#[test]
fn wrong_values_and_outside_references_of_declared_components_are_refused() {
    let mut registry = engine_core::default_registry();
    registry.set_game(GameTypes::parse(COMPONENTS, |_| false).unwrap());
    let code = |components: serde_json::Value| {
        let e = scene::SceneEntity {
            id: 5,
            name: None,
            components: serde_json::from_value(components).unwrap(),
        };
        copy::copy_entities(&[e], 100, &registry).unwrap_err().0[0].code
    };
    assert_eq!(code(json!({ "Health": { "hp": "x" } })), "scene.field_type");
    assert_eq!(code(json!({ "Health": { "hq": 1 } })), "scene.unknown_field");
    assert_eq!(code(json!({ "Squad": { "leader": 9 } })), "prefab.outside_ref");
    assert_eq!(code(json!({ "Helth": {} })), "scene.unknown_component");
    let moved = [(5, 60)].into();
    let v = copy::renumber_value(&registry, "Squad", &json!({ "leader": 5, "others": [7] }), &moved);
    assert_eq!(v.unwrap(), Some(json!({ "leader": 60, "others": [7] })));
}
