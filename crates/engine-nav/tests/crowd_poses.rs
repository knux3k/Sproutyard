//! Poses of crowd rows (decision 0953): a row holds a clip and a facing, such as lying asleep,
//! until the game takes it away. It reaches the row's drawn copy, stays out of the state hash,
//! survives a snapshot whatever else the crowd saves, and goes when the row is freed. How the
//! copies look is in `engine-cli`'s `tests/animation.rs`.

use engine_core::Sim;
use engine_core::module::{CrowdFilter, CrowdRowLook, CrowdRowPose};
use engine_core::spatial::{BulkDrawContext, CrowdCopy, CrowdDrawHooks};
use engine_jobs::Jobs;
use engine_nav::crowd;
use serde_json::{Value, json};
use std::sync::Arc;

const CROWD: u64 = 100;
const DRAW: u64 = 200;
const ASLEEP: CrowdRowPose = CrowdRowPose {
    clip: 5,
    yaw_degrees: 120.0,
};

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

/// A 40 m area with 20 rows walking to one goal (walk clip 1, idle clip 2), after 10 ticks.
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
                "area": 10, "capacity": 30, "arrive_distance": 1.0, "state": [],
                "goals": [ { "x": 0.0, "y": 0.0, "z": 15.0 } ],
                "kinds": [ { "name": "walker", "speed": 2.0, "radius": 0.3, "draw": DRAW,
                             "walk_clip": 1, "idle_clip": 2 } ] } } },
            { "id": 101, "name": "spawn", "components": { "CrowdSpawn": {
                "crowd": CROWD, "count": 20, "per_tick": 20, "at": { "x": 0.0, "y": 0.0, "z": -15.0 },
                "spread": 4.0, "goal": 0, "kind": 0, "tag": 1 } } }
        ]
    });
    let mut sim = Sim::with_modules(
        &scene.to_string(),
        Some("poses.scene.json"),
        1,
        modules(),
        std::env::temp_dir(),
    )
    .unwrap();
    sim.world.insert_resource(Jobs::with_threads(1));
    for _ in 0..10 {
        sim.step();
    }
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

#[test]
fn a_posed_row_is_drawn_in_its_clip_and_the_simulation_does_not_see_it() {
    let mut plain = field();
    let mut posed = field();
    crowd::set_row_pose(&mut posed.world, CROWD, 3, Some(ASLEEP)).unwrap();
    for _ in 0..60 {
        plain.step();
        posed.step();
    }
    assert_eq!(plain.state_hash(), posed.state_hash());
    let (want, got) = (copies(&plain), copies(&posed));
    assert_eq!(got.len(), 20);
    // The row still walks to its goal; only how it is drawn changed.
    assert_eq!(want[3].clip, 1);
    let held = CrowdCopy {
        clip: 5,
        yaw_degrees: 120.0,
        speed: 1.0,
        ..want[3]
    };
    assert_eq!(got[3], held);
    for i in (0..20).filter(|i| *i != 3) {
        assert_eq!(got[i], want[i], "copy {i}");
    }
    // Taking the pose away draws the row as it was.
    crowd::set_row_pose(&mut posed.world, CROWD, 3, None).unwrap();
    assert!(crowd::row_pose(&posed.world, CROWD, 3).is_none());
    assert_eq!(copies(&posed), want);
}

#[test]
fn poses_survive_a_snapshot_with_and_without_looks() {
    for dressed in [false, true] {
        let mut a = field();
        crowd::set_row_pose(&mut a.world, CROWD, 7, Some(ASLEEP)).unwrap();
        if dressed {
            let look = CrowdRowLook {
                fade: 0.5,
                ..CrowdRowLook::default()
            };
            crowd::set_row_look(&mut a.world, CROWD, 4, look).unwrap();
        }
        let snap = a.save_state();
        let mut b = field();
        // A pose the snapshot does not have goes.
        crowd::set_row_pose(&mut b.world, CROWD, 1, Some(ASLEEP)).unwrap();
        b.restore(&snap).unwrap();
        b.world.insert_resource(Jobs::with_threads(1));
        assert_eq!(copies(&b), copies(&a), "dressed {dressed}");
        let kept = crowd::row_pose(&b.world, CROWD, 7).unwrap();
        assert_eq!((kept.clip, kept.yaw_degrees), (5, 120.0));
        assert!(crowd::row_pose(&b.world, CROWD, 1).is_none());
        assert_eq!(crowd::row_look(&b.world, CROWD, 4).is_some(), dressed);
        // Saved again before a tick, the bytes are the same.
        assert!(b.save_state().modules == snap.modules, "dressed {dressed}");
        for _ in 0..30 {
            a.step();
            b.step();
        }
        assert_eq!(a.state_hash(), b.state_hash());
        assert_eq!(copies(&b), copies(&a));
    }
}

#[test]
fn a_pose_goes_with_its_row_and_bad_ones_are_refused() {
    let mut sim = field();
    crowd::set_row_pose(&mut sim.world, CROWD, 2, Some(ASLEEP)).unwrap();
    crowd::remove_rows(&mut sim.world, CROWD, &[2], &CrowdFilter::default()).unwrap();
    assert!(crowd::row_pose(&sim.world, CROWD, 2).is_none());
    // Freed row, unknown row, unknown crowd, a facing that is no number.
    assert!(crowd::set_row_pose(&mut sim.world, CROWD, 2, Some(ASLEEP)).is_err());
    assert!(crowd::set_row_pose(&mut sim.world, CROWD, 29, Some(ASLEEP)).is_err());
    assert!(crowd::set_row_pose(&mut sim.world, 999, 0, Some(ASLEEP)).is_err());
    let nan = CrowdRowPose {
        clip: 0,
        yaw_degrees: f32::NAN,
    };
    assert!(crowd::set_row_pose(&mut sim.world, CROWD, 0, Some(nan)).is_err());
    assert!(crowd::row_pose(&sim.world, CROWD, 0).is_none());
}
