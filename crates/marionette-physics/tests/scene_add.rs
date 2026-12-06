//! Added scenes (CORE-5, decision 0349) with physics: an added scene's colliders get bodies
//! right after the tick that asked for them, without the bodies already running being built
//! again, and a removal takes them away. Adding and removing the 1,000-collider scene of the
//! levels example 25 times leaves the body and entity counts where they started (the
//! `scene-add-cycle` stability mode does it for the long run).

use marionette_core::compose::{SceneAdd, SceneAddRequest, SceneRemove};
use marionette_core::scene::SceneId;
use marionette_core::{Module, Sim};
use marionette_physics::{PhysicsModule, body_count};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;

fn sim() -> Sim {
    let text = json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "gravity": { "x": 0.0, "y": -9.81, "z": 0.0 }, "mode": "Dim3" } },
        "entities": [ { "id": 1, "name": "ball", "components": {
            "Transform": { "translation": { "x": 0.25, "y": 3.0, "z": 0.25 }, "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 }, "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } },
            "Collider": { "shape": { "Ball": { "radius": 0.5 } }, "density": 1.0, "friction": 0.7, "restitution": 0.1, "sensor": false },
            "RigidBody": { "kind": "Dynamic", "gravity_scale": 1.0, "linear_damping": 0.0, "angular_damping": 0.1, "lock_rotations": false },
            "Velocity": { "x": 0.0, "y": 0.0, "z": 0.0 }, "AngularVelocity": { "x": 0.0, "y": 0.0, "z": 0.0 }
        } } ]
    })
    .to_string();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/levels");
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn Module>]);
    Sim::with_modules(&text, None, 0, modules, dir).unwrap()
}

fn entities(sim: &mut Sim) -> usize {
    sim.world.query::<&SceneId>().iter(&sim.world).count()
}

#[test]
fn added_colliders_get_bodies_at_once_and_go_with_their_scene() {
    let mut sim = sim();
    sim.step();
    let start = body_count(&sim.world);
    assert_eq!(start, 1);
    let mut ball_y = Vec::new();
    for round in 0..25 {
        sim.world.insert_resource(SceneAdd {
            list: vec![SceneAddRequest {
                path: "crowd.scene.json".into(),
                tag: "crowd".into(),
            }],
        });
        sim.step();
        assert_eq!(body_count(&sim.world), start + 1000, "round {round}");
        assert_eq!(entities(&mut sim), 1001);
        sim.step();
        sim.world.insert_resource(SceneRemove {
            tags: vec!["crowd".into()],
        });
        sim.step();
        // Bodies of removed entities leave at the next physics step, as after a destroy.
        sim.step();
        assert_eq!(body_count(&sim.world), start, "round {round}");
        assert_eq!(entities(&mut sim), 1);
        let snap = sim.snapshot();
        ball_y.push(snap.entities[0].components["Transform"]["translation"]["y"].clone());
    }
    let failed = sim
        .events()
        .events
        .iter()
        .filter(|e| e.kind == "scene_add_failed")
        .count();
    assert_eq!(failed, 0);
    // The ball kept falling through every add: its body was never built again.
    assert!(ball_y.windows(2).any(|w| w[0] != w[1]));
}
