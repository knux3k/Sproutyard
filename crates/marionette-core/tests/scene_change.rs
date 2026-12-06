//! A game's `SceneChange` request swaps the running scene after the tick (decision 0176).

use bevy_ecs::entity::Entity;
use marionette_core::module::SceneChange;
use marionette_core::scene::SceneId;
use marionette_core::{Sim, default_registry};
use serde_json::{Value, json};

fn scene(ids: &[u64]) -> String {
    let entities: Vec<Value> = ids
        .iter()
        .map(|id| json!({ "id": id, "name": format!("e{id}"), "components": {} }))
        .collect();
    json!({ "version": 1, "format": "marionette.scene", "resources": {}, "entities": entities }).to_string()
}

fn ids(sim: &mut Sim) -> Vec<u64> {
    let mut q = sim.world.query::<&SceneId>();
    let mut v: Vec<u64> = q.iter(&sim.world).map(|i| i.0).collect();
    v.sort_unstable();
    v
}

#[test]
fn a_requested_scene_replaces_the_running_one_after_the_tick() {
    let dir = std::env::temp_dir().join(format!("scene-change-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let next = dir.join("next.scene.json");
    std::fs::write(&next, scene(&[7, 8])).unwrap();

    let mut sim = Sim::from_text(&scene(&[1]), None, default_registry(), 1).unwrap();
    sim.step();
    assert_eq!(ids(&mut sim), [1]);
    sim.world.insert_resource(SceneChange {
        path: next.to_string_lossy().into_owned(),
    });
    sim.step();
    assert_eq!(ids(&mut sim), [7, 8]);
    assert_eq!(sim.tick(), 2, "the tick count carries over");
    assert!(
        sim.world
            .get_resource::<SceneChange>()
            .is_none_or(|c| c.path.is_empty())
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_missing_scene_leaves_the_world_and_records_an_event() {
    let mut sim = Sim::from_text(&scene(&[1]), None, default_registry(), 1).unwrap();
    sim.world.insert_resource(SceneChange {
        path: "/no/such/file.scene.json".into(),
    });
    sim.step();
    assert_eq!(ids(&mut sim), [1]);
    assert!(
        sim.events()
            .events
            .iter()
            .any(|e| e.kind == "scene_change_failed")
    );
    // The request is spent: the next tick does not try again.
    let before = sim.events().events.len();
    sim.step();
    assert_eq!(sim.events().events.len(), before);
}

// Scene composition (CORE-5, decisions 0348 and 0349).

use marionette_core::compose::{FromScene, GameState, SceneAdd, SceneAddRequest, SceneRemove};

/// A folder of scene files for one test, removed when dropped.
struct Dir(std::path::PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("compose-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }
    fn put(&self, file: &str, text: &str) -> String {
        let p = self.0.join(file);
        std::fs::write(&p, text).unwrap();
        p.to_string_lossy().into_owned()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn with_resources(ids: &[u64], resources: Value) -> String {
    let mut v: Value = serde_json::from_str(&scene(ids)).unwrap();
    v["resources"] = resources;
    v.to_string()
}

fn game(sim: &Sim) -> Option<String> {
    sim.world.get_resource::<GameState>().map(|g| g.data.clone())
}

fn change(sim: &mut Sim, path: &str) {
    sim.world.insert_resource(SceneChange { path: path.into() });
}

fn add(sim: &mut Sim, path: &str, tag: &str) {
    sim.world
        .get_resource_or_insert_with(SceneAdd::default)
        .list
        .push(SceneAddRequest {
            path: path.into(),
            tag: tag.into(),
        });
}

fn remove(sim: &mut Sim, tag: &str) {
    sim.world
        .get_resource_or_insert_with(SceneRemove::default)
        .tags
        .push(tag.into());
}

fn events(sim: &Sim, kind: &str) -> Vec<Value> {
    sim.events()
        .events
        .iter()
        .filter(|e| e.kind == kind)
        .map(|e| e.detail.clone())
        .collect()
}

#[test]
fn game_state_survives_a_scene_change_and_wins_over_the_new_file() {
    let dir = Dir::new("carry");
    let level2 = dir.put(
        "level2.scene.json",
        &with_resources(
            &[7],
            json!({ "GameState": { "data": "{\"score\":0,\"start\":true}" } }),
        ),
    );
    // A first level without game state takes the new file's starting values.
    let mut sim = Sim::from_text(&scene(&[1]), None, default_registry(), 1).unwrap();
    change(&mut sim, &level2);
    sim.step();
    assert_eq!(game(&sim).as_deref(), Some(r#"{"score":0,"start":true}"#));
    // A running world's state replaces the file's.
    sim.world
        .resource_mut::<GameState>()
        .set("score", json!(40))
        .unwrap();
    sim.world
        .resource_mut::<GameState>()
        .set("start", Value::Null)
        .unwrap();
    change(&mut sim, &level2);
    sim.step();
    assert_eq!(ids(&mut sim), [7]);
    assert_eq!(game(&sim).as_deref(), Some(r#"{"score":40}"#));
    // A failed change keeps it, and the add requests of that tick, in the old world.
    add(&mut sim, &level2, "x");
    change(&mut sim, "/no/such/file.scene.json");
    let before = sim.state_hash();
    sim.step();
    assert_eq!(game(&sim).as_deref(), Some(r#"{"score":40}"#));
    assert_eq!(events(&sim, "scene_change_failed").len(), 1);
    assert_ne!(
        before,
        sim.state_hash(),
        "the add still ran after the failed change"
    );
    assert_eq!(events(&sim, "scene_added").len(), 1);
}

#[test]
fn an_added_scene_gets_fresh_ids_moved_references_and_its_tag() {
    let dir = Dir::new("add");
    let hud = dir.put(
        "hud.scene.json",
        &json!({
            "format": "marionette.scene", "version": 1,
            "resources": { "FixedStep": { "dt": 0.5 } },
            "entities": [
                { "id": 1, "name": "panel", "components": { "Position": { "x": 1.0, "y": 0.0, "z": 0.0 } } },
                { "id": 2, "name": "pointer", "components": { "Follow": { "target": 1, "gain": 1.0 } } }
            ]
        })
        .to_string(),
    );
    let mut sim = Sim::from_text(&scene(&[1, 2, 3]), None, default_registry(), 1).unwrap();
    // A relative path resolves against the running scene's folder.
    let mut sim2 = Sim::with_modules(
        &scene(&[1]),
        None,
        1,
        std::sync::Arc::new(Vec::new()),
        dir.0.clone(),
    )
    .unwrap();
    add(&mut sim, &hud, "hud");
    add(&mut sim2, "hud.scene.json", "");
    sim.step();
    sim2.step();
    assert_eq!(ids(&mut sim), [1, 2, 3, 4, 5]);
    let follow = sim.snapshot().entities.into_iter().find(|e| e.id == 5).unwrap();
    assert_eq!(follow.components["Follow"]["target"], json!(4));
    assert_eq!(follow.components["FromScene"], json!({ "tag": "hud" }));
    assert_eq!(
        events(&sim, "scene_added"),
        [json!({ "path": hud, "tag": "hud", "first": 4, "count": 2 })]
    );
    // The file's resources are ignored and named once.
    assert_eq!(
        events(&sim, "scene_add_resources_ignored")[0]["resources"],
        json!(["FixedStep"])
    );
    assert!(
        sim.world
            .get_resource::<marionette_core::builtin::FixedStep>()
            .is_none_or(|s| s.dt != 0.5)
    );
    // An empty tag is the path.
    let tagged: Vec<String> = sim2
        .world
        .query::<&FromScene>()
        .iter(&sim2.world)
        .map(|f| f.tag.clone())
        .collect();
    assert_eq!(tagged, ["hud.scene.json", "hud.scene.json"]);
    // The request is spent.
    assert!(sim.world.resource::<SceneAdd>().list.is_empty());
}

#[test]
fn a_removal_takes_the_tagged_entities_and_their_children() {
    let dir = Dir::new("remove");
    let part = dir.put(
        "part.scene.json",
        &json!({
            "format": "marionette.scene", "version": 1,
            "entities": [
                { "id": 1, "name": "door", "components": { "Position": { "x": 0.0, "y": 0.0, "z": 0.0 } } }
            ]
        })
        .to_string(),
    );
    let mut sim = Sim::from_text(&scene(&[1]), None, default_registry(), 1).unwrap();
    add(&mut sim, &part, "a");
    add(&mut sim, &part, "b");
    sim.step();
    assert_eq!(ids(&mut sim), [1, 2, 3]);
    // A child the game put under an added entity goes with it.
    let (child, _) = marionette_core::copy::spawn_scene_entity(&mut sim.world, Some("knob"));
    sim.world
        .entity_mut(child)
        .insert(marionette_core::hierarchy::ChildOf {
            parent: marionette_core::builtin::SceneRef(2),
            translation: Default::default(),
            rotation: Default::default(),
            scale: marionette_core::spatial::Vec3 {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            },
        });
    remove(&mut sim, "a");
    remove(&mut sim, "nothing");
    sim.step();
    assert_eq!(ids(&mut sim), [1, 3]);
    assert_eq!(
        events(&sim, "scene_removed"),
        [
            json!({ "tag": "a", "count": 2 }),
            json!({ "tag": "nothing", "count": 0 })
        ]
    );
    // Removals run before adds: the same tag can be replaced in one tick, and ids are new.
    remove(&mut sim, "b");
    add(&mut sim, &part, "b");
    sim.step();
    assert_eq!(ids(&mut sim), [1, 5]);
}

#[test]
fn a_change_and_an_add_in_one_tick_add_into_the_new_scene() {
    let dir = Dir::new("change-add");
    let level = dir.put("level.scene.json", &scene(&[10]));
    let hud = dir.put("hud.scene.json", &scene(&[1]));
    let mut sim = Sim::from_text(&scene(&[1, 2]), None, default_registry(), 1).unwrap();
    change(&mut sim, &level);
    add(&mut sim, &hud, "hud");
    remove(&mut sim, "hud");
    sim.step();
    assert_eq!(ids(&mut sim), [10, 11]);
    assert!(
        events(&sim, "scene_removed").is_empty(),
        "removals go with the old scene"
    );
}

#[test]
fn a_failed_add_leaves_the_world_and_the_id_counter_as_they_were() {
    let dir = Dir::new("fail");
    let broken = dir.put(
        "broken.scene.json",
        &json!({
            "format": "marionette.scene", "version": 1,
            "entities": [ { "id": 1, "components": { "Follow": { "target": 9, "gain": 1.0 } } } ]
        })
        .to_string(),
    );
    let mut sim = Sim::from_text(&scene(&[1]), None, default_registry(), 1).unwrap();
    sim.step();
    let before = sim.state_hash();
    add(&mut sim, &broken, "x");
    add(&mut sim, "/no/such.scene.json", "y");
    sim.step();
    let failed = events(&sim, "scene_add_failed");
    assert_eq!(failed.len(), 2, "{failed:?}");
    assert!(
        failed[0]["error"]
            .as_str()
            .unwrap()
            .contains("prefab.outside_ref")
            || failed[0]["error"].as_str().unwrap().contains("9"),
        "{failed:?}"
    );
    assert_eq!(ids(&mut sim), [1]);
    assert!(
        sim.world
            .get_resource::<marionette_core::copy::SpawnIds>()
            .is_none()
    );
    // Only the tick moved (and the spent request).
    let mut again = Sim::from_text(&scene(&[1]), None, default_registry(), 1).unwrap();
    again.run(2);
    again.world.insert_resource(SceneAdd::default());
    assert_eq!(sim.state_hash(), again.state_hash());
    assert_ne!(before, sim.state_hash());
}

#[test]
fn game_state_and_added_entities_survive_a_save_and_restore() {
    let dir = Dir::new("save");
    let hud = dir.put("hud.scene.json", &scene(&[1, 2]));
    let mut sim = Sim::from_text(&scene(&[1]), None, default_registry(), 1).unwrap();
    sim.world.insert_resource(GameState::default());
    sim.world
        .resource_mut::<GameState>()
        .set("lives", json!(3))
        .unwrap();
    add(&mut sim, &hud, "hud");
    sim.step();
    let snap = sim.save_state();
    let hash = sim.state_hash();
    let mut back = Sim::from_text(&scene(&[1]), None, default_registry(), 1).unwrap();
    back.restore(&snap).unwrap();
    assert_eq!(back.state_hash(), hash);
    assert_eq!(game(&back).as_deref(), Some(r#"{"lives":3}"#));
    // The tag is saved, so a removal after the load finds the same entities.
    remove(&mut back, "hud");
    back.step();
    assert_eq!(ids(&mut back), [1]);
}

#[test]
fn adding_and_removing_a_large_scene_leaves_the_world_flat() {
    let dir = Dir::new("flat");
    let many: Vec<u64> = (1..=1000).collect();
    let big = dir.put("big.scene.json", &scene(&many));
    let mut sim = Sim::from_text(&scene(&[1]), None, default_registry(), 1).unwrap();
    for _ in 0..100 {
        add(&mut sim, &big, "big");
        sim.step();
        assert_eq!(sim.world.query::<&SceneId>().iter(&sim.world).count(), 1001);
        remove(&mut sim, "big");
        sim.step();
        assert_eq!(ids(&mut sim), [1]);
    }
    // Every entity (resources are entities too) is gone again, not only the scene ones.
    let all = |s: &mut Sim| s.world.query::<Entity>().iter(&s.world).count();
    let mut fresh = Sim::from_text(&scene(&[1]), None, default_registry(), 1).unwrap();
    fresh.step();
    add(&mut fresh, &big, "big");
    fresh.step();
    remove(&mut fresh, "big");
    fresh.step();
    assert_eq!(all(&mut sim), all(&mut fresh));
}
