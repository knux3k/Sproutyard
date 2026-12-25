//! Tile maps (decision 0440, package TWO-1): solid cells collide in 2D and 3D physics, an
//! edit rebuilds only its chunk, drawing makes one batch per chunk, and a snapshot taken
//! after runtime edits continues exactly like the run it was taken from.

use bevy_ecs::entity::Entity;
use engine_core::Sim;
use engine_core::scene::SceneId;
use engine_core::spatial::{QuadContext, SpriteBatch, SpriteDrawHooks, Transform};
use engine_tilemap::{TileMap, TileWorld, set_cell};
use serde_json::{Value, json};
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_tilemap::TileMapModule),
    ])
}

fn transform(t: [f32; 3], q: [f32; 4]) -> Value {
    json!({
        "translation": {"x": t[0], "y": t[1], "z": t[2]},
        "rotation": {"x": q[0], "y": q[1], "z": q[2], "w": q[3]},
        "scale": {"x": 1.0, "y": 1.0, "z": 1.0}
    })
}

fn tilemap(rows: &[String], at: Value) -> Value {
    json!({
        "TileMap": {
            "tileset": "builtin:atlas",
            "tile_size": {"width": 32, "height": 32},
            "cell_size": {"x": 1.0, "y": 1.0},
            "depth": 0.0,
            "color": {"r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0},
            "palette": [
                {"symbol": "#", "tile": 4, "solid": true, "one_way": false, "flip_x": false, "flip_y": false},
                {"symbol": "~", "tile": 1, "solid": false, "one_way": false, "flip_x": false, "flip_y": false}
            ],
            "layers": [{"rows": rows, "layer": 0}]
        },
        "Transform": at
    })
}

fn ball(at: [f32; 3]) -> Value {
    json!({
        "RigidBody": {"kind": "Dynamic", "linear_damping": 0.0, "angular_damping": 0.0, "gravity_scale": 1.0, "lock_rotations": false},
        "Collider": {"shape": {"Ball": {"radius": 0.4}}, "friction": 0.5, "restitution": 0.0, "density": 1.0, "sensor": false},
        "Transform": transform(at, [0.0, 0.0, 0.0, 1.0])
    })
}

fn scene(mode: &str, map: Value, balls: &[[f32; 3]]) -> String {
    let mut entities = vec![json!({"id": 1, "name": "map", "components": map})];
    for (i, b) in balls.iter().enumerate() {
        entities.push(json!({"id": 2 + i as u64, "components": ball(*b)}));
    }
    json!({
        "format": "marionette.scene",
        "version": 1,
        "resources": {
            "FixedStep": {"dt": 1.0 / 60.0},
            "PhysicsSettings": {"mode": mode, "gravity": {"x": 0.0, "y": -9.81, "z": 0.0}}
        },
        "entities": entities
    })
    .to_string()
}

fn sim(text: &str) -> Sim {
    Sim::with_modules(text, None, 1, modules(), std::env::temp_dir()).unwrap()
}

fn entity(sim: &mut Sim, id: u64) -> Entity {
    let mut q = sim.world.query::<(Entity, &SceneId)>();
    q.iter(&sim.world).find(|(_, i)| i.0 == id).unwrap().0
}

fn position(sim: &mut Sim, id: u64) -> [f32; 3] {
    let e = entity(sim, id);
    let t = sim.world.get::<Transform>(e).unwrap().translation;
    [t.x, t.y, t.z]
}

fn batches(sim: &Sim) -> Vec<SpriteBatch> {
    let hooks = sim.world.resource::<SpriteDrawHooks>().clone();
    let mut out = Vec::new();
    let ctx = QuadContext {
        alpha: 1.0,
        eye: [0.0; 3],
    };
    for h in &hooks.0 {
        h(&sim.world, &ctx, &mut out);
    }
    out
}

/// 2D: a floor row of 40 cells (two chunks wide) holds a ball; it becomes two boxes; a
/// hole cut under the ball lets it through, and only that chunk's boxes and batch change.
#[test]
fn solid_cells_hold_bodies_in_2d_and_an_edit_rebuilds_one_chunk() {
    let mut rows = vec![".".repeat(40); 3];
    rows.push("#".repeat(40));
    let text = scene(
        "Dim2",
        tilemap(&rows, transform([0.0; 3], [0.0, 0.0, 0.0, 1.0])),
        &[[2.5, 0.0, 0.0], [36.5, 0.0, 0.0]],
    );
    let mut sim = sim(&text);
    let info = engine_tilemap::info(&mut sim.world, 1).unwrap();
    assert_eq!(
        (info.width, info.height, info.chunks, info.boxes),
        (40, 4, 2, 2),
        "{info:?}"
    );
    sim.run(90);
    // Floor top at y = -3; ball radius 0.4.
    for id in [2, 3] {
        let y = position(&mut sim, id)[1];
        assert!((y - -2.6).abs() < 0.02, "ball {id} rests on the floor, y = {y}");
    }
    let before = batches(&sim);
    let map = entity(&mut sim, 1);
    set_cell(&mut sim.world, map, 0, 2, 3, '.').unwrap();
    // Unchanged cells write nothing.
    set_cell(&mut sim.world, map, 0, 39, 3, '#').unwrap();
    assert!(set_cell(&mut sim.world, map, 0, 40, 3, '#').is_err());
    sim.run(60);
    assert!(position(&mut sim, 2)[1] < -4.0, "ball 2 fell through the hole");
    assert!(
        (position(&mut sim, 3)[1] - -2.6).abs() < 0.02,
        "ball 3 still rests"
    );
    let info = engine_tilemap::info(&mut sim.world, 1).unwrap();
    assert_eq!(info.boxes, 3, "the left chunk's floor is now two boxes: {info:?}");
    let after = batches(&sim);
    assert_eq!((before.len(), after.len()), (2, 2));
    // Chunk 0 was rebuilt (a quad fewer); chunk 1 is the very same allocation.
    assert_eq!(after[0].vertices.len(), before[0].vertices.len() - 4);
    assert!(Arc::ptr_eq(&before[1].vertices, &after[1].vertices));
}

/// One-way cells (`=`, decision 0472) make their own boxes: a ball thrown up from below
/// passes through the ledge and lands on it, a ball dropped from above rests on it.
#[test]
fn one_way_cells_are_passed_from_below_and_landed_on() {
    let mut rows = vec![".".repeat(10); 7];
    rows[4] = "=====.....".to_string();
    rows.push("##########".to_string());
    let mut map = tilemap(&rows, transform([0.0; 3], [0.0, 0.0, 0.0, 1.0]));
    map["TileMap"]["palette"].as_array_mut().unwrap().push(
        json!({"symbol": "=", "tile": 2, "solid": true, "one_way": true, "flip_x": false, "flip_y": false}),
    );
    let mut text: Value =
        serde_json::from_str(&scene("Dim2", map, &[[2.5, -6.5, 0.0], [1.5, -1.0, 0.0]])).unwrap();
    text["entities"][1]["components"]["Velocity"] = json!({"x": 0.0, "y": 9.0, "z": 0.0});
    let mut sim = sim(&text.to_string());
    let info = engine_tilemap::info(&mut sim.world, 1).unwrap();
    assert_eq!(info.boxes, 2, "floor and ledge: {info:?}");
    let mut above = false;
    for _ in 0..240 {
        sim.step();
        above |= position(&mut sim, 2)[1] > -3.0;
    }
    assert!(above, "the thrown ball rose past the ledge");
    // Ledge top at y = -4; ball radius 0.4.
    for id in [2, 3] {
        let y = position(&mut sim, id)[1];
        assert!((y - -3.6).abs() < 0.02, "ball {id} rests on the ledge, y = {y}");
    }
}

/// 3D: the same floor turned flat (-90 degrees about X) stops a falling ball on its top.
#[test]
fn solid_cells_hold_bodies_in_3d() {
    let rows = vec!["#####".to_string(); 5];
    let s = std::f32::consts::FRAC_1_SQRT_2;
    let text = scene(
        "Dim3",
        tilemap(&rows, transform([0.0; 3], [-s, 0.0, 0.0, s])),
        &[[2.5, 3.0, 2.5]],
    );
    let mut sim = sim(&text);
    sim.run(120);
    let p = position(&mut sim, 2);
    // Boxes rise one cell (depth 0 = cell width) above the map's plane at y = 0.
    assert!(
        (p[1] - 1.4).abs() < 0.02 && (p[2] - 2.5).abs() < 0.01,
        "ball at {p:?}"
    );
    assert_eq!(engine_tilemap::info(&mut sim.world, 1).unwrap().boxes, 1);
}

/// Edits made at run time are scene data: a snapshot keeps them, the bodies match, and the
/// restored run ends exactly like the original.
#[test]
fn a_snapshot_after_edits_continues_identically() {
    let mut rows = vec![".".repeat(12); 3];
    rows.push("#".repeat(12));
    let text = scene(
        "Dim2",
        tilemap(&rows, transform([0.0; 3], [0.0, 0.0, 0.0, 1.0])),
        &[[2.5, 0.0, 0.0], [8.5, 0.0, 0.0]],
    );
    let mut a = sim(&text);
    a.run(40);
    let map = entity(&mut a, 1);
    set_cell(&mut a.world, map, 0, 8, 3, '.').unwrap();
    a.run(5);
    let snap = a.save_state();
    // A change after the snapshot that the restore must undo.
    set_cell(&mut a.world, map, 0, 2, 3, '.').unwrap();
    let mut b = sim(&text);
    b.restore(&snap).unwrap();
    let map_a = entity(&mut a, 1);
    set_cell(&mut a.world, map_a, 0, 2, 3, '#').unwrap();
    a.run(100);
    b.run(100);
    assert_eq!(a.state_hash(), b.state_hash());
    assert!(
        position(&mut b, 3)[1] < -4.0,
        "ball 3 fell through the hole made before the snapshot"
    );
    assert!((position(&mut b, 2)[1] - -2.6).abs() < 0.02);
    let tw = b.world.resource::<TileWorld>();
    assert!(tw.info(1, (12, 4, 1)).is_some_and(|i| i.boxes == 2));
}

/// A broken map is refused at load with a code naming the map, and a broken edit at run time
/// stops drawing it and reports `tilemap_error` instead of failing the tick.
#[test]
fn malformed_maps_are_reported() {
    let rows = vec!["###".to_string(), "##".to_string()];
    let text = scene(
        "Dim2",
        tilemap(&rows, transform([0.0; 3], [0.0, 0.0, 0.0, 1.0])),
        &[],
    );
    let err = Sim::with_modules(&text, None, 1, modules(), std::env::temp_dir())
        .err()
        .unwrap();
    let d = &err.0[0];
    assert_eq!((d.code, d.entity), ("tilemap.map", Some(1)), "{d:?}");
    assert!(d.message.contains("row 1"), "{}", d.message);

    let rows = vec!["###".to_string(); 2];
    let mut s = sim(&scene(
        "Dim2",
        tilemap(&rows, transform([0.0; 3], [0.0, 0.0, 0.0, 1.0])),
        &[],
    ));
    let e = entity(&mut s, 1);
    s.world.get_mut::<TileMap>(e).unwrap().layers[0].rows[1].push('#');
    // The map stays broken: it is reported once, not again every tick.
    for _ in 0..10 {
        s.step();
    }
    let log = s.world.resource::<engine_core::module::EventLog>();
    assert_eq!(log.events.iter().filter(|e| e.kind == "tilemap_error").count(), 1);
    assert!(batches(&s).is_empty());
}

/// An edit that leaves fewer boxes and names a tile past the tileset removes every box of the
/// map, not only the new ones: no collider is left behind with no owner.
#[test]
fn a_broken_edit_leaves_no_colliders() {
    let rows = vec!["#~#~#~#".to_string()];
    let mut map = tilemap(&rows, transform([0.0; 3], [0.0, 0.0, 0.0, 1.0]));
    map["TileMap"]["palette"].as_array_mut().unwrap().push(json!(
        {"symbol": "X", "tile": 9999, "solid": false, "one_way": false, "flip_x": false, "flip_y": false}
    ));
    let mut s = sim(&scene("Dim2", map, &[]));
    s.step();
    assert_eq!(engine_physics::body_count(&s.world), 4);
    let e = entity(&mut s, 1);
    s.world.get_mut::<TileMap>(e).unwrap().layers[0].rows[0] = "#~~~~~X".to_string();
    s.step();
    assert_eq!(engine_physics::body_count(&s.world), 0);
}
