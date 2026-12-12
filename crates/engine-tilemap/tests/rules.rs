//! Animated tiles, edge tiles and parallax of tile maps (decision 0446, package TWO-4): an
//! animation rebuilds only the chunks that hold animated cells, an edit next to a chunk border
//! redraws the neighbour chunk too, parallax moves shared batches without copying them, and a
//! rule table that does not fit the palette is refused with a message that names the entry.

use bevy_ecs::entity::Entity;
use engine_core::Sim;
use engine_core::scene::SceneId;
use engine_core::spatial::{QuadContext, SpriteBatch, SpriteDrawHooks};
use engine_tilemap::{TileMap, set_cell};
use serde_json::{Value, json};
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_tilemap::TileMapModule),
    ])
}

fn palette() -> Value {
    json!([
        {"symbol": "#", "tile": 4, "solid": true, "one_way": false, "flip_x": false, "flip_y": false},
        {"symbol": "~", "tile": 1, "solid": false, "one_way": false, "flip_x": false, "flip_y": false}
    ])
}

fn scene(rows: &[String], rules: Value, extra: Value) -> String {
    let mut components = json!({
        "TileMap": {
            "tileset": "builtin:atlas",
            "tile_size": {"width": 32, "height": 32},
            "cell_size": {"x": 1.0, "y": 1.0},
            "depth": 0.0,
            "color": {"r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0},
            "palette": palette(),
            "layers": [{"rows": rows, "layer": 0}]
        },
        "TileRules": rules,
        "Transform": {
            "translation": {"x": 0.0, "y": 0.0, "z": 0.0},
            "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
            "scale": {"x": 1.0, "y": 1.0, "z": 1.0}
        }
    });
    if let (Some(c), Some(e)) = (components.as_object_mut(), extra.as_object()) {
        c.extend(e.clone());
    }
    json!({
        "format": "marionette.scene",
        "version": 1,
        "resources": {
            "FixedStep": {"dt": 1.0 / 60.0},
            "PhysicsSettings": {"mode": "Dim2", "gravity": {"x": 0.0, "y": -9.81, "z": 0.0}}
        },
        "entities": [{"id": 1, "name": "map", "components": components}]
    })
    .to_string()
}

fn sim(text: &str) -> Sim {
    Sim::with_modules(text, None, 1, modules(), std::env::temp_dir()).unwrap()
}

fn map_entity(sim: &mut Sim) -> Entity {
    let mut q = sim.world.query::<(Entity, &SceneId, &TileMap)>();
    q.iter(&sim.world).next().unwrap().0
}

fn batches(sim: &Sim, eye: [f32; 3]) -> Vec<SpriteBatch> {
    let hooks = sim.world.resource::<SpriteDrawHooks>().clone();
    let mut out = Vec::new();
    let ctx = QuadContext { alpha: 1.0, eye };
    for h in &hooks.0 {
        h(&sim.world, &ctx, &mut out);
    }
    out
}

/// The atlas holds 8 tiles (4 across), so the sixteen masks map onto it: all tile 0, except
/// mask 10 (east and west joined) which draws tile 5 and mask 8 (west only) tile 7.
fn edge_rule() -> Value {
    let mut tiles = vec![0u32; 16];
    tiles[10] = 5;
    tiles[8] = 7;
    json!({"symbol": "#", "joins": "", "outside": false, "tiles": tiles})
}

#[test]
fn an_animation_rebuilds_only_the_chunks_with_animated_cells() {
    // 64 cells wide: chunk 0 holds water, chunk 1 only wall.
    let mut row = "~".repeat(8) + &".".repeat(24);
    row += &"#".repeat(32);
    let rows = vec![row; 2];
    let rules = json!({"animations": [{"symbol": "~", "tiles": [1, 2, 3], "ticks": 5}], "edges": []});
    let mut sim = sim(&scene(&rows, rules, json!({})));
    let first = batches(&sim, [0.0; 3]);
    assert_eq!(first.len(), 2);
    sim.run(4);
    let same = batches(&sim, [0.0; 3]);
    assert!(
        Arc::ptr_eq(&first[0].vertices, &same[0].vertices),
        "no new frame yet"
    );
    // The frame follows the tick that just ran (the clock reads 5 in the sixth tick).
    sim.run(2);
    let next = batches(&sim, [0.0; 3]);
    assert!(
        !Arc::ptr_eq(&first[0].vertices, &next[0].vertices),
        "the water chunk drew its next frame"
    );
    assert_ne!(first[0].vertices[0].uv, next[0].vertices[0].uv);
    assert!(
        Arc::ptr_eq(&first[1].vertices, &next[1].vertices),
        "the wall chunk was not rebuilt"
    );
    // The frame is a function of the tick: three frames of five ticks come round again.
    sim.run(10);
    // 16 ticks run: the clock read 15 in the last, 15 / 5 = 3 steps, back at frame 0.
    let round = batches(&sim, [0.0; 3]);
    assert_eq!(first[0].vertices[0].uv, round[0].vertices[0].uv);
    assert_eq!(engine_tilemap::info(&mut sim.world, 1).unwrap().boxes, 1);
}

#[test]
fn an_edit_beside_a_chunk_border_redraws_the_neighbour_chunk() {
    let rows = vec!["#".repeat(96); 1];
    let rules = json!({"animations": [], "edges": [edge_rule()]});
    let mut sim = sim(&scene(&rows, rules, json!({})));
    let before = batches(&sim, [0.0; 3]);
    assert_eq!(before.len(), 3);
    let map = map_entity(&mut sim);
    // Cell 32 is the first of chunk 1; cell 31, the last of chunk 0, loses its east neighbour.
    set_cell(&mut sim.world, map, 0, 32, 0, '.').unwrap();
    sim.run(1);
    let after = batches(&sim, [0.0; 3]);
    assert!(
        !Arc::ptr_eq(&before[0].vertices, &after[0].vertices),
        "chunk 0 changed"
    );
    assert!(
        !Arc::ptr_eq(&before[1].vertices, &after[1].vertices),
        "chunk 1 changed"
    );
    assert!(
        Arc::ptr_eq(&before[2].vertices, &after[2].vertices),
        "chunk 2 is the same"
    );
    // Cell 31 had both neighbours (mask 10, tile 5: column 1 of 4) and now joins west only
    // (mask 8, tile 7: column 3): its quad is the 32nd of the chunk, first corner at the left.
    let u = |b: &SpriteBatch| b.vertices[31 * 4].uv[0];
    assert!((u(&before[0]) - 0.25).abs() < 0.01, "{}", u(&before[0]));
    assert!((u(&after[0]) - 0.75).abs() < 0.01, "{}", u(&after[0]));
}

#[test]
fn parallax_moves_shared_batches_without_copying_them() {
    let rows = vec!["#".repeat(4); 2];
    let rules = json!({"animations": [], "edges": []});
    let extra = json!({"Parallax": {"factor": {"x": 0.5, "y": 0.25}}});
    let sim = sim(&scene(&rows, rules, extra));
    let near = batches(&sim, [0.0; 3]);
    let far = batches(&sim, [10.0, 8.0, 5.0]);
    assert_eq!(near[0].offset, [0.0; 3]);
    assert_eq!(far[0].offset, [5.0, 2.0, 0.0]);
    assert!(Arc::ptr_eq(&near[0].vertices, &far[0].vertices));
    assert_eq!(near[0].bounds, far[0].bounds);
}

#[test]
fn rules_that_do_not_fit_the_palette_are_refused() {
    let rows = vec!["#".repeat(4)];
    let mut short = edge_rule();
    short["tiles"] = json!([0, 1, 2]);
    let text = scene(&rows, json!({"animations": [], "edges": [short]}), json!({}));
    let err = Sim::with_modules(&text, None, 1, modules(), std::env::temp_dir())
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(err.contains("16 tile numbers"), "{err}");
    let rules = json!({"animations": [{"symbol": "?", "tiles": [1], "ticks": 1}], "edges": []});
    let err = Sim::with_modules(
        &scene(&rows, rules, json!({})),
        None,
        1,
        modules(),
        std::env::temp_dir(),
    )
    .err()
    .map(|e| e.to_string())
    .unwrap_or_default();
    assert!(err.contains("not a palette symbol"), "{err}");
}
