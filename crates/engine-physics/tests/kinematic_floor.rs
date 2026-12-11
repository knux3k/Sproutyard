//! Decision 0737: a character walks on a kinematic floor (a `Kinematic` body, or a bare
//! collider on a child, which follows its parent as a kinematic body, decision 0272) exactly
//! as on a fixed one. Before, it stopped within half a metre: Rapier's controller drops its
//! slide off a kinematic surface.

use engine_core::Sim;
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use engine_physics::PhysicsModule;
use serde_json::{Value, json};
use std::sync::Arc;

fn t(p: [f32; 3]) -> Value {
    json!({ "translation": { "x": p[0], "y": p[1], "z": p[2] }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
            "scale": { "x": 1, "y": 1, "z": 1 } })
}

fn body(kind: &str) -> Value {
    json!({ "kind": kind, "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": true })
}

fn collider(shape: Value) -> Value {
    json!({ "shape": shape, "friction": 0.7, "restitution": 0, "density": 1, "sensor": false })
}

#[derive(Clone, Copy, Debug)]
enum Floor {
    Fixed,
    Kinematic,
    Child,
    /// A child collider whose parent moves at 2 m/s along x.
    MovingChild,
}

fn scene(floor: Floor, options: bool) -> String {
    let shape = collider(json!({ "Cuboid": { "half_extents": { "x": 20.0, "y": 0.5, "z": 20.0 } } }));
    let mut entities = vec![];
    match floor {
        Floor::Fixed | Floor::Kinematic => {
            let kind = if matches!(floor, Floor::Fixed) {
                "Fixed"
            } else {
                "Kinematic"
            };
            entities.push(json!({ "id": 1, "components": {
                "Transform": t([0.0, -0.5, 0.0]), "RigidBody": body(kind), "Collider": shape } }));
        }
        Floor::Child | Floor::MovingChild => {
            let mut parent = json!({ "Transform": t([0.0, -1.0, 0.0]) });
            if matches!(floor, Floor::MovingChild) {
                parent["Position"] = json!({ "x": 0, "y": -1, "z": 0 });
                parent["Velocity"] = json!({ "x": 2, "y": 0, "z": 0 });
            }
            entities.push(json!({ "id": 1, "components": parent }));
            let mut place = t([0.0, 0.5, 0.0]);
            place["parent"] = json!(1);
            entities.push(json!({ "id": 3, "components": {
                "Transform": t([0.0, -0.5, 0.0]), "ChildOf": place, "Collider": shape } }));
        }
    }
    let mut c = json!({
        "Transform": t([0.0, 0.81, 0.0]), "RigidBody": body("Kinematic"),
        "Collider": collider(json!({ "Capsule": { "half_height": 0.5, "radius": 0.3 } })),
        "CharacterController": { "speed": 4.0, "jump_speed": 5.0, "gravity": 9.81, "mass": 70.0,
                                 "move_x": "", "move_forward": "", "jump": "" },
        "CharacterInput": { "move_x": 0.0, "move_forward": 1.0, "jump": false } });
    if options {
        c["CharacterOptions"] = json!({ "step_height": 0.3, "step_min_width": 0.1, "max_climb_slope": 45.0,
            "min_slide_slope": 50.0, "snap_distance": 0.2, "ride_platforms": true, "keep_platform_velocity": false });
    }
    entities.push(json!({ "id": 2, "name": "who", "components": c }));
    json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } },
        "entities": entities,
    })
    .to_string()
}

fn at(sim: &mut Sim) -> [f32; 3] {
    let mut q = sim.world.query::<(&Transform, &SceneId)>();
    q.iter(&sim.world)
        .find(|(_, i)| i.0 == 2)
        .map(|(t, _)| [t.translation.x, t.translation.y, t.translation.z])
        .unwrap()
}

fn walk(floor: Floor, options: bool) -> [f32; 3] {
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn engine_core::Module>]);
    let mut sim = Sim::with_modules(&scene(floor, options), None, 1, modules, Default::default()).unwrap();
    for _ in 0..60 {
        sim.step();
    }
    at(&mut sim)
}

#[test]
fn walks_on_a_kinematic_or_child_floor_as_on_a_fixed_one() {
    for options in [false, true] {
        let fixed = walk(Floor::Fixed, options);
        assert!(fixed[2] < -3.5, "one second at 4 m/s on a fixed floor: {fixed:?}");
        for floor in [Floor::Kinematic, Floor::Child] {
            let got = walk(floor, options);
            // Bit for bit: a resting kinematic body is the same floor as a fixed one.
            assert_eq!(got, fixed, "{floor:?} options={options}");
        }
    }
}

#[test]
fn a_rider_walks_across_a_moving_child_floor() {
    let still = walk(Floor::Child, true);
    let moving = walk(Floor::MovingChild, true);
    // Carried 2 m along x in the second (60 steps at 2 m/s), and walked on at 4 m/s along z
    // (the first steps, before it stands, differ from the floor at rest).
    assert!((moving[0] - 2.0).abs() < 0.05, "carried: {moving:?}");
    assert!(moving[2] < -3.5, "walked: {moving:?} vs {still:?}");
    assert!((moving[1] - still[1]).abs() < 0.005, "stands on it: {moving:?}");
}
