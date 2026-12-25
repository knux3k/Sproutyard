//! Numbers the solver cannot use: refused when read, and said when game code sets one.

use engine_core::builtin::Velocity;
use engine_core::scene::SceneId;
use engine_core::{Module, Sim};
use engine_physics::PhysicsModule;
use serde_json::{Value, json};
use std::sync::Arc;

fn scene(velocity: Value) -> String {
    let v = |x: f32, y: f32, z: f32| json!({ "x": x, "y": y, "z": z });
    json!({ "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "mode": "Dim3", "gravity": v(0.0, -9.81, 0.0) } },
        "entities": [{ "id": 2, "components": {
            "Transform": { "translation": v(0.0, 3.0, 0.0), "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": v(1.0, 1.0, 1.0) },
            "Collider": { "shape": { "Cuboid": { "half_extents": v(0.5, 0.5, 0.5) } }, "friction": 0.6, "restitution": 0, "density": 1, "sensor": false },
            "RigidBody": { "kind": "Dynamic", "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": false },
            "Velocity": velocity } }] })
    .to_string()
}

fn sim(text: &str) -> Result<Sim, engine_core::Errors> {
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn Module>]);
    Sim::with_modules(text, None, 0, modules, Default::default())
}

#[test]
fn a_velocity_past_f32_is_refused_when_read() {
    let err = sim(&scene(json!({ "x": 1e39, "y": 0, "z": 0 }))).err().unwrap();
    assert!(format!("{err:?}").contains("finite"), "{err:?}");
    assert!(sim(&scene(json!({ "x": 1.0, "y": 0, "z": 0 }))).is_ok());
}

#[test]
fn a_body_stopped_for_a_nan_says_so() {
    let mut s = sim(&scene(json!({ "x": 0, "y": 0, "z": 0 }))).unwrap();
    s.run(2);
    let mut q = s.world.query::<(&SceneId, &mut Velocity)>();
    for (_, mut v) in q.iter_mut(&mut s.world) {
        v.x = f32::NAN;
    }
    s.run(2);
    let errors: Vec<_> = s
        .events()
        .events
        .iter()
        .filter(|e| e.kind == "physics_error")
        .collect();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].entity, Some(2));
    assert_eq!(errors[0].detail["code"], "physics.not_finite");
}
