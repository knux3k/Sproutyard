//! World cells (package WLD-11): cells follow anchors, arrive within the budget, go live at
//! T + lead whatever the disk does, survive save and restore mid-arrival, keep only what
//! changed, and move members across borders.

use engine_cells::{CellReader, CellsModule, InCell, ReadResult, WorldCellState, read_file};
use engine_core::Sim;
use engine_core::builtin::Position;
use engine_core::module::Modules;
use engine_core::scene::SceneId;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const CELL: f32 = 100.0;

/// Writes `<dir>/cells/<x>_<z>.cell.json` for x, z in `0..n`: a rock at the cell's middle
/// and a marker that refers to it (a reference inside the file).
fn write_cells(dir: &Path, n: i32) {
    let folder = dir.join("cells");
    std::fs::create_dir_all(&folder).unwrap();
    for x in 0..n {
        for z in 0..n {
            let (px, pz) = ((x as f32 + 0.5) * CELL, (z as f32 + 0.5) * CELL);
            let text = format!(
                r#"{{"format":"marionette.scene","version":1,"entities":[
                {{"id":1,"name":"rock","components":{{"Position":{{"x":{px},"y":0.0,"z":{pz}}}}}}},
                {{"id":2,"name":"mark","components":{{"Follow":{{"target":1,"gain":1.0}},"Position":{{"x":{px},"y":1.0,"z":{pz}}}}}}}
                ]}}"#
            );
            std::fs::write(folder.join(format!("{x}_{z}.cell.json")), text).unwrap();
        }
    }
}

fn scene(anchor: [f32; 2], vel: [f32; 2], radius: f32, lead: u32, per_tick: u32) -> String {
    format!(
        r#"{{"format":"marionette.scene","version":1,
        "resources":{{"WorldCells":{{"folder":"cells","cell_m":{CELL},"bands":[100.0,300.0],"lead":{lead},"per_tick":{per_tick}}}}},
        "entities":[{{"id":1,"name":"walker","components":{{
            "Position":{{"x":{},"y":0.0,"z":{}}},
            "Velocity":{{"x":{},"y":0.0,"z":{}}},
            "StreamAnchor":{{"radius":{radius},"keep":50.0}}}}}}]}}"#,
        anchor[0], anchor[1], vel[0], vel[1]
    )
}

fn modules() -> Modules {
    Arc::new(vec![Box::new(CellsModule)])
}

fn sim(dir: &Path, text: &str) -> Sim {
    Sim::with_modules(text, None, 1, modules(), dir.to_path_buf()).unwrap()
}

fn state(s: &Sim) -> WorldCellState {
    s.world.resource::<WorldCellState>().clone()
}

fn pos(s: &mut Sim, id: u64) -> Position {
    let mut q = s.world.query::<(&SceneId, &Position)>();
    *q.iter(&s.world).find(|(i, _)| i.0 == id).unwrap().1
}

fn set_pos(s: &mut Sim, id: u64, p: Position) {
    let mut q = s.world.query::<(&SceneId, &mut Position)>();
    for (i, mut at) in q.iter_mut(&mut s.world) {
        if i.0 == id {
            *at = p;
        }
    }
}

fn members(s: &mut Sim) -> BTreeMap<u64, (InCell, Position)> {
    let mut q = s.world.query::<(&SceneId, &InCell, &Position)>();
    q.iter(&s.world).map(|(i, c, p)| (i.0, (*c, *p))).collect()
}

#[test]
fn cells_follow_the_anchor_and_stay_within_reach() {
    let dir = engine_host::temp_dir("cells-follow").unwrap();
    write_cells(dir.path(), 12);
    let mut s = sim(dir.path(), &scene([50.0, 550.0], [60.0, 0.0], 150.0, 3, 500));
    let mut seen_live = 0;
    for _ in 0..1000 {
        s.step();
        let st = state(&s);
        let a = pos(&mut s, 1);
        for c in &st.live {
            let d2 = engine_cells::cell_dist2(f64::from(a.x), f64::from(a.z), (c.x, c.z), f64::from(CELL));
            // Live cells are within reach of where the anchor was a tick ago (60 m/s).
            assert!(
                d2.sqrt() <= 200.0 + 1.01,
                "cell {:?} live at {} m",
                (c.x, c.z),
                d2.sqrt()
            );
        }
        seen_live = seen_live.max(st.live.len());
        // Every member's marker still refers to the rock of its own cell.
        let m = members(&mut s);
        let mut q = s
            .world
            .query::<(&SceneId, &InCell, &engine_core::builtin::Follow)>();
        for (_, c, f) in q.iter(&s.world) {
            assert_eq!(m.get(&f.target.0).map(|x| x.0), Some(*c));
        }
    }
    assert!(seen_live >= 9, "{seen_live}");
    // The anchor walked 1,000 m east: the cells at the start have left.
    let st = state(&s);
    assert!(st.live.iter().all(|c| c.x >= 5), "{:?}", st.live);
    assert!(st.stored.is_empty(), "nothing changed, so nothing is kept");
}

#[test]
fn a_cell_goes_live_at_the_lead_tick_within_the_budget() {
    let dir = engine_host::temp_dir("cells-lead").unwrap();
    write_cells(dir.path(), 4);
    // Still anchor: the first run takes the start cells at once.
    let mut s = sim(dir.path(), &scene([50.0, 50.0], [0.0, 0.0], 120.0, 5, 1));
    s.step();
    let first = state(&s);
    assert!(first.arriving.is_empty());
    // Within 120 m of (50, 50): cells -1..=1 on both axes (the negative ones have no file).
    assert_eq!(first.live.len(), 9, "{:?}", first.live);
    // Move the anchor so cell (3, 0) is asked for; 2 entities, 1 a tick, lead 5.
    set_pos(
        &mut s,
        1,
        Position {
            x: 250.0,
            y: 0.0,
            z: 50.0,
        },
    );
    s.step();
    let asked_at = s.tick();
    let st = state(&s);
    let a = st.arriving.iter().find(|a| (a.x, a.z) == (3, 0)).unwrap();
    assert_eq!(a.due, asked_at + 5);
    let mut live_at = None;
    for _ in 0..10 {
        s.step();
        if live_at.is_none() && state(&s).live.iter().any(|c| (c.x, c.z) == (3, 0)) {
            live_at = Some(s.tick());
        }
    }
    assert_eq!(live_at, Some(asked_at + 5));
    let stats = s.world.resource::<engine_cells::CellCache>().stats;
    assert!(stats.most_in_a_tick >= 1);
}

/// A reader that says "not yet" three times for each file before reading it.
fn slow_reader(path: &Path) -> ReadResult {
    static ASKED: Mutex<BTreeMap<PathBuf, u32>> = Mutex::new(BTreeMap::new());
    let mut asked = ASKED.lock().unwrap();
    let n = asked.entry(path.to_path_buf()).or_insert(0);
    *n += 1;
    if *n <= 3 {
        ReadResult::NotYet
    } else {
        read_file(path)
    }
}

#[test]
fn the_same_hash_however_slow_the_disk() {
    let dir = engine_host::temp_dir("cells-disk").unwrap();
    write_cells(dir.path(), 10);
    let text = scene([50.0, 450.0], [40.0, 5.0], 150.0, 4, 3);
    let mut fast = sim(dir.path(), &text);
    fast.run(600);
    let mut slow = sim(dir.path(), &text);
    slow.world.insert_resource(CellReader(slow_reader));
    slow.run(600);
    assert_eq!(fast.state_hash(), slow.state_hash());
    assert!(slow.world.resource::<engine_cells::CellCache>().stats.waits > 0);
}

#[test]
fn restore_in_the_middle_of_an_arrival_continues_the_same() {
    let dir = engine_host::temp_dir("cells-restore").unwrap();
    write_cells(dir.path(), 10);
    let text = scene([50.0, 450.0], [50.0, 0.0], 150.0, 30, 1);
    let mut a = sim(dir.path(), &text);
    a.run(70);
    assert!(
        !state(&a).arriving.is_empty(),
        "the test needs a cell still arriving"
    );
    let snap = a.save_state();
    a.run(400);
    let mut b = sim(dir.path(), &text);
    b.restore(&snap).unwrap();
    b.run(400);
    assert_eq!(a.state_hash(), b.state_hash());
}

#[test]
fn a_changed_cell_is_kept_and_comes_back_as_it_was_left() {
    let dir = engine_host::temp_dir("cells-keep").unwrap();
    write_cells(dir.path(), 12);
    let mut s = sim(dir.path(), &scene([50.0, 50.0], [0.0, 0.0], 120.0, 2, 500));
    s.run(3);
    let m = members(&mut s);
    let (&rock, _) = m
        .iter()
        .find(|(_, (c, p))| (c.x, c.z) == (0, 0) && p.y == 0.0)
        .unwrap();
    set_pos(
        &mut s,
        rock,
        Position {
            x: 20.0,
            y: 0.0,
            z: 30.0,
        },
    );
    // Far away: every start cell leaves; only (0, 0) changed.
    set_pos(
        &mut s,
        1,
        Position {
            x: 1050.0,
            y: 0.0,
            z: 1050.0,
        },
    );
    s.run(4);
    let st = state(&s);
    assert_eq!(
        st.stored.len(),
        1,
        "{:?}",
        st.stored.iter().map(|c| (c.x, c.z)).collect::<Vec<_>>()
    );
    assert_eq!(
        (st.stored[0].x, st.stored[0].z, st.stored[0].with_file),
        (0, 0, false)
    );
    assert!(!members(&mut s).contains_key(&rock));
    // Back: the rock returns where it was left, with its own id.
    set_pos(
        &mut s,
        1,
        Position {
            x: 50.0,
            y: 0.0,
            z: 50.0,
        },
    );
    s.run(4);
    assert_eq!(
        pos(&mut s, rock),
        Position {
            x: 20.0,
            y: 0.0,
            z: 30.0
        }
    );
    // Unchanged since it came back: leaving again keeps the same store.
    let kept = state(&s).stored.clone();
    set_pos(
        &mut s,
        1,
        Position {
            x: 1050.0,
            y: 0.0,
            z: 1050.0,
        },
    );
    s.run(4);
    assert_eq!(state(&s).stored, kept);
}

#[test]
fn members_cross_borders_and_walk_into_unloaded_cells() {
    let dir = engine_host::temp_dir("cells-cross").unwrap();
    write_cells(dir.path(), 12);
    let mut s = sim(dir.path(), &scene([50.0, 50.0], [0.0, 0.0], 120.0, 1, 500));
    s.run(3);
    let m = members(&mut s);
    let (&rock, _) = m
        .iter()
        .find(|(_, (c, p))| (c.x, c.z) == (0, 0) && p.y == 0.0)
        .unwrap();
    // Into the live neighbour (1, 0).
    set_pos(
        &mut s,
        rock,
        Position {
            x: 150.0,
            y: 0.0,
            z: 50.0,
        },
    );
    s.step();
    assert_eq!(members(&mut s)[&rock].0, InCell { x: 1, z: 0 });
    // Into unloaded (6, 6): kept in its store with its file, gone from the world.
    set_pos(
        &mut s,
        rock,
        Position {
            x: 650.0,
            y: 0.0,
            z: 650.0,
        },
    );
    s.step();
    assert!(!members(&mut s).contains_key(&rock));
    let st = state(&s);
    let kept = st.stored.iter().find(|c| (c.x, c.z) == (6, 6)).unwrap();
    assert!(kept.with_file);
    // The anchor goes there: the file's two entities and the rock arrive.
    set_pos(
        &mut s,
        1,
        Position {
            x: 650.0,
            y: 0.0,
            z: 650.0,
        },
    );
    s.run(3);
    let here: Vec<u64> = members(&mut s)
        .into_iter()
        .filter(|(_, (c, _))| (c.x, c.z) == (6, 6))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(here.len(), 3, "{here:?}");
    assert!(here.contains(&rock));
}

/// Something of a cell that the anchor carries (`ChildOf`) stays when its cell leaves, is not
/// there twice when the cell comes back, and once let go belongs to the cell it lies in.
#[test]
fn what_is_carried_out_of_a_cell_goes_along() {
    use engine_core::builtin::SceneRef;
    use engine_core::hierarchy::ChildOf;
    let dir = engine_host::temp_dir("cells-carried").unwrap();
    write_cells(dir.path(), 10);
    let mut s = sim(dir.path(), &scene([150.0, 150.0], [0.0, 0.0], 60.0, 2, 500));
    s.step();
    let all = members(&mut s);
    let rock = |m: &BTreeMap<u64, (InCell, Position)>, x: i32, z: i32| -> Vec<u64> {
        let (px, pz) = ((x as f32 + 0.5) * CELL, (z as f32 + 0.5) * CELL);
        m.iter()
            .filter(|(_, (_, p))| (p.x, p.y, p.z) == (px, 0.0, pz))
            .map(|(id, _)| *id)
            .collect()
    };
    let crate_id = rock(&all, 1, 1)[0];
    let entity = |s: &mut Sim, id: u64| {
        let mut q = s.world.query::<(bevy_ecs::entity::Entity, &SceneId)>();
        q.iter(&s.world).find(|(_, i)| i.0 == id).map(|(e, _)| e)
    };
    let held = entity(&mut s, crate_id).unwrap();
    s.world.entity_mut(held).insert(ChildOf {
        parent: SceneRef(1),
        translation: engine_core::spatial::Vec3::default(),
        rotation: engine_core::spatial::Transform::default().rotation,
        scale: engine_core::spatial::Transform::default().scale,
    });
    let walk = |s: &mut Sim, x: f32| {
        set_pos(s, 1, Position { x, y: 0.0, z: 150.0 });
        for _ in 0..20 {
            s.step();
        }
    };
    walk(&mut s, 750.0);
    assert!(
        state(&s).live.iter().all(|c| c.x > 4),
        "the crate's cell has left"
    );
    assert!(entity(&mut s, crate_id).is_some(), "still carried");
    // Let go here, it is of this cell: it stays behind when the anchor goes on.
    let held = entity(&mut s, crate_id).unwrap();
    s.world.entity_mut(held).remove::<ChildOf>();
    s.world.entity_mut(held).insert(Position {
        x: 740.0,
        y: 0.0,
        z: 150.0,
    });
    s.step();
    assert_eq!(members(&mut s)[&crate_id].0, InCell { x: 7, z: 1 });
    walk(&mut s, 150.0);
    assert!(entity(&mut s, crate_id).is_none(), "left with its new cell");
    let back = members(&mut s);
    assert!(rock(&back, 1, 1).is_empty(), "not there twice: {back:?}");
    walk(&mut s, 750.0);
    assert!(entity(&mut s, crate_id).is_some(), "where it was let go");
}

#[test]
fn a_scene_without_world_cells_gets_no_hook() {
    let text = r#"{"format":"marionette.scene","version":1,"entities":[{"id":1,"components":{"Position":{"x":1.0,"y":0.0,"z":0.0},"StreamAnchor":{"radius":10.0,"keep":1.0}}}]}"#;
    let mut with = Sim::with_modules(text, None, 1, modules(), PathBuf::new()).unwrap();
    let mut plain = Sim::with_modules(text, None, 1, modules(), PathBuf::new()).unwrap();
    with.run(50);
    plain.run(50);
    assert!(!with.world.contains_resource::<engine_core::cells::CellStreamer>());
    assert!(!with.world.contains_resource::<WorldCellState>());
    assert_eq!(with.state_hash(), plain.state_hash());
}

#[test]
fn bad_settings_and_anchors_are_refused_with_codes() {
    let dir = engine_host::temp_dir("cells-bad").unwrap();
    let huge = scene([0.0, 0.0], [0.0, 0.0], 100_000.0, 1, 10);
    let err = match Sim::with_modules(&huge, None, 1, modules(), dir.path().to_path_buf()) {
        Err(e) => e,
        Ok(_) => panic!("an anchor over 4,096 cells must be refused"),
    };
    assert_eq!(err.0[0].code, engine_cells::codes::ANCHOR);
    let zero = scene([0.0, 0.0], [0.0, 0.0], 10.0, 1, 0);
    let err = match Sim::with_modules(&zero, None, 1, modules(), dir.path().to_path_buf()) {
        Err(e) => e,
        Ok(_) => panic!("per_tick 0 must be refused"),
    };
    assert_eq!(err.0[0].code, engine_cells::codes::SETTINGS);
}

#[test]
fn a_baked_scene_loads_the_same_entities_around_its_anchor() {
    let dir = engine_host::temp_dir("cells-bake").unwrap();
    // A walker, a parent rock with a child far apart (they stay together), loose rocks.
    let mut ents = vec![
        r#"{"id":1,"name":"walker","components":{"Position":{"x":50.0,"y":0.0,"z":50.0},"StreamAnchor":{"radius":150.0,"keep":50.0}}}"#.to_string(),
    ];
    for i in 0..40u64 {
        let x = (i % 8) as f32 * 100.0 + 10.0;
        let z = (i / 8) as f32 * 100.0 + 10.0;
        ents.push(format!(
            r#"{{"id":{},"components":{{"Position":{{"x":{x},"y":0.0,"z":{z}}}}}}}"#,
            10 + i
        ));
    }
    ents.push(r#"{"id":100,"name":"base","components":{"Position":{"x":150.0,"y":0.0,"z":50.0}}}"#.into());
    ents.push(r#"{"id":101,"name":"flag","components":{"Follow":{"target":100,"gain":1.0},"Position":{"x":750.0,"y":0.0,"z":350.0}}}"#.into());
    let text = format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[{}]}}"#,
        ents.join(",")
    );
    let registry = engine_core::module::registry_with(&modules());
    let parsed = engine_core::scene::parse(&text).unwrap();
    let baked = engine_cells::bake::bake(&parsed, &registry, CELL, "cells", None).unwrap();
    assert_eq!(baked.moved, 42);
    assert_eq!(baked.main.entities.len(), 1, "only the walker stays");
    std::fs::create_dir_all(dir.path().join("cells")).unwrap();
    for (c, s) in &baked.cells {
        std::fs::write(
            dir.path().join("cells").join(engine_cells::bake::file_name(*c)),
            s.to_text(),
        )
        .unwrap();
    }
    // The flag went with the base it follows, to the base's cell (1, 0).
    let (c, _) = baked
        .cells
        .iter()
        .find(|(_, s)| s.entities.iter().any(|e| e.id == 101))
        .unwrap();
    assert_eq!(*c, (1, 0));
    let mut s = sim(dir.path(), &baked.main.to_text());
    s.run(2);
    let m = members(&mut s);
    // Within 150 m of the walker: six loose rocks and the base. The flag stands in cell
    // (7, 3), so it crosses into that cell's store on the first tick, keeping its id and its
    // reference to the base.
    assert_eq!(m.len(), 7, "{m:?}");
    let st = state(&s);
    assert!(st.stored.iter().any(|c| (c.x, c.z) == (7, 3) && c.with_file));
}

/// A bake leaves cameras and what the game marked `Placed` (with what refers to them) in the
/// main scene, where they were (WLD-21): a cell would take the view away when it unloads.
#[test]
fn a_bake_keeps_cameras_and_placed_entities_where_they_are() {
    let ents = [
        r#"{"id":1,"name":"walker","components":{"Position":{"x":50.0,"y":0.0,"z":50.0},"StreamAnchor":{"radius":150.0,"keep":50.0}}}"#,
        r#"{"id":2,"name":"camera","components":{"Camera":{"projection":{"Perspective":{"fov_y_degrees":55.0,"near":0.1,"far":1000.0}},"clear_color":{"r":0.0,"g":0.0,"b":0.0,"a":1.0}},"Transform":{"translation":{"x":900.0,"y":30.0,"z":700.0},"rotation":{"x":0.0,"y":0.0,"z":0.0,"w":1.0},"scale":{"x":1.0,"y":1.0,"z":1.0}}}}"#,
        r#"{"id":3,"name":"base","components":{"Placed":{},"Position":{"x":650.0,"y":0.0,"z":450.0}}}"#,
        r#"{"id":4,"name":"flag","components":{"Follow":{"target":3,"gain":1.0},"Position":{"x":750.0,"y":0.0,"z":350.0}}}"#,
        r#"{"id":5,"name":"rock","components":{"Position":{"x":650.0,"y":0.0,"z":450.0}}}"#,
    ];
    let text = format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[{}]}}"#,
        ents.join(",")
    );
    let registry = engine_core::module::registry_with(&modules());
    let parsed = engine_core::scene::parse(&text).unwrap();
    let baked = engine_cells::bake::bake(&parsed, &registry, CELL, "cells", None).unwrap();
    let mut main: Vec<u64> = baked.main.entities.iter().map(|e| e.id).collect();
    main.sort_unstable();
    assert_eq!(
        main,
        [1, 2, 3, 4],
        "walker, camera, the placed base and its flag stay"
    );
    assert_eq!(baked.moved, 1, "only the rock goes to a cell");
    let cam = baked.main.entities.iter().find(|e| e.id == 2).unwrap();
    assert_eq!(
        cam.components["Transform"]["translation"]["x"], 900.0,
        "the camera did not move"
    );
}

#[test]
fn cells_hold_components_the_game_declares() {
    let dir = engine_host::temp_dir("cells-declared").unwrap();
    std::fs::write(dir.path().join("marionette.json"), "{}").unwrap();
    std::fs::write(
        dir.path().join("components.json"),
        r#"{"version":1,"components":{"Ore":{"fields":{"left":{"type":"integer"},"next":{"type":"entity"}}}}}"#,
    )
    .unwrap();
    std::fs::create_dir_all(dir.path().join("cells")).unwrap();
    std::fs::write(
        dir.path().join("cells/0_0.cell.json"),
        r#"{"format":"marionette.scene","version":1,"entities":[
        {"id":1,"name":"rock","components":{"Position":{"x":50.0,"y":0.0,"z":50.0},"Ore":{"left":4,"next":1}}}]}"#,
    )
    .unwrap();
    let mut s = sim(dir.path(), &scene([50.0, 50.0], [0.0, 0.0], 120.0, 2, 500));
    s.run(4);
    let ore = |s: &mut Sim| {
        let mut q = s.world.query::<(&SceneId, &engine_core::game_data::GameData)>();
        q.iter(&s.world)
            .map(|(id, d)| (id.0, d.get("Ore").map(engine_core::game_data::part_to_json)))
            .collect::<Vec<_>>()
    };
    let there = [(2, Some(serde_json::json!({ "left": 4, "next": 2 })))];
    assert_eq!(ore(&mut s), there);
    // Moved, stored when its cell goes, and back as it was left.
    set_pos(
        &mut s,
        2,
        Position {
            x: 20.0,
            y: 0.0,
            z: 30.0,
        },
    );
    set_pos(
        &mut s,
        1,
        Position {
            x: 1050.0,
            y: 0.0,
            z: 1050.0,
        },
    );
    s.run(4);
    assert_eq!(state(&s).stored.len(), 1);
    assert_eq!(ore(&mut s), []);
    set_pos(
        &mut s,
        1,
        Position {
            x: 50.0,
            y: 0.0,
            z: 50.0,
        },
    );
    s.run(4);
    assert_eq!(ore(&mut s), there);
}
