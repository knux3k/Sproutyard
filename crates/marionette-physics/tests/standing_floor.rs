//! Standing on a box floor (decision 0718): a character and a plain dynamic capsule stay on
//! top of it instead of sinking in.

use marionette_core::Sim;
use marionette_core::scene::SceneId;
use marionette_core::spatial::Transform;
use marionette_physics::PhysicsModule;
use serde_json::{Value, json};
use std::sync::Arc;

fn t(p: [f32; 3]) -> Value {
    json!({ "translation": { "x": p[0], "y": p[1], "z": p[2] }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
            "scale": { "x": 1, "y": 1, "z": 1 } })
}

fn collider(shape: Value) -> Value {
    json!({ "shape": shape, "friction": 0.7, "restitution": 0, "density": 1, "sensor": false })
}

fn scene(character: bool, y0: f32) -> String {
    let body = if character {
        json!({ "kind": "Kinematic", "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": true })
    } else {
        json!({ "kind": "Dynamic", "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": true })
    };
    let mut c = json!({
        "Transform": t([0.0, y0, 0.0]), "RigidBody": body,
        "Collider": collider(json!({ "Capsule": { "half_height": 0.5, "radius": 0.3 } })) });
    if character {
        c["CharacterController"] = json!({ "speed": 4.0, "jump_speed": 5.0, "gravity": 9.81, "mass": 70.0,
                                           "move_x": "", "move_forward": "", "jump": "" });
    }
    json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } },
        "entities": [
            { "id": 1, "name": "floor", "components": {
                "Transform": t([0.0, -0.5, 0.0]),
                "RigidBody": { "kind": "Fixed", "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": false },
                "Collider": collider(json!({ "Cuboid": { "half_extents": { "x": 20.0, "y": 0.5, "z": 20.0 } } })) } },
            { "id": 2, "name": "who", "components": c }
        ]
    })
    .to_string()
}

fn height(sim: &mut Sim) -> f32 {
    let mut q = sim.world.query::<(&Transform, &SceneId)>();
    q.iter(&sim.world)
        .find(|(_, i)| i.0 == 2)
        .map(|(t, _)| t.translation.y)
        .unwrap()
}

fn run(character: bool, y0: f32) -> (f32, f32) {
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn marionette_core::Module>]);
    let mut sim = Sim::with_modules(&scene(character, y0), None, 1, modules, Default::default()).unwrap();
    for _ in 0..60 {
        sim.step();
    }
    let a = height(&mut sim);
    for _ in 0..120 {
        sim.step();
    }
    (a, height(&mut sim))
}

#[test]
fn character_does_not_sink() {
    // Placed touching the floor: Rapier's controller let it through step by step.
    let (a, b) = run(true, 0.8);
    println!("character {a} {b}");
    assert!(a - b < 0.005, "sank {} m", a - b);
}

#[test]
fn dynamic_capsule_does_not_sink() {
    let (a, b) = run(false, 0.8);
    println!("dynamic {a} {b}");
    assert!(a - b < 0.005, "sank {} m", a - b);
}

#[test]
fn character_dropped_onto_floor_rests_on_it() {
    let (a, b) = run(true, 1.5);
    assert!((a - b).abs() < 0.001 && (a - 0.81).abs() < 0.01, "{a} {b}");
}
