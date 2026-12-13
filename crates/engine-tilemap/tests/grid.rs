//! Grid maps in 3D (decisions 0436 and 0437, package WLD-7): a 64 x 64 x 4 level is one
//! entity with merged boxes, it collides like the same level made of one box entity per
//! cell, an edit rebuilds only its chunk, boxed-in blocks are not drawn, prefabs and turns
//! place their parts, and a snapshot taken after edits continues identically.

use bevy_ecs::entity::Entity;
use engine_core::Sim;
use engine_core::scene::SceneId;
use engine_core::spatial::{BulkDraw, BulkDrawContext, BulkDrawHooks, Transform};
use engine_tilemap::grid::{self, GridMap};
use serde_json::{Value, json};
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_tilemap::GridMapModule),
    ])
}

fn transform(t: [f32; 3]) -> Value {
    json!({
        "translation": {"x": t[0], "y": t[1], "z": t[2]},
        "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
        "scale": {"x": 1.0, "y": 1.0, "z": 1.0}
    })
}

fn kind(symbol: &str, model: &str, solid: bool, block: bool) -> Value {
    json!({
        "symbol": symbol, "model": model, "prefab": "", "turn": 0, "solid": solid, "block": block,
        "offset": {"x": 0.0, "y": 0.0, "z": 0.0}, "scale": {"x": 1.0, "y": 1.0, "z": 1.0},
        "color": {"r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0}
    })
}

fn gridmap(layers: &[Vec<String>], at: [f32; 3]) -> Value {
    json!({
        "GridMap": {
            "cell_size": {"x": 1.0, "y": 1.0, "z": 1.0},
            "palette": [
                kind("#", "primitive:cube", true, true),
                kind("t", "primitive:sphere", false, false)
            ],
            "layers": layers.iter().map(|rows| json!({"rows": rows})).collect::<Vec<_>>()
        },
        "Transform": transform(at)
    })
}

fn ball(at: [f32; 3], v: [f32; 3]) -> Value {
    json!({
        "RigidBody": {"kind": "Dynamic", "linear_damping": 0.0, "angular_damping": 0.0, "gravity_scale": 1.0, "lock_rotations": false},
        "Collider": {"shape": {"Ball": {"radius": 0.3}}, "friction": 0.5, "restitution": 0.0, "density": 1.0, "sensor": false},
        "Transform": transform(at),
        "Velocity": {"x": v[0], "y": v[1], "z": v[2]}
    })
}

/// A fixed unit box at a cell's centre, as a level built of separate entities has it.
fn cell_box(at: [f32; 3]) -> Value {
    json!({
        "RigidBody": {"kind": "Fixed", "linear_damping": 0.0, "angular_damping": 0.0, "gravity_scale": 1.0, "lock_rotations": false},
        "Collider": {"shape": {"Cuboid": {"half_extents": {"x": 0.5, "y": 0.5, "z": 0.5}}}, "friction": 0.6, "restitution": 0.0, "density": 1.0, "sensor": false},
        "Transform": transform(at)
    })
}

fn scene(level: Vec<Value>, balls: &[([f32; 3], [f32; 3])], resources: Value) -> String {
    let mut entities: Vec<Value> = level;
    for (i, (p, v)) in balls.iter().enumerate() {
        entities.push(json!({"id": 1000 + i as u64, "components": ball(*p, *v)}));
    }
    let mut res = json!({
        "FixedStep": {"dt": 1.0 / 60.0},
        "PhysicsSettings": {"mode": "Dim3", "gravity": {"x": 0.0, "y": -9.81, "z": 0.0}}
    });
    if let (Some(r), Some(extra)) = (res.as_object_mut(), resources.as_object()) {
        r.extend(extra.clone());
    }
    json!({"format": "marionette.scene", "version": 1, "resources": res, "entities": entities}).to_string()
}

fn sim_in(text: &str, dir: std::path::PathBuf) -> Sim {
    Sim::with_modules(text, None, 1, modules(), dir).unwrap_or_else(|e| panic!("{e}"))
}

fn sim(text: &str) -> Sim {
    sim_in(text, std::env::temp_dir())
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

fn draws(sim: &Sim) -> Vec<BulkDraw> {
    let hooks = sim.world.resource::<BulkDrawHooks>().clone();
    let mut out = Vec::new();
    let ctx = BulkDrawContext {
        alpha: 1.0,
        eye: None,
        forward: None,
    };
    for h in &hooks.0 {
        h(&sim.world, &ctx, &mut out);
    }
    out
}

/// A small test level: a floor, walls of two and three layers, a step, a pillar and a gap,
/// layer by layer (bottom first), row 0 first.
fn level() -> Vec<Vec<String>> {
    let floor: Vec<String> = (0..12)
        .map(|z| {
            if z == 6 {
                "####..######".into()
            } else {
                "#".repeat(12)
            }
        })
        .collect();
    let mut l1 = vec![".".repeat(12); 12];
    let mut l2 = vec![".".repeat(12); 12];
    l1[0] = "#".repeat(12);
    l2[0] = "#".repeat(12);
    l1[3] = "...###......".into();
    l1[9] = ".........#..".into();
    l2[9] = ".........#..".into();
    l1[4] = ".t..........".into();
    vec![floor, l1, l2]
}

/// The same level as one box entity per solid cell.
fn level_as_boxes(layers: &[Vec<String>], at: [f32; 3]) -> Vec<Value> {
    let mut out = Vec::new();
    let mut id = 1;
    for (l, rows) in layers.iter().enumerate() {
        for (z, row) in rows.iter().enumerate() {
            for (x, b) in row.bytes().enumerate() {
                if b == b'#' {
                    let p = [
                        at[0] + x as f32 + 0.5,
                        at[1] + l as f32 + 0.5,
                        at[2] + z as f32 + 0.5,
                    ];
                    out.push(json!({"id": id, "components": cell_box(p)}));
                    id += 1;
                }
            }
        }
    }
    out
}

/// Balls dropped over the level (map-local places): on open floor, on a corner where four
/// cells meet, onto the step, onto the back wall's top, onto the pillar, into the gap, and
/// onto the step's edge.
const DROPS: [[f32; 3]; 7] = [
    [2.5, 3.0, 2.5],
    [3.0, 3.0, 8.0],
    [4.0, 4.0, 3.5],
    [6.0, 5.0, 0.5],
    [9.5, 5.0, 9.5],
    [4.5, 3.0, 6.5],
    [5.0, 4.0, 3.05],
];

/// A ball rolled along the floor across seven cell borders into the back wall (place,
/// velocity). A level of separate boxes has inner edges at those borders that a fast ball
/// can catch on; a ball that bounces off a wall at speed after that can end centimetres
/// apart (decision 0436), so the rolls kept here are the ones that end against a wall.
const ROLLS: [([f32; 3], [f32; 3]); 1] = [([8.5, 1.3, 8.5], [0.0, 0.0, -6.0])];

/// Done when: the level collides exactly like the same level made of separate boxes. Eight
/// balls dropped and rolled over both versions (resting on a corner of four cells, a step,
/// its edge, a wall top and a pillar, falling into a gap, rolled across seven borders into a
/// wall) end within 0.1 mm of each other after three seconds, and rays cast down and
/// sideways hit at the same distances.
#[test]
fn collides_like_the_same_level_of_separate_boxes() {
    let at = [-3.0, 0.0, -2.0];
    let layers = level();
    let local: Vec<([f32; 3], [f32; 3])> = DROPS
        .iter()
        .map(|p| (*p, [0.0; 3]))
        .chain(ROLLS.iter().copied())
        .collect();
    let balls: Vec<([f32; 3], [f32; 3])> = local
        .iter()
        .map(|(p, v)| ([p[0] + at[0], p[1] + at[1], p[2] + at[2]], *v))
        .collect();
    let mut merged = sim(&scene(
        vec![json!({"id": 1, "components": gridmap(&layers, at)})],
        &balls,
        json!({}),
    ));
    let mut boxes = sim(&scene(level_as_boxes(&layers, at), &balls, json!({})));
    let info = grid::info(&mut merged.world, 1).unwrap();
    let cells = layers
        .iter()
        .flatten()
        .map(|r| r.bytes().filter(|b| *b == b'#').count())
        .sum::<usize>();
    assert!(
        info.boxes * 8 < cells,
        "{} cells merge into {} boxes",
        cells,
        info.boxes
    );
    for _ in 0..180 {
        merged.step();
        boxes.step();
    }
    for i in 0..balls.len() as u64 {
        let a = position(&mut merged, 1000 + i);
        let b = position(&mut boxes, 1000 + i);
        let d = (0..3).map(|k| (a[k] - b[k]).abs()).fold(0.0f32, f32::max);
        assert!(d < 1e-4, "ball {i}: merged {a:?}, separate boxes {b:?}");
    }
    // Ball 5 fell through the gap; ball 0 rests on the floor (top at y = 1), ball 7 against
    // the back wall (its face at z = 1).
    assert!(position(&mut merged, 1005)[1] < -1.0);
    assert!((position(&mut merged, 1007)[2] - (at[2] + 1.3)).abs() < 0.01);
    assert!((position(&mut merged, 1000)[1] - 1.3).abs() < 0.01);
    // Rays, in both levels without balls: straight down on every column, and along +X on
    // every row of layer 1.
    let mut merged = sim(&scene(
        vec![json!({"id": 1, "components": gridmap(&layers, at)})],
        &[],
        json!({}),
    ));
    let mut boxes = sim(&scene(level_as_boxes(&layers, at), &[], json!({})));
    // One step puts the colliders into the query structures.
    merged.step();
    boxes.step();
    let ray = |s: &Sim, from: [f32; 3], dir: [f32; 3]| {
        engine_physics::raycast_first(&s.world, from, dir, 20.0, Default::default())
    };
    let mut rays = 0;
    for z in 0..12 {
        for x in 0..12 {
            let from = [at[0] + x as f32 + 0.5, 6.0, at[2] + z as f32 + 0.5];
            let a = ray(&merged, from, [0.0, -1.0, 0.0]);
            let b = ray(&boxes, from, [0.0, -1.0, 0.0]);
            assert_eq!(a.is_some(), b.is_some(), "column {x},{z}");
            if let (Some(a), Some(b)) = (a, b) {
                assert!((a.distance - b.distance).abs() < 1e-4, "column {x},{z}");
                rays += 1;
            }
        }
        let from = [at[0] - 1.0, 1.5, at[2] + z as f32 + 0.5];
        let a = ray(&merged, from, [1.0, 0.0, 0.0]);
        let b = ray(&boxes, from, [1.0, 0.0, 0.0]);
        assert_eq!(
            a.map(|h| (h.distance * 1e4).round()),
            b.map(|h| (h.distance * 1e4).round()),
            "row {z}"
        );
    }
    assert_eq!(rays, 142, "every column but the gap's hits");
}

/// A 64 x 64 x 4 dungeon: a floor, a ring of walls three layers high, inner walls every
/// eight cells with doors, and pillars. One entity, sixteen chunks, a few hundred boxes for
/// about 6,000 solid cells.
pub fn dungeon() -> Vec<Vec<String>> {
    let mut layers = vec![vec!["#".repeat(64); 64]];
    for l in 1..4 {
        let rows: Vec<String> = (0..64)
            .map(|z| {
                (0..64)
                    .map(|x| {
                        let ring = x == 0 || z == 0 || x == 63 || z == 63;
                        let inner = (x % 8 == 0 || z % 8 == 0) && (x % 8 != 4 && z % 8 != 4);
                        let pillar = x % 8 == 4 && z % 8 == 4 && l < 3;
                        if ring || (inner && l < 3) || pillar {
                            '#'
                        } else {
                            '.'
                        }
                    })
                    .collect()
            })
            .collect();
        layers.push(rows);
    }
    layers
}

#[test]
fn a_64_by_64_by_4_map_is_one_entity_with_merged_boxes() {
    let layers = dungeon();
    let text = scene(
        vec![json!({"id": 1, "components": gridmap(&layers, [0.0; 3])})],
        &[],
        json!({}),
    );
    let mut s = sim(&text);
    let info = grid::info(&mut s.world, 1).unwrap();
    let cells: usize = layers
        .iter()
        .flatten()
        .map(|r| r.bytes().filter(|b| *b == b'#').count())
        .sum();
    assert_eq!(
        (info.width, info.depth, info.layers, info.chunks),
        (64, 64, 4, 16)
    );
    assert!(cells > 5000 && info.boxes < 1000, "{cells} cells, {info:?}");
    // Boxed-in floor cells under walls are not drawn.
    assert!(info.copies < cells, "{cells} cells, {info:?}");
    let d = draws(&s);
    assert_eq!(d.len(), info.draws);
    assert_eq!(d.iter().map(|d| d.transforms.len()).sum::<usize>(), info.copies);
    assert!(d.iter().all(|d| d.asset == "primitive:cube"));
}

/// An edit inside a chunk rebuilds that chunk's copies and boxes only; an edit on a chunk's
/// border also redraws the chunk beside it (a block there may now show), and nothing else.
#[test]
fn an_edit_rebuilds_only_its_chunk() {
    let layers = dungeon();
    let mut s = sim(&scene(
        vec![json!({"id": 1, "components": gridmap(&layers, [0.0; 3])})],
        &[],
        json!({}),
    ));
    let map = entity(&mut s, 1);
    s.step();
    let before = grid::rebuilds(&s.world);
    grid::set_cell(&mut s.world, map, 1, 20, 21, '#').unwrap();
    s.step();
    let after = grid::rebuilds(&s.world);
    assert_eq!([after[0] - before[0], after[1] - before[1]], [1, 1]);
    // Unchanged cells write nothing; outside cells are refused.
    grid::set_cell(&mut s.world, map, 1, 20, 21, '#').unwrap();
    assert!(grid::set_cell(&mut s.world, map, 4, 0, 0, '#').is_err());
    assert!(grid::set_cell(&mut s.world, map, 0, 64, 0, '#').is_err());
    s.step();
    assert_eq!(grid::rebuilds(&s.world), after);
    // Column 15 is the last of chunk 0: chunk 1 is redrawn as well.
    grid::set_cell(&mut s.world, map, 0, 15, 5, '.').unwrap();
    s.step();
    let border = grid::rebuilds(&s.world);
    assert_eq!([border[0] - after[0], border[1] - after[1]], [2, 1]);
    assert_eq!(grid::get_cell(&s.world, map, 0, 15, 5), Some('.'));
}

/// A block shows when a neighbour is opened: digging the cell above a boxed-in floor cell
/// makes the floor cell drawn.
#[test]
fn boxed_in_blocks_are_drawn_once_uncovered() {
    let layers = vec![vec!["###".to_string(); 3]; 3];
    let mut s = sim(&scene(
        vec![json!({"id": 1, "components": gridmap(&layers, [0.0; 3])})],
        &[],
        json!({}),
    ));
    let info = grid::info(&mut s.world, 1).unwrap();
    assert_eq!((info.copies, info.boxes), (26, 1), "only the centre is hidden");
    let map = entity(&mut s, 1);
    grid::set_cell(&mut s.world, map, 2, 1, 1, '.').unwrap();
    s.step();
    let info = grid::info(&mut s.world, 1).unwrap();
    assert_eq!(info.copies, 26, "the top centre is gone and the centre now shows");
    assert!(info.boxes > 1);
}

/// Turns are exact quarter turns, offsets move in the turned frame, and a prefab draws every
/// part with a model where the file places it.
#[test]
fn turns_offsets_and_prefab_parts_place_copies() {
    let dir = std::env::temp_dir().join(format!("sproutyard-gridmap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let part = |id: u64, parent: u64, t: [f32; 3], asset: &str| {
        json!({"id": id, "components": {
            "Transform": transform([0.0; 3]),
            "ChildOf": {"parent": parent, "translation": {"x": t[0], "y": t[1], "z": t[2]},
                "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
                "scale": {"x": 1.0, "y": 1.0, "z": 1.0}},
            "Model": {"asset": asset},
            "Material": {"base_color": {"r": 0.5, "g": 0.25, "b": 0.0, "a": 1.0}, "metallic": 0.0, "roughness": 0.5}
        }})
    };
    let prefab = json!({"format": "marionette.prefab", "version": 1, "entities": [
        {"id": 1, "name": "lamp", "components": {"Transform": transform([7.0, 7.0, 7.0])}},
        part(2, 1, [0.0, 0.5, 0.0], "primitive:cylinder"),
        part(3, 2, [0.0, 0.5, 0.0], "primitive:sphere")
    ]});
    std::fs::write(dir.join("lamp.prefab.json"), prefab.to_string()).unwrap();
    let mut map = gridmap(&[vec!["W.L".to_string()]], [10.0, 0.0, 0.0]);
    let mut wall = kind("W", "primitive:cube", true, false);
    wall["turn"] = json!(1);
    wall["offset"] = json!({"x": 0.25, "y": 0.0, "z": 0.0});
    wall["color"] = json!({"r": 0.2, "g": 0.2, "b": 0.2, "a": 1.0});
    let mut lamp = kind("L", "", false, false);
    lamp["prefab"] = json!("lamp.prefab.json");
    map["GridMap"]["palette"] = json!([wall, lamp]);
    let text = scene(
        vec![json!({"id": 1, "components": map})],
        &[],
        json!({"PrefabSet": {"files": ["lamp.prefab.json"]}}),
    );
    let s = sim_in(&text, dir.clone());
    let d = draws(&s);
    assert_eq!(d.len(), 3, "{d:?}");
    // The wall: a quarter turn sends +X to -Z; its offset moves it 0.25 toward -Z.
    let w = &d[0];
    assert_eq!(w.transforms.len(), 1);
    assert_eq!(
        w.transforms[0],
        [0.0, 0.0, -1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 10.5, 0.5, 0.25]
    );
    assert_eq!(w.material.map(|m| m.roughness), Some(0.85));
    // The lamp: a post half a unit up from the cell centre, its globe a unit up; the root's
    // own place in the file is not used.
    let (post, globe) = (&d[1], &d[2]);
    assert_eq!(
        (post.asset.as_str(), globe.asset.as_str()),
        ("primitive:cylinder", "primitive:sphere")
    );
    assert_eq!(&post.transforms[0][9..], &[12.5, 1.0, 0.5]);
    assert_eq!(&globe.transforms[0][9..], &[12.5, 1.5, 0.5]);
    assert_eq!(post.material.map(|m| m.base_color.g), Some(0.25));

    // A prefab the scene does not load is refused with the map's code.
    let mut bad: Value = serde_json::from_str(&text).unwrap();
    bad["resources"].as_object_mut().unwrap().remove("PrefabSet");
    let err = Sim::with_modules(&bad.to_string(), None, 1, modules(), dir.clone())
        .err()
        .unwrap();
    assert_eq!(err.0[0].code, "gridmap.map");
    assert!(err.0[0].message.contains("PrefabSet"), "{}", err.0[0].message);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Edits made at run time are scene data: a snapshot keeps them, the bodies match, and the
/// restored run ends exactly like the original.
#[test]
fn a_snapshot_after_edits_continues_identically() {
    let layers = vec![vec!["#".repeat(20); 6]];
    let text = scene(
        vec![json!({"id": 1, "components": gridmap(&layers, [0.0; 3])})],
        &[([2.5, 2.0, 2.5], [0.0; 3]), ([17.5, 2.0, 2.5], [0.0; 3])],
        json!({}),
    );
    let mut a = sim(&text);
    a.run(40);
    let map = entity(&mut a, 1);
    grid::set_cell(&mut a.world, map, 0, 17, 2, '.').unwrap();
    a.run(5);
    let snap = a.save_state();
    // A change after the snapshot that the restore must undo.
    grid::set_cell(&mut a.world, map, 0, 2, 2, '.').unwrap();
    let mut b = sim(&text);
    b.restore(&snap).unwrap();
    let map_a = entity(&mut a, 1);
    grid::set_cell(&mut a.world, map_a, 0, 2, 2, '#').unwrap();
    a.run(100);
    b.run(100);
    assert_eq!(a.state_hash(), b.state_hash());
    assert!(position(&mut b, 1001)[1] < -2.0, "ball 1 fell through the hole");
    assert!((position(&mut b, 1000)[1] - 1.3).abs() < 0.01);
}

/// A broken map is refused at load with a code naming the map, and a broken edit at run time
/// stops drawing it and reports `gridmap_error` instead of failing the tick.
#[test]
fn malformed_maps_are_reported() {
    let layers = vec![vec!["###".to_string(); 2], vec!["###".to_string()]];
    let text = scene(
        vec![json!({"id": 1, "components": gridmap(&layers, [0.0; 3])})],
        &[],
        json!({}),
    );
    let err = Sim::with_modules(&text, None, 1, modules(), std::env::temp_dir())
        .err()
        .unwrap();
    let d = &err.0[0];
    assert_eq!((d.code, d.entity), ("gridmap.map", Some(1)), "{d:?}");
    assert!(d.message.contains("layer 1"), "{}", d.message);

    let layers = vec![vec!["###".to_string(); 2]];
    let mut s = sim(&scene(
        vec![json!({"id": 1, "components": gridmap(&layers, [0.0; 3])})],
        &[],
        json!({}),
    ));
    let e = entity(&mut s, 1);
    s.world.get_mut::<GridMap>(e).unwrap().palette[0].turn = 4;
    s.step();
    let log = s.world.resource::<engine_core::module::EventLog>();
    assert_eq!(log.events.iter().filter(|e| e.kind == "gridmap_error").count(), 1);
    assert!(draws(&s).is_empty());
}
