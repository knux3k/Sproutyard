//! Crowds in the thousands (decisions 0492 and 0493, package NAV-5): rows that share flow
//! fields, bands from the world cells module, far rows moved in slices. The 10,000 row
//! crossing of a 1 km map is `examples/nav-crowd-10k.scene.json`; its time and tick cost are
//! measured in release builds by `engine_budgets crowd_budgets`. These tests use a small
//! "ring" crossing built here, which has rows in all three bands.

use engine_core::Sim;
use engine_core::module::{CrowdFilter, EventLog};
use engine_core::spatial::{Transform, Vec3};
use engine_jobs::Jobs;
use engine_nav::NavObstacle;
use engine_nav::crowd::{self, Crowd, CrowdMember, CrowdSettings};
use serde_json::{Value, json};
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_nav::NavModule),
        Box::new(engine_nav::crowd::CrowdModule),
        Box::new(engine_cells::CellsModule),
    ])
}

fn tf(x: f32, z: f32) -> Value {
    json!({
        "translation": { "x": x, "y": 0.0, "z": z },
        "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
        "scale": { "x": 1.0, "y": 1.0, "z": 1.0 }
    })
}

const AREA: u64 = 10;
const CROWD: u64 = 100;

/// One row sent to a goal by index, and its tag and numbers set; others stay as they were.
#[test]
fn one_row_gets_a_goal_and_numbers_by_index() {
    let mut sim = ring(5);
    for _ in 0..10 {
        sim.step();
    }
    let to_west = CrowdFilter {
        goal: Some(1),
        ..CrowdFilter::default()
    };
    let before = crowd::count(&sim.world, CROWD, &to_west).unwrap();
    crowd::set_row_goal(&mut sim.world, CROWD, 0, 1).unwrap();
    assert_eq!(crowd::count(&sim.world, CROWD, &to_west).unwrap(), before + 1);
    // The same goal again changes nothing; a bad goal or an empty slot is refused.
    crowd::set_row_goal(&mut sim.world, CROWD, 0, 1).unwrap();
    assert_eq!(crowd::count(&sim.world, CROWD, &to_west).unwrap(), before + 1);
    assert!(crowd::set_row_goal(&mut sim.world, CROWD, 0, 9).is_err());
    assert!(crowd::set_row_goal(&mut sim.world, CROWD, 500, 1).is_err());
    crowd::set_row_data(&mut sim.world, CROWD, 0, 77, [1.5, -2.0]).unwrap();
    let v = crowd::row_view(&sim.world, CROWD, 0).unwrap();
    assert_eq!((v.goal, v.tag, v.data), (1, 77, [1.5, -2.0]));
}

/// A 120 m square area (1 m cells) with a wall across its middle (x = 0, z from -30 to 30),
/// `rows` rows starting in the west heading east and as many in the east heading west, and
/// an anchor in the west: bands 0 (30 m), 1 (60 m) and 2 beyond.
fn ring(rows: u32) -> Sim {
    let mut entities = vec![
        json!({ "id": AREA, "name": "area", "components": {
            "NavArea": { "size": { "x": 120.0, "y": 4.0, "z": 120.0 }, "cell": 1.0, "max_grade": 1.0,
                         "step_height": 0.5, "clearance": 0.5 },
            "Transform": tf(0.0, 0.0) } }),
        json!({ "id": 11, "name": "anchor", "components": {
            "StreamAnchor": { "radius": 10.0, "keep": 5.0 }, "Transform": tf(-40.0, 0.0) } }),
        json!({ "id": CROWD, "name": "crowd", "components": { "Crowd": {
            "area": AREA, "capacity": 2 * rows + 10, "arrive_distance": 4.0, "state": [],
            "goals": [ { "x": 45.0, "y": 0.0, "z": 0.0 }, { "x": -45.0, "y": 0.0, "z": 0.0 } ],
            "kinds": [ { "name": "walker", "speed": 1.4, "radius": 0.3, "draw": null, "walk_clip": 0, "idle_clip": 0 },
                       { "name": "runner", "speed": 2.0, "radius": 0.35, "draw": null, "walk_clip": 0, "idle_clip": 0 } ] } } }),
        json!({ "id": 101, "name": "west", "components": { "CrowdSpawn": {
            "crowd": CROWD, "count": rows, "per_tick": 200, "at": { "x": -40.0, "y": 0.0, "z": 0.0 },
            "spread": 14.0, "goal": 0, "kind": 0, "tag": 1 } } }),
        json!({ "id": 102, "name": "east", "components": { "CrowdSpawn": {
            "crowd": CROWD, "count": rows, "per_tick": 200, "at": { "x": 40.0, "y": 0.0, "z": 0.0 },
            "spread": 14.0, "goal": 1, "kind": 1, "tag": 2 } } }),
    ];
    for k in 0..16 {
        let z = -30.0 + 4.0 * k as f32;
        entities.push(json!({ "id": 20 + k, "name": format!("wall {k}"), "components": {
            "NavObstacle": { "surface": AREA, "radius": 1.5 }, "Transform": tf(0.0, z) } }));
    }
    let scene = json!({
        "format": "marionette.scene", "version": 1, "entities": entities,
        "resources": {
            "FixedStep": { "dt": 0.016666668 },
            "WorldCells": { "folder": "ring-cells", "cell_m": 40.0, "bands": [30.0, 60.0], "lead": 0, "per_tick": 100 }
        }
    });
    let dir = std::env::temp_dir();
    Sim::with_modules(&scene.to_string(), Some("ring.scene.json"), 1, modules(), dir).unwrap()
}

fn status(sim: &Sim, name: &str) -> u64 {
    let s = crowd::summary(&sim.world, CROWD, &CrowdFilter::default(), 0).unwrap();
    s.status.get(name).copied().unwrap_or(0)
}

/// Every row crosses round the wall to its goal; the crossing uses all three bands, and
/// arrivals are logged as events.
#[test]
fn rows_in_every_band_cross_to_their_goals() {
    let mut sim = ring(300);
    let mut seen_bands = std::collections::BTreeSet::new();
    let mut t = 0;
    while status(&sim, "arrived") < 600 {
        sim.step();
        t += 1;
        if t % 60 == 0 {
            let s = crowd::summary(&sim.world, CROWD, &CrowdFilter::default(), 0).unwrap();
            seen_bands.extend(s.bands.keys().copied());
            assert_eq!(s.status.get("blocked"), None, "{:?}", s.status);
        }
        assert!(
            t < 120 * 60,
            "{} of 600 arrived in 120 s",
            status(&sim, "arrived")
        );
    }
    assert_eq!(seen_bands.into_iter().collect::<Vec<_>>(), vec![0, 1, 2]);
    let log = sim.world.resource::<EventLog>();
    let arrived = log.events.iter().filter(|e| e.kind == "crowd_arrived").count();
    let s = crowd::summary(&sim.world, CROWD, &CrowdFilter::default(), 2).unwrap();
    assert_eq!(arrived as u64 + s.events_dropped, 600);
    assert_eq!(s.arrived_total, 600);
    // Arrived rows stand at their goals: the busiest cells are there.
    assert!(s.cells[0].centre[0].abs() > 30.0, "{:?}", s.cells[0].centre);
}

/// One and four job threads give the same state, and so does a restored snapshot, while rows
/// are in all three bands (fields built, far passes under way).
#[test]
fn crowd_runs_match_on_one_and_many_threads_and_after_a_snapshot() {
    let run = |threads: usize| {
        let mut sim = ring(600);
        sim.world.insert_resource(Jobs::with_threads(threads));
        for _ in 0..900 {
            sim.step();
        }
        sim.state_hash()
    };
    let one = run(1);
    assert_eq!(one, run(4));
    let mut a = ring(600);
    for _ in 0..600 {
        a.step();
    }
    let snap = a.save_state();
    for _ in 0..300 {
        a.step();
    }
    let mut b = ring(600);
    b.restore(&snap).unwrap();
    for _ in 0..300 {
        b.step();
    }
    assert_eq!(a.state_hash(), b.state_hash());
    assert_eq!(a.state_hash(), one);
    // A snapshot taken while the flow fields are still being built (slowly here) and a wall
    // is changing them.
    let slow = || {
        let mut sim = ring(200);
        sim.world.insert_resource(CrowdSettings {
            field_cells_per_tick: 500,
            events_per_tick: 64,
        });
        sim
    };
    let mut a = slow();
    for _ in 0..12 {
        a.step();
    }
    let snap = a.save_state();
    let mut b = slow();
    b.restore(&snap).unwrap();
    for sim in [&mut a, &mut b] {
        for t in 0..400 {
            if t == 100 {
                let (e, _) = engine_core::copy::spawn_scene_entity(&mut sim.world, Some("new wall"));
                sim.world.entity_mut(e).insert((
                    NavObstacle {
                        surface: engine_core::builtin::SceneRef(AREA),
                        radius: 3.0,
                    },
                    Transform {
                        translation: Vec3::new(0.0, 0.0, 36.0),
                        ..Transform::default()
                    },
                ));
            }
            sim.step();
        }
    }
    let building = crowd::summary(&a.world, CROWD, &CrowdFilter::default(), 0).unwrap();
    assert!(
        building.fields.iter().all(|f| f.builds >= 2),
        "{:?}",
        building.fields
    );
    assert_eq!(a.state_hash(), b.state_hash());
}

/// A row taken out becomes an entity and waits; put back where the entity was moved, it is
/// the same row (index, goal, kind, tag) and walks on to its goal.
#[test]
fn a_row_taken_out_and_put_back_keeps_its_row() {
    let mut sim = ring(100);
    for _ in 0..120 {
        sim.step();
    }
    let row = 7;
    let before = crowd::row_view(&sim.world, CROWD, row).unwrap();
    let id = crowd::take(&mut sim.world, CROWD, row).unwrap();
    assert_eq!(crowd::row_view(&sim.world, CROWD, row).unwrap().status, "out");
    let (e, m) = {
        let mut q = sim.world.query::<(
            bevy_ecs::entity::Entity,
            &engine_core::scene::SceneId,
            &CrowdMember,
        )>();
        let (e, _, m) = q.iter(&sim.world).find(|(_, s, _)| s.0 == id).unwrap();
        (e, *m)
    };
    assert_eq!((m.crowd.0, m.row), (CROWD, row));
    let rows_before = crowd::count(&sim.world, CROWD, &CrowdFilter::default()).unwrap();
    for _ in 0..60 {
        sim.step();
    }
    // Still out and still counted; nothing else took its slot.
    let out = crowd::row_view(&sim.world, CROWD, row).unwrap();
    assert_eq!((out.status, out.position), ("out", before.position));
    assert_eq!(
        crowd::count(&sim.world, CROWD, &CrowdFilter::default()).unwrap(),
        rows_before
    );
    // The game carries it 3 m north, then puts it back.
    let to = Vec3::new(before.position[0], 0.0, before.position[2] + 3.0);
    sim.world.get_mut::<Transform>(e).unwrap().translation = to;
    assert_eq!(crowd::put(&mut sim.world, id).unwrap(), row);
    let back = crowd::row_view(&sim.world, CROWD, row).unwrap();
    assert_eq!(back.status, "waiting");
    assert_eq!(
        (back.goal, back.kind, back.tag),
        (before.goal, before.kind, before.tag)
    );
    assert!((back.position[2] - to.z).abs() < 1e-4);
    assert!(sim.world.get_entity(e).is_err(), "the entity is gone");
    for _ in 0..60 * 90 {
        sim.step();
        if crowd::row_view(&sim.world, CROWD, row).unwrap().status == "arrived" {
            return;
        }
    }
    panic!("row {row} did not arrive after it was put back");
}

/// A wall closed mid-run: the field is built again within `cells / field_cells_per_tick + 1`
/// ticks (the stated bound, here 14,400 cells at 2,000 a tick: 9 ticks), and every row then
/// arrives by the way still open.
#[test]
fn a_wall_added_mid_run_reroutes_within_the_stated_ticks() {
    let mut sim = ring(200);
    sim.world.insert_resource(CrowdSettings {
        field_cells_per_tick: 2_000,
        events_per_tick: 64,
    });
    for _ in 0..240 {
        sim.step();
    }
    let builds = |sim: &Sim| {
        crowd::summary(&sim.world, CROWD, &CrowdFilter::default(), 0)
            .unwrap()
            .fields
            .iter()
            .map(|f| f.builds)
            .collect::<Vec<_>>()
    };
    let first = builds(&sim);
    assert_eq!(first, vec![1, 1]);
    // Close the south way: the wall goes on to the area's south edge.
    for k in 0..8 {
        let (e, _) = engine_core::copy::spawn_scene_entity(&mut sim.world, Some("new wall"));
        sim.world.entity_mut(e).insert((
            NavObstacle {
                surface: engine_core::builtin::SceneRef(AREA),
                radius: 1.5,
            },
            Transform {
                translation: Vec3::new(0.0, 0.0, -34.0 - 4.0 * k as f32),
                ..Transform::default()
            },
        ));
    }
    let bound = 14_400u32.div_ceil(2_000) + 1;
    let mut ticks = 0;
    while builds(&sim) == first {
        sim.step();
        ticks += 1;
        assert!(ticks <= bound, "no new field after {ticks} ticks");
    }
    assert_eq!(builds(&sim), vec![2, 2]);
    println!("fields built again {ticks} ticks after the wall (bound {bound})");
    for t in 0..60 * 150 {
        sim.step();
        if t % 60 == 0 {
            assert_eq!(status(&sim, "blocked"), 0);
        }
        if status(&sim, "arrived") == 400 {
            return;
        }
    }
    panic!("{} of 400 arrived after the wall closed", status(&sim, "arrived"));
}

/// Goals set by filter, rows added and removed through the module's calls.
#[test]
fn goals_by_filter_and_rows_added_and_removed() {
    let mut sim = ring(50);
    for _ in 0..10 {
        sim.step();
    }
    let west = CrowdFilter {
        tag: Some(1),
        ..CrowdFilter::default()
    };
    assert_eq!(crowd::count(&sim.world, CROWD, &west).unwrap(), 50);
    // Send the west rows back west.
    assert_eq!(crowd::set_goal(&mut sim.world, CROWD, &[], &west, 1).unwrap(), 50);
    let to_west = CrowdFilter {
        goal: Some(1),
        ..CrowdFilter::default()
    };
    assert_eq!(crowd::count(&sim.world, CROWD, &to_west).unwrap(), 100);
    let rows = crowd::add_rows(&mut sim.world, CROWD, [0.0, 0.0, 50.0], 3.0, 5, 0, 1, 9).unwrap();
    assert_eq!(rows.len(), 5);
    let nine = CrowdFilter {
        tag: Some(9),
        ..CrowdFilter::default()
    };
    assert_eq!(crowd::count(&sim.world, CROWD, &nine).unwrap(), 5);
    assert!(
        crowd::add_rows(&mut sim.world, CROWD, [0.0; 3], 0.0, 1, 7, 0, 0).is_err(),
        "no goal 7"
    );
    assert_eq!(crowd::remove_rows(&mut sim.world, CROWD, &[], &nine).unwrap(), 5);
    assert_eq!(
        crowd::count(&sim.world, CROWD, &CrowdFilter::default()).unwrap(),
        100
    );
    // A freed slot is taken again first.
    let again = crowd::add_rows(&mut sim.world, CROWD, [0.0, 0.0, 50.0], 0.0, 1, 0, 0, 0).unwrap();
    assert_eq!(again, vec![rows[0]]);
}

fn small_steps(sim: &mut Sim) {
    sim.world.insert_resource(CrowdSettings {
        field_cells_per_tick: 2_000,
        events_per_tick: 64,
    });
}

/// Something that moves all the time over the area must not keep the flow fields from ever
/// being done: neither by a millimetre (the same cells) nor by a metre a tick.
#[test]
fn a_moving_obstacle_does_not_stop_the_fields() {
    for step in [0.001f32, 1.0] {
        let mut sim = ring(5);
        small_steps(&mut sim);
        let (car, _) = engine_core::copy::spawn_scene_entity(&mut sim.world, Some("car"));
        sim.world.entity_mut(car).insert((
            NavObstacle {
                surface: engine_core::builtin::SceneRef(AREA),
                radius: 1.0,
            },
            Transform {
                translation: Vec3::new(0.0, 0.0, 50.0),
                ..Transform::default()
            },
        ));
        for t in 0..120 {
            let x = (t % 40) as f32 * step;
            if let Some(mut tf) = sim.world.get_mut::<Transform>(car) {
                tf.translation.x = x;
            }
            sim.step();
        }
        let s = crowd::summary(&sim.world, CROWD, &CrowdFilter::default(), 0).unwrap();
        assert!(
            s.fields.iter().all(|f| f.builds > 0),
            "{step} m a tick: {:?}",
            s.fields
        );
        assert!(status(&sim, "moving") > 0, "{step} m a tick: {:?}", s.status);
        // Saved while a field waits for its next build, the restored run stays the same.
        let snap = sim.save_state();
        let mut again = ring(5);
        small_steps(&mut again);
        again.restore(&snap).unwrap();
        for _ in 0..60 {
            sim.step();
            again.step();
        }
        assert_eq!(sim.state_hash(), again.state_hash(), "{step} m a tick");
    }
}

/// More goals in use than fields are kept: they take turns, and every row gets there.
#[test]
fn more_goals_than_fields_take_turns() {
    let mut sim = ring(0);
    small_steps(&mut sim);
    let goals = 40u16;
    let at = |k: u16| -55.0 + f32::from(k % 8) * 5.0;
    let mut crowd = sim
        .world
        .query::<&mut Crowd>()
        .single_mut(&mut sim.world)
        .unwrap();
    crowd.goals = (0..goals)
        .map(|k| Vec3::new(at(k), 0.0, -20.0 + f32::from(k / 8) * 8.0))
        .collect();
    crowd.capacity = 100;
    for k in 0..goals {
        let from = [at(k), 0.0, 40.0 + f32::from(k / 8)];
        crowd::add_rows(&mut sim.world, CROWD, from, 0.0, 1, u32::from(k), 0, 0).unwrap();
    }
    for _ in 0..600 {
        sim.step();
    }
    assert!(status(&sim, "waiting") < u64::from(goals), "none ever moved");
    for _ in 0..60 * 150 {
        sim.step();
        if status(&sim, "arrived") == u64::from(goals) {
            return;
        }
    }
    let s = crowd::summary(&sim.world, CROWD, &CrowdFilter::default(), 0).unwrap();
    panic!("{:?} {:?}", s.status, s.fields);
}
