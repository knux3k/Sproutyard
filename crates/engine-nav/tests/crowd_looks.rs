//! Looks of crowd rows (package ANI-12, decision 0824): a row's second colour, fade, patch and
//! hide mask reach its drawn copy, stay out of the state hash, survive a snapshot, and go
//! when the row is freed. What the renderer does with them is in `engine-cli`'s
//! `tests/animation.rs`.

use engine_core::Sim;
use engine_core::module::CrowdRowLook;
use engine_core::spatial::{BulkDrawContext, CrowdCopy, CrowdDrawHooks};
use engine_jobs::Jobs;
use engine_nav::crowd;
use serde_json::{Value, json};
use std::sync::Arc;

const CROWD: u64 = 100;
const DRAW: u64 = 200;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_anim::AnimModule) as Box<dyn engine_core::Module>,
        Box::new(engine_input::InputModule),
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_nav::NavModule),
        Box::new(engine_nav::crowd::CrowdModule),
    ])
}

fn tf(x: f32, z: f32) -> Value {
    json!({
        "translation": { "x": x, "y": 0.0, "z": z },
        "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
        "scale": { "x": 1.0, "y": 1.0, "z": 1.0 }
    })
}

/// A 40 m area with 50 rows walking to one goal, drawn by entity `DRAW`.
fn field() -> Sim {
    let scene = json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "FixedStep": { "dt": 0.016666668 } },
        "entities": [
            { "id": 10, "name": "area", "components": {
                "NavArea": { "size": { "x": 40.0, "y": 4.0, "z": 40.0 }, "cell": 1.0, "max_grade": 1.0,
                             "step_height": 0.5, "clearance": 0.5 },
                "Transform": tf(0.0, 0.0) } },
            { "id": DRAW, "name": "draw", "components": { "CrowdDraw": {
                "bake": "assets/none.crowd", "near": 8.0, "mid": 25.0, "far": 0.0, "shadows": false,
                "copies": [] } } },
            { "id": CROWD, "name": "crowd", "components": { "Crowd": {
                "area": 10, "capacity": 60, "arrive_distance": 1.0, "state": [],
                "goals": [ { "x": 0.0, "y": 0.0, "z": 15.0 } ],
                "kinds": [ { "name": "walker", "speed": 2.0, "radius": 0.3, "draw": DRAW,
                             "walk_clip": 0, "idle_clip": 0 } ] } } },
            { "id": 101, "name": "spawn", "components": { "CrowdSpawn": {
                "crowd": CROWD, "count": 50, "per_tick": 50, "at": { "x": 0.0, "y": 0.0, "z": -15.0 },
                "spread": 5.0, "goal": 0, "kind": 0, "tag": 1 } } }
        ]
    });
    let mut sim = Sim::with_modules(
        &scene.to_string(),
        Some("looks.scene.json"),
        1,
        modules(),
        std::env::temp_dir(),
    )
    .unwrap();
    sim.world.insert_resource(Jobs::with_threads(1));
    sim
}

/// The copies the crowd hands its draw entity this frame, in row order.
fn copies(sim: &Sim) -> Vec<CrowdCopy> {
    let hooks = sim.world.resource::<CrowdDrawHooks>().0.clone();
    let ctx = BulkDrawContext {
        alpha: 1.0,
        eye: None,
        forward: None,
    };
    let mut out = Vec::new();
    for hook in hooks {
        hook(&sim.world, &ctx, &mut out);
    }
    out.into_iter()
        .filter(|c| c.entity == DRAW)
        .flat_map(|c| c.copies)
        .collect()
}

fn red() -> CrowdRowLook {
    CrowdRowLook {
        second: [1.0, 0.0, 0.0, 1.0],
        fade: 0.5,
        patch: 2,
        patch_place: 1,
        hide: 0b101,
    }
}

#[test]
fn a_row_look_reaches_its_copy_and_stays_out_of_the_hash() {
    let mut plain = field();
    let mut dressed = field();
    for sim in [&mut plain, &mut dressed] {
        for _ in 0..10 {
            sim.step();
        }
    }
    crowd::set_row_look(&mut dressed.world, CROWD, 3, red()).unwrap();
    for sim in [&mut plain, &mut dressed] {
        for _ in 0..60 {
            sim.step();
        }
    }
    // Looks are presentation: the simulation and its hash do not see them.
    assert_eq!(plain.state_hash(), dressed.state_hash());
    let list = copies(&dressed);
    assert_eq!(list.len(), 50);
    let c = &list[3];
    assert_eq!((c.second.r, c.second.g, c.second.a), (1.0, 0.0, 1.0));
    assert!((c.faded - 0.5).abs() < 0.01, "{}", c.faded);
    assert_eq!((c.patch, c.patch_place, c.hide), (2, 1, 0b101));
    // Every other copy is plain.
    for (i, c) in list.iter().enumerate().filter(|(i, _)| *i != 3) {
        assert!(
            c.second.a == 0.0 && c.faded == 0.0 && c.patch == 0 && c.hide == 0,
            "copy {i}: {c:?}"
        );
    }
    // A plain look takes it off again.
    crowd::set_row_look(&mut dressed.world, CROWD, 3, CrowdRowLook::default()).unwrap();
    assert!(crowd::row_look(&dressed.world, CROWD, 3).is_none());
}

#[test]
fn row_looks_survive_a_snapshot_and_go_with_their_row() {
    let mut a = field();
    for _ in 0..10 {
        a.step();
    }
    crowd::set_row_look(&mut a.world, CROWD, 7, red()).unwrap();
    let snap = a.save_state();
    let mut b = field();
    b.restore(&snap).unwrap();
    assert_eq!(
        crowd::row_look(&b.world, CROWD, 7),
        crowd::row_look(&a.world, CROWD, 7)
    );
    assert!(crowd::row_look(&b.world, CROWD, 7).is_some());
    for _ in 0..30 {
        a.step();
        b.step();
    }
    assert_eq!(a.state_hash(), b.state_hash());
    // A snapshot without looks restores none over a sim that had some.
    let clean = field().save_state();
    b.restore(&clean).unwrap();
    assert!(crowd::row_look(&b.world, CROWD, 7).is_none());
}

#[test]
fn bad_looks_are_refused() {
    let mut sim = field();
    for _ in 0..10 {
        sim.step();
    }
    let nan = CrowdRowLook {
        fade: f32::NAN,
        ..CrowdRowLook::default()
    };
    assert!(crowd::set_row_look(&mut sim.world, CROWD, 0, nan).is_err());
    let big = CrowdRowLook {
        patch: 256,
        ..CrowdRowLook::default()
    };
    assert!(crowd::set_row_look(&mut sim.world, CROWD, 0, big).is_err());
    assert!(
        crowd::set_row_look(&mut sim.world, CROWD, 59, red()).is_err(),
        "a free row"
    );
    assert!(
        crowd::set_row_look(&mut sim.world, 999, 0, red()).is_err(),
        "no such crowd"
    );
}
