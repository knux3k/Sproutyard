//! The round built-in meshes (`primitive:cylinder`, `cone`, `capsule`, `capsule:<r>:<h>`) work
//! as `ConvexHull` colliders: each one dropped a little above a floor comes to rest standing
//! on its flat or round end at the height its mesh implies.

use marionette_core::Sim;
use marionette_core::scene::SceneId;
use marionette_core::spatial::Transform;
use marionette_physics::PhysicsModule;
use serde_json::{Value, json};
use std::sync::Arc;

fn t(y: f32) -> Value {
    json!({ "translation": { "x": 0, "y": y, "z": 0 }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
            "scale": { "x": 1, "y": 1, "z": 1 } })
}

fn collider(shape: Value) -> Value {
    json!({ "shape": shape, "friction": 0.7, "restitution": 0, "density": 1, "sensor": false })
}

fn rests_at(model: &str) -> f32 {
    let text = json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } },
        "entities": [
            { "id": 1, "name": "floor", "components": {
                "Transform": t(-0.5),
                "RigidBody": { "kind": "Fixed", "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": false },
                "Collider": collider(json!({ "Cuboid": { "half_extents": { "x": 10, "y": 0.5, "z": 10 } } })) } },
            { "id": 2, "name": "shape", "components": {
                "Transform": t(2.5),
                "RigidBody": { "kind": "Dynamic", "linear_damping": 0, "angular_damping": 0.5, "gravity_scale": 1, "lock_rotations": false },
                "Collider": collider(json!({ "ConvexHull": { "model": model } })) } }
        ]
    })
    .to_string();
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn marionette_core::Module>]);
    let mut sim = Sim::with_modules(&text, None, 1, modules, Default::default()).expect("scene builds");
    for _ in 0..300 {
        sim.step();
    }
    let mut q = sim.world.query::<(&SceneId, &Transform)>();
    let y = q
        .iter(&sim.world)
        .find(|(id, _)| id.0 == 2)
        .map(|(_, t)| t.translation.y);
    y.expect("shape entity exists")
}

#[test]
fn round_primitives_rest_on_the_floor_as_convex_hulls() {
    // The cylinder and cone stand on a flat end, at half their height.
    for model in ["primitive:cylinder", "primitive:cone"] {
        let y = rests_at(model);
        assert!((y - 0.5).abs() < 0.08, "{model} rests at {y}, expected 0.5");
    }
    // A capsule has no flat end, so it may stay balanced upright or tip over: either way its
    // center is between its radius (lying) and its half total height (upright).
    for (model, radius, upright) in [
        ("primitive:capsule", 0.5, 1.0),
        ("primitive:capsule:0.25:0.6", 0.25, 0.85),
    ] {
        let y = rests_at(model);
        assert!(y > radius - 0.05 && y < upright + 0.05, "{model} rests at {y}");
    }
}
