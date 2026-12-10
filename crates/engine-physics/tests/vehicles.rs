//! Wheeled vehicles (package PHY-3, decisions 0473, 0474): a dynamic body held up and driven
//! by ray-cast wheels. A car settles on flat ground and on a slope without creeping, drives,
//! brakes, reverses and steers the right way, its drawn wheels follow, and runs repeat bit for
//! bit, also from a snapshot.

use bevy_ecs::entity::Entity;
use engine_core::Sim;
use engine_core::hierarchy::ChildOf;
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use engine_physics::PhysicsModule;
use engine_physics::vehicle::{VehicleInput, VehicleState};
use serde_json::{Value, json};
use std::sync::Arc;

const GROUND: u64 = 1;
const CAR: u64 = 2;
const WHEEL: u64 = 3;

fn t(p: [f32; 3], q: [f32; 4]) -> Value {
    json!({ "translation": { "x": p[0], "y": p[1], "z": p[2] },
            "rotation": { "x": q[0], "y": q[1], "z": q[2], "w": q[3] },
            "scale": { "x": 1, "y": 1, "z": 1 } })
}

const ID: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

fn collider(shape: Value, density: f32) -> Value {
    json!({ "shape": shape, "friction": 0.7, "restitution": 0, "density": density, "sensor": false })
}

/// A 1.8 x 0.6 x 4 m car of about 1,080 kg on four wheels of 0.35 m.
pub fn vehicle() -> Value {
    let wheel = |x: f32, z: f32, front: bool| {
        json!({ "position": { "x": x, "y": -0.1, "z": z }, "radius": 0.35, "rest_length": 0.3,
                "steered": front, "driven": !front })
    };
    json!({
        "wheels": [wheel(-0.8, -1.3, true), wheel(0.8, -1.3, true), wheel(-0.8, 1.3, false), wheel(0.8, 1.3, false)],
        "engine_force": 3000.0, "brake_force": 6000.0, "max_steer": 30.0,
        "suspension_stiffness": 30.0, "suspension_damping": 4.0, "suspension_travel": 0.25,
        "grip": 2.0, "side_grip": 1.0,
        "throttle": "", "brake": "", "steer": ""
    })
}

fn car(at: [f32; 3], q: [f32; 4], input: bool) -> Value {
    let mut c = json!({
        "Transform": t(at, q),
        "RigidBody": { "kind": "Dynamic", "linear_damping": 0.05, "angular_damping": 0.5, "gravity_scale": 1, "lock_rotations": false },
        "Collider": collider(json!({ "Cuboid": { "half_extents": { "x": 0.9, "y": 0.3, "z": 2.0 } } }), 250.0),
        "Velocity": { "x": 0, "y": 0, "z": 0 },
        "AngularVelocity": { "x": 0, "y": 0, "z": 0 },
        "Vehicle": vehicle()
    });
    if input {
        c["VehicleInput"] = json!({ "throttle": 0.0, "brake": 0.0, "steer": 0.0 });
    }
    c
}

/// A ground box tilted by `slope` degrees about X (the car's forward runs up the slope) or
/// about Z (`across`), a car dropped on it and a drawn wheel under its front left corner.
fn scene(mode: &str, slope: f32, across: bool) -> String {
    let (s, c) = (slope.to_radians() * 0.5).sin_cos();
    let q = if across {
        [0.0, 0.0, s, c]
    } else {
        [s, 0.0, 0.0, c]
    };
    // The car sits 0.8 m above the slope's surface at the origin, tilted with it.
    let up = if across {
        [-(2.0 * s * c), 1.0 - 2.0 * s * s, 0.0]
    } else {
        [0.0, 1.0 - 2.0 * s * s, 2.0 * s * c]
    };
    json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "mode": mode, "gravity": { "x": 0, "y": -9.81, "z": 0 } } },
        "entities": [
            { "id": GROUND, "name": "ground", "components": {
                "Transform": t([-0.5 * up[0], -0.5 * up[1], -0.5 * up[2]], q),
                "Collider": collider(json!({ "Cuboid": { "half_extents": { "x": 100, "y": 0.5, "z": 100 } } }), 1.0) } },
            { "id": CAR, "name": "car", "components": car([0.8 * up[0], 0.8 * up[1], 0.8 * up[2]], q, true) },
            { "id": WHEEL, "name": "wheel", "components": {
                "ChildOf": { "parent": CAR, "translation": { "x": 0, "y": 0, "z": 0 },
                             "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } },
                "VehicleWheelPose": { "wheel": 0 } } }
        ]
    })
    .to_string()
}

fn sim(text: &str) -> Sim {
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn engine_core::Module>]);
    Sim::with_modules(text, None, 1, modules, Default::default()).unwrap()
}

fn entity(sim: &mut Sim, id: u64) -> Entity {
    let mut q = sim.world.query::<(Entity, &SceneId)>();
    q.iter(&sim.world).find(|(_, i)| i.0 == id).unwrap().0
}

fn pose(sim: &mut Sim) -> Transform {
    let e = entity(sim, CAR);
    *sim.world.get::<Transform>(e).unwrap()
}

fn state(sim: &mut Sim) -> VehicleState {
    let e = entity(sim, CAR);
    sim.world.get::<VehicleState>(e).cloned().unwrap()
}

fn set_input(sim: &mut Sim, throttle: f32, brake: f32, steer: f32) {
    let e = entity(sim, CAR);
    *sim.world.get_mut::<VehicleInput>(e).unwrap() = VehicleInput {
        throttle,
        brake,
        steer,
    };
}

fn steps(sim: &mut Sim, n: u32) {
    for _ in 0..n {
        sim.step();
    }
}

fn dist(a: &Transform, b: &Transform) -> f32 {
    let d = [
        a.translation.x - b.translation.x,
        a.translation.y - b.translation.y,
        a.translation.z - b.translation.z,
    ];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// Yaw about +Y of a rotation, radians (positive turns -Z toward -X, to the left).
fn yaw(t: &Transform) -> f32 {
    let r = t.rotation;
    // The forward axis (-Z) turned by the rotation, flattened.
    let fx = -2.0 * (r.x * r.z + r.w * r.y);
    let fz = -(1.0 - 2.0 * (r.x * r.x + r.y * r.y));
    (-fx).atan2(-fz)
}

#[test]
fn a_car_settles_on_flat_ground_on_its_springs() {
    let mut s = sim(&scene("Dim3", 0.0, false));
    steps(&mut s, 180);
    let st = state(&mut s);
    assert_eq!(st.on_ground, 4, "all wheels down: {st:?}");
    // Each wheel carries a quarter of the weight: 9.81 / (4 * 30) = 0.082 m of the 0.3 m rest
    // length is pressed in.
    for w in &st.wheels {
        assert!((w.suspension - 0.218).abs() < 0.01, "suspension {}", w.suspension);
    }
    let a = pose(&mut s);
    steps(&mut s, 600);
    let b = pose(&mut s);
    assert!(dist(&a, &b) < 1e-3, "drift at rest {}", dist(&a, &b));
    assert!(state(&mut s).speed.abs() < 1e-3);
}

/// Settles a braked car on a slope for 3 s, then measures how far it moves in 10 s more.
fn creep(slope: f32, across: bool) -> f32 {
    let mut s = sim(&scene("Dim3", slope, across));
    set_input(&mut s, 0.0, 1.0, 0.0);
    steps(&mut s, 180);
    assert_eq!(state(&mut s).on_ground, 4, "{slope} degrees: all wheels down");
    let a = pose(&mut s);
    steps(&mut s, 600);
    let b = pose(&mut s);
    assert!((yaw(&b) - yaw(&a)).abs() < 1e-4, "{slope} degrees: turned");
    dist(&a, &b)
}

#[test]
fn a_braked_car_holds_on_a_slope_without_creeping() {
    for slope in [5.0, 10.0, 15.0] {
        let d = creep(slope, false);
        assert!(d < 0.001, "{slope} degrees up the slope: crept {d} m in 10 s");
    }
}

#[test]
fn a_car_parked_across_a_slope_does_not_slide_sideways() {
    let d = creep(10.0, true);
    assert!(d < 0.001, "across a 10 degree slope: slid {d} m in 10 s");
}

#[test]
fn an_unbraked_car_rolls_down_a_slope() {
    let mut s = sim(&scene("Dim3", 10.0, false));
    steps(&mut s, 180);
    let a = pose(&mut s);
    steps(&mut s, 120);
    // The slope rises toward -Z (forward): the car rolls backwards, toward +Z.
    assert!(pose(&mut s).translation.z > a.translation.z + 0.5);
    assert!(state(&mut s).speed < -0.5);
}

#[test]
fn throttle_drives_forward_brake_stops_and_reverse_backs_up() {
    let mut s = sim(&scene("Dim3", 0.0, false));
    steps(&mut s, 60);
    let start = pose(&mut s);
    set_input(&mut s, 1.0, 0.0, 0.0);
    steps(&mut s, 180);
    let st = state(&mut s);
    let p = pose(&mut s);
    assert!(st.speed > 5.0, "speed after 3 s of throttle: {}", st.speed);
    assert!(
        p.translation.z < start.translation.z - 5.0,
        "moved toward -Z: {:?}",
        p.translation
    );
    assert!(p.translation.x.abs() < 0.05, "straight: x {}", p.translation.x);
    // A negative throttle at speed brakes: no reversing until it has nearly stopped.
    set_input(&mut s, -1.0, 0.0, 0.0);
    let mut slowest = st.speed;
    for _ in 0..240 {
        s.step();
        let v = state(&mut s).speed;
        if v > 0.0 {
            slowest = slowest.min(v);
        }
    }
    assert!(slowest < 0.6, "braked to a stop first");
    assert!(
        state(&mut s).speed < -0.5,
        "then reverses: {}",
        state(&mut s).speed
    );
    // The drawn wheel spins backwards now; its spin stays in 0..2π.
    let w = state(&mut s).wheels[0];
    assert!((0.0..std::f32::consts::TAU).contains(&w.spin));
}

#[test]
fn steering_right_turns_right_and_left_turns_left() {
    for (steer, sign) in [(1.0f32, -1.0f32), (-1.0, 1.0)] {
        let mut s = sim(&scene("Dim3", 0.0, false));
        steps(&mut s, 60);
        set_input(&mut s, 0.6, 0.0, steer);
        steps(&mut s, 180);
        let p = pose(&mut s);
        let y = yaw(&p);
        assert!(y * sign > 0.3, "steer {steer}: yaw {y}");
        // Turning right from -Z goes toward +X.
        assert!(
            p.translation.x * -sign > 0.5,
            "steer {steer}: x {}",
            p.translation.x
        );
        let st = state(&mut s);
        assert!((st.steer - sign * 30f32.to_radians()).abs() < 1e-5);
    }
}

#[test]
fn the_drawn_wheel_follows_the_suspension_and_steering() {
    let mut s = sim(&scene("Dim3", 0.0, false));
    steps(&mut s, 120);
    let we = entity(&mut s, WHEEL);
    let c = *s.world.get::<ChildOf>(we).unwrap();
    let st = state(&mut s);
    assert!((c.translation.x + 0.8).abs() < 1e-6 && (c.translation.z + 1.3).abs() < 1e-6);
    assert!((c.translation.y - (-0.1 - st.wheels[0].suspension)).abs() < 1e-6);
    // Its world placement follows the car (the hierarchy places it after physics).
    let wt = *s.world.get::<Transform>(we).unwrap();
    let car = pose(&mut s);
    assert!((wt.translation.y - (car.translation.y - 0.1 - st.wheels[0].suspension)).abs() < 0.01);
    // Steered left, the wheel's turn about +Y is positive.
    set_input(&mut s, 0.0, 0.0, -1.0);
    steps(&mut s, 2);
    let c = *s.world.get::<ChildOf>(we).unwrap();
    let r = c.rotation;
    assert!(r.y > 0.2 && r.w > 0.9, "steered left: {r:?}");
}

#[test]
fn a_two_d_scene_ignores_a_vehicle() {
    let text = json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "mode": "Dim2", "gravity": { "x": 0, "y": -9.81, "z": 0 } } },
        "entities": [
            { "id": GROUND, "components": { "Transform": t([0.0, -0.5, 0.0], ID),
                "Collider": collider(json!({ "Cuboid": { "half_extents": { "x": 50, "y": 0.5, "z": 0 } } }), 1.0) } },
            { "id": CAR, "components": car([0.0, 2.0, 0.0], ID, true) }
        ]
    })
    .to_string();
    let mut s = sim(&text);
    steps(&mut s, 120);
    let e = entity(&mut s, CAR);
    assert!(s.world.get::<VehicleState>(e).is_none());
    // It fell onto the ground on its box like any body.
    assert!(pose(&mut s).translation.y < 0.4);
}

#[test]
fn bad_vehicle_values_are_refused() {
    let base = car([0.0, 1.0, 0.0], ID, false);
    let cases: Vec<(&str, Value)> = vec![
        ("no wheels", json!([])),
        ("zero radius", {
            let mut v = vehicle();
            v["wheels"][0]["radius"] = json!(0.0);
            v["wheels"].take()
        }),
    ];
    for (why, wheels) in cases {
        let mut c = base.clone();
        c["Vehicle"]["wheels"] = wheels;
        let text = json!({ "format": "marionette.scene", "version": 1,
            "resources": { "PhysicsSettings": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } },
            "entities": [ { "id": CAR, "components": c } ] })
        .to_string();
        let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn engine_core::Module>]);
        assert!(
            Sim::with_modules(&text, None, 1, modules, Default::default()).is_err(),
            "{why} is refused"
        );
    }
    let mut c = base;
    c["Vehicle"]["side_grip"] = json!(2.0);
    let text = json!({ "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } },
        "entities": [ { "id": CAR, "components": c } ] })
    .to_string();
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn engine_core::Module>]);
    assert!(Sim::with_modules(&text, None, 1, modules, Default::default()).is_err());
}

/// Twenty cars on a floor, each driven by its own pattern of throttle, brake and steering for
/// 3,000 ticks: two runs end with the same hash, and a snapshot taken half way continues the
/// same.
#[test]
fn twenty_driven_cars_are_deterministic_and_restore_exactly() {
    let mut entities = vec![
        json!({ "id": GROUND, "components": { "Transform": t([0.0, -0.5, 0.0], ID),
        "Collider": collider(json!({ "Cuboid": { "half_extents": { "x": 200, "y": 0.5, "z": 200 } } }), 1.0) } }),
    ];
    for i in 0..20u64 {
        let (x, z) = ((i % 5) as f32 * 8.0 - 16.0, (i / 5) as f32 * 10.0 - 15.0);
        entities.push(json!({ "id": 100 + i, "components": car([x, 0.8, z], ID, true) }));
    }
    let text = json!({ "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } },
        "entities": entities })
    .to_string();
    let drive = |s: &mut Sim, tick: u32| {
        for i in 0..20u64 {
            let e = entity(s, 100 + i);
            let k = (tick as u64 + i * 37) % 400;
            let input = VehicleInput {
                throttle: if k < 250 { 0.8 } else { -1.0 },
                brake: if k > 380 { 1.0 } else { 0.0 },
                steer: if k % 200 < 60 { (i % 3) as f32 - 1.0 } else { 0.0 },
            };
            *s.world.get_mut::<VehicleInput>(e).unwrap() = input;
        }
    };
    let run = |from: Option<&engine_core::SimSnapshot>, start: u32, end: u32| {
        let mut s = sim(&text);
        if let Some(snap) = from {
            s.restore(snap).unwrap();
        }
        let mut half = None;
        for tick in start..end {
            if tick == 1_500 {
                half = Some(s.save_state());
            }
            drive(&mut s, tick);
            s.step();
        }
        (s.state_hash(), half)
    };
    let (a, half) = run(None, 0, 3_000);
    let (b, _) = run(None, 0, 3_000);
    assert_eq!(a, b, "two runs agree");
    let (c, _) = run(Some(&half.unwrap()), 1_500, 3_000);
    assert_eq!(a, c, "restored half way, the same end");
}
