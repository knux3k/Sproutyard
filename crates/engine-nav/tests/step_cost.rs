//! The walks whose instructions `scripts/crowd-step-cost.sh` counts (decision 0954): the same
//! crowd of 2,000 rows, all close enough to steer round each other, crossing in four streams on
//! flat ground and on a round world where three of its faces meet.

use engine_core::Sim;
use engine_jobs::Jobs;
use engine_nav::crowd::{self, CrowdModule};
use serde_json::{Value, json};
use std::sync::Arc;

const TICKS: u32 = 120;
/// Ticks before the count starts: rows added, walking, and the fields settled.
const WARM: u32 = 60;

fn tf(p: [f64; 3]) -> Value {
    json!({ "translation": { "x": p[0], "y": p[1], "z": p[2] },
        "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
        "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } })
}

/// Four streams of 500 rows from 60 m away towards the far side, `place(e, s)` being the point
/// `s` of the way out along the `e`th of two crossing lines.
fn crowd_scene(area: Value, place: impl Fn(usize, f64) -> [f64; 3]) -> Sim {
    let at = |e, s| {
        let p = place(e, s);
        json!({ "x": p[0], "y": p[1], "z": p[2] })
    };
    let ends = [(0, -1.0), (0, 1.0), (1, -1.0), (1, 1.0)];
    let goals: Vec<Value> = ends.iter().map(|&(e, s)| at(e, -4.0 * s)).collect();
    let mut entities = vec![
        json!({ "id": 10, "components": area }),
        json!({ "id": 100, "components": { "Crowd": {
            "area": 10, "capacity": 2000, "arrive_distance": 5.0, "state": [], "goals": goals,
            "kinds": [ { "name": "walker", "speed": 2.0, "radius": 0.3, "draw": null,
                         "walk_clip": 0, "idle_clip": 0 } ] } } }),
    ];
    for (k, &(e, s)) in ends.iter().enumerate() {
        entities.push(
            json!({ "id": 101 + k, "components": { "CrowdSpawn": { "crowd": 100, "count": 500,
            "per_tick": 500, "at": at(e, s), "spread": 30.0, "goal": k, "kind": 0, "tag": k } } }),
        );
    }
    let scene = json!({ "format": "marionette.scene", "version": 1, "entities": entities,
        "resources": { "FixedStep": { "dt": 0.016666668 } } });
    let modules: engine_core::Modules = Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_nav::NavModule),
        Box::new(CrowdModule),
    ]);
    let mut sim = Sim::with_modules(
        &scene.to_string(),
        Some("cost.scene.json"),
        1,
        modules,
        std::env::temp_dir(),
    )
    .unwrap();
    // One thread: a count taken of one thread is the whole of the work.
    sim.world.insert_resource(Jobs::with_threads(1));
    sim
}

/// Steps the count is taken of, under a name the script gives valgrind.
#[inline(never)]
fn counted_steps(sim: &mut Sim) {
    for _ in 0..TICKS {
        sim.step();
    }
}

fn walk(mut sim: Sim) {
    for _ in 0..WARM {
        sim.step();
    }
    counted_steps(&mut sim);
    let moving = (0..2000)
        .filter(|&r| crowd::row_view(&sim.world, 100, r).is_ok_and(|v| v.status == "moving"))
        .count();
    assert_eq!(moving, 2000);
    println!("hash {}", sim.state_hash());
}

#[test]
#[ignore = "run by scripts/crowd-step-cost.sh under valgrind"]
fn a_crowd_crosses_flat_ground() {
    let area = json!({ "Transform": tf([0.0; 3]), "NavArea": { "size": { "x": 600.0, "y": 4.0, "z": 600.0 },
        "cell": 2.0, "max_grade": 1.0, "step_height": 0.5, "clearance": 0.5 } });
    walk(crowd_scene(area, |e, s| {
        if e == 0 {
            [60.0 * s, 0.0, 0.0]
        } else {
            [0.0, 0.0, 60.0 * s]
        }
    }));
}

#[test]
#[ignore = "run by scripts/crowd-step-cost.sh under valgrind"]
fn a_crowd_crosses_a_corner_of_a_round_world() {
    let r = 1000.0f64;
    let area = json!({ "Transform": tf([0.0; 3]), "NavSurface": { "radius": r, "resolution": 128,
        "max_grade": 1.0, "probe": 0.0, "sea_level": 0.0, "clearance": 0.0 } });
    // The corner's direction and two directions across it.
    let k = 1.0 / 3f64.sqrt();
    let e1 = [0.5f64.sqrt(), -(0.5f64.sqrt()), 0.0];
    let e2 = [k * 0.5f64.sqrt(), k * 0.5f64.sqrt(), -2.0 * k * 0.5f64.sqrt()];
    walk(crowd_scene(area, move |e, s| {
        let a = 60.0 * s / r;
        let across = if e == 0 { e1 } else { e2 };
        [0, 1, 2].map(|i| r * (a.cos() * k + a.sin() * across[i]))
    }));
}
