//! Characters on moving platforms, steps and slopes (package PHY-1, decisions 0470, 0471).
//!
//! Platforms here are kinematic bodies moved by test code writing their `Transform` before
//! each step, as a game module or a script does. A rider must keep its place on the
//! platform within 1 cm for 600 ticks.

use bevy_ecs::entity::Entity;
use marionette_core::Sim;
use marionette_core::scene::SceneId;
use marionette_core::spatial::{Quat, Transform, Vec3};
use marionette_physics::PhysicsModule;
use marionette_physics::components::{CharacterGround, CharacterInput, CharacterState};
use serde_json::{Value, json};
use std::sync::Arc;

const PLATFORM: u64 = 2;
const RIDER: u64 = 3;
const DT: f32 = 1.0 / 60.0;

fn t(p: [f32; 3]) -> Value {
    json!({ "translation": { "x": p[0], "y": p[1], "z": p[2] }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
            "scale": { "x": 1, "y": 1, "z": 1 } })
}

fn collider(shape: Value) -> Value {
    json!({ "shape": shape, "friction": 0.7, "restitution": 0, "density": 1, "sensor": false })
}

fn options(ride: bool, keep: bool) -> Value {
    json!({ "ride_platforms": ride, "keep_platform_velocity": keep, "step_height": 0.0,
            "step_min_width": 0.0, "max_climb_slope": 45.0, "min_slide_slope": 50.0, "snap_distance": 0.2 })
}

fn character(at: [f32; 3], opts: Option<Value>) -> Value {
    let mut c = json!({
        "Transform": t(at),
        "RigidBody": { "kind": "Kinematic", "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": true },
        "Collider": collider(json!({ "Capsule": { "half_height": 0.5, "radius": 0.3 } })),
        "CharacterController": { "speed": 4.0, "jump_speed": 5.0, "gravity": 9.81, "mass": 70.0,
                                 "move_x": "", "move_forward": "", "jump": "" },
        "CharacterInput": { "move_x": 0.0, "move_forward": 0.0, "jump": false }
    });
    if let Some(o) = opts {
        c["CharacterOptions"] = o;
    }
    c
}

/// A wide floor far below, a 4 x 0.5 x 4 kinematic platform at the origin and a character
/// standing on it.
fn scene(mode: &str, opts: Option<Value>) -> String {
    let (floor, platform) = if mode == "Dim2" {
        (
            json!({ "Cuboid": { "half_extents": { "x": 50, "y": 0.5, "z": 0 } } }),
            json!({ "Cuboid": { "half_extents": { "x": 2, "y": 0.25, "z": 0 } } }),
        )
    } else {
        (
            json!({ "Cuboid": { "half_extents": { "x": 50, "y": 0.5, "z": 50 } } }),
            json!({ "Cuboid": { "half_extents": { "x": 2, "y": 0.25, "z": 2 } } }),
        )
    };
    json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "mode": mode, "gravity": { "x": 0, "y": -9.81, "z": 0 } } },
        "entities": [
            { "id": 1, "name": "floor", "components": { "Transform": t([0.0, -20.0, 0.0]), "Collider": collider(floor) } },
            { "id": PLATFORM, "name": "platform", "components": {
                "Transform": t([0.0, 0.0, 0.0]),
                "RigidBody": { "kind": "Kinematic", "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": false },
                "Collider": collider(platform) } },
            { "id": RIDER, "name": "rider", "components": character([0.5, 1.07, 0.0], opts) }
        ]
    })
    .to_string()
}

fn sim(text: &str) -> Sim {
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn marionette_core::Module>]);
    Sim::with_modules(text, None, 1, modules, Default::default()).unwrap()
}

fn entity(sim: &mut Sim, id: u64) -> Entity {
    let mut q = sim.world.query::<(Entity, &SceneId)>();
    q.iter(&sim.world).find(|(_, i)| i.0 == id).unwrap().0
}

fn pose(sim: &mut Sim, id: u64) -> Transform {
    let e = entity(sim, id);
    *sim.world.get::<Transform>(e).unwrap()
}

/// Places the platform (game code, before the step) and steps.
fn step_with(sim: &mut Sim, at: [f32; 3], yaw: f32) {
    let e = entity(sim, PLATFORM);
    let (s, c) = (yaw * 0.5).sin_cos();
    let tr = Transform {
        translation: Vec3::new(at[0], at[1], at[2]),
        rotation: Quat {
            x: 0.0,
            y: s,
            z: 0.0,
            w: c,
        },
        scale: Vec3::new(1.0, 1.0, 1.0),
    };
    sim.world.entity_mut(e).insert(tr);
    sim.step();
}

/// The rider's position in the platform's frame (undoing a yaw about +Y).
fn relative(sim: &mut Sim) -> [f32; 3] {
    let p = pose(sim, PLATFORM);
    let r = pose(sim, RIDER).translation;
    let d = [
        r.x - p.translation.x,
        r.y - p.translation.y,
        r.z - p.translation.z,
    ];
    let yaw = 2.0 * p.rotation.y.atan2(p.rotation.w);
    let (s, c) = (-yaw).sin_cos();
    [c * d[0] + s * d[2], d[1], -s * d[0] + c * d[2]]
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Settles the rider on a still platform, then moves the platform by `path(tick)` for 600
/// ticks and returns the largest drift of the rider from its place on the platform.
fn ride(mode: &str, opts: Option<Value>, path: impl Fn(u32) -> ([f32; 3], f32)) -> f32 {
    let mut s = sim(&scene(mode, opts));
    for _ in 0..60 {
        step_with(&mut s, [0.0; 3], 0.0);
    }
    let rider = entity(&mut s, RIDER);
    assert!(
        s.world.get::<CharacterState>(rider).unwrap().grounded,
        "{mode}: settled on the platform"
    );
    let start = relative(&mut s);
    let mut worst = 0.0f32;
    for i in 1..=600 {
        let (at, yaw) = path(i);
        step_with(&mut s, at, yaw);
        worst = worst.max(dist(relative(&mut s), start));
    }
    worst
}

fn lift(i: u32) -> ([f32; 3], f32) {
    let k = i as f32 * DT;
    ([0.0, 2.0 * (1.0 - (k * 1.5).cos()), 0.0], 0.0)
}

fn ferry(i: u32) -> ([f32; 3], f32) {
    let k = i as f32 * DT;
    ([3.0 * (k * 0.8).sin(), 0.0, 1.5 * (k * 0.8).sin()], 0.0)
}

fn turntable(i: u32) -> ([f32; 3], f32) {
    ([0.0; 3], i as f32 * DT * 1.2)
}

/// 2 m/s sideways for 3 s, then stopped dead.
fn sudden_stop(i: u32) -> ([f32; 3], f32) {
    let k = (i.min(180)) as f32 * DT;
    ([2.0 * k, 0.0, 0.0], 0.0)
}

#[test]
fn a_rider_keeps_its_place_on_a_lift() {
    let w = ride("Dim3", Some(options(true, true)), lift);
    assert!(w < 0.01, "lift drift {w}");
}

#[test]
fn a_rider_keeps_its_place_on_a_ferry() {
    let w = ride("Dim3", Some(options(true, true)), ferry);
    assert!(w < 0.01, "ferry drift {w}");
}

#[test]
fn a_rider_turns_with_a_turntable() {
    let w = ride("Dim3", Some(options(true, true)), turntable);
    assert!(w < 0.01, "turntable drift {w}");
    // It also turned to face the same way on the platform.
    let mut s = sim(&scene("Dim3", Some(options(true, true))));
    for i in 0..120 {
        step_with(
            &mut s,
            [0.0; 3],
            if i < 60 { 0.0 } else { (i - 59) as f32 * DT * 1.2 },
        );
    }
    let p = pose(&mut s, PLATFORM).rotation;
    let r = pose(&mut s, RIDER).rotation;
    let (py, ry) = (2.0 * p.y.atan2(p.w), 2.0 * r.y.atan2(r.w));
    assert!((py - ry).abs() < 1e-3, "facing {ry} vs platform {py}");
}

#[test]
fn a_rider_stays_put_when_the_platform_stops_dead() {
    let w = ride("Dim3", Some(options(true, true)), sudden_stop);
    assert!(w < 0.01, "sudden stop drift {w}");
}

#[test]
fn without_riding_a_ferry_slides_out_from_under() {
    // Today's behaviour, kept when the component is absent or riding is off.
    let w = ride("Dim3", None, ferry);
    assert!(
        w > 0.05,
        "a character without options is not carried exactly: {w}"
    );
    let w = ride("Dim3", Some(options(false, false)), ferry);
    assert!(w > 0.05, "ride_platforms false: {w}");
}

#[test]
fn riding_works_in_2d() {
    let w = ride("Dim2", Some(options(true, true)), lift);
    assert!(w < 0.01, "2D lift drift {w}");
    let w = ride("Dim2", Some(options(true, true)), |i| {
        let (p, _) = ferry(i);
        ([p[0], p[1], 0.0], 0.0)
    });
    assert!(w < 0.01, "2D ferry drift {w}");
}

#[test]
fn ground_is_reported() {
    let mut s = sim(&scene("Dim3", Some(options(true, true))));
    for _ in 0..60 {
        step_with(&mut s, [0.0; 3], 0.0);
    }
    for i in 1..=30 {
        step_with(&mut s, [i as f32 * DT * 2.0, 0.0, 0.0], 0.0);
    }
    let rider = entity(&mut s, RIDER);
    let g = *s.world.get::<CharacterGround>(rider).unwrap();
    assert_eq!(g.entity, PLATFORM);
    assert!(
        (g.velocity.x - 2.0).abs() < 1e-3 && g.velocity.y.abs() < 1e-3,
        "{g:?}"
    );
    // No options: no ground component (scenes keep their hashes).
    let mut s = sim(&scene("Dim3", None));
    s.step();
    let rider = entity(&mut s, RIDER);
    assert!(s.world.get::<CharacterGround>(rider).is_none());
}

/// Jumps off a ferry moving +x at 2 m/s; returns how far the rider moved along x while in
/// the air and the tick it landed.
fn jump_off_ferry(keep: bool) -> (f32, u32) {
    let mut s = sim(&scene("Dim3", Some(options(true, keep))));
    for _ in 0..60 {
        step_with(&mut s, [0.0; 3], 0.0);
    }
    let rider = entity(&mut s, RIDER);
    let mut x = 0.0f32;
    let mut i = 0u32;
    let path = |i: u32| [i as f32 * DT * 2.0, 0.0, 0.0];
    // Ride for half a second, then ask for a jump.
    for _ in 0..30 {
        i += 1;
        step_with(&mut s, path(i), 0.0);
    }
    s.world.get_mut::<CharacterInput>(rider).unwrap().jump = true;
    let mut took_off = None;
    for _ in 0..240 {
        let before = pose(&mut s, RIDER).translation.x;
        i += 1;
        step_with(&mut s, path(i), 0.0);
        let st = *s.world.get::<CharacterState>(rider).unwrap();
        if took_off.is_none() && !st.grounded {
            took_off = Some(i);
            x = before;
        }
        if took_off.is_some() && st.grounded {
            let after = pose(&mut s, RIDER).translation.x;
            return (after - x, i - took_off.unwrap_or(i));
        }
    }
    panic!("never landed");
}

#[test]
fn a_jump_keeps_the_platform_velocity_only_when_asked() {
    let (with, t_with) = jump_off_ferry(true);
    let (without, t_without) = jump_off_ferry(false);
    // Jump speed 5, gravity 9.81: about 1 s in the air, so about 2 m along with the ferry.
    let air = t_with as f32 * DT;
    assert!((0.85..1.15).contains(&air), "air time {air}");
    assert!((with - 2.0 * air).abs() < 0.1, "kept: moved {with} in {air} s");
    assert!(without.abs() < 0.1, "not kept: moved {without}");
    assert_eq!(t_with, t_without, "same arc height either way");
}

/// A run of four stairs of `rise`, one every metre along -z, the character walking forward
/// for 2.5 s (10 m). Returns how far it rose.
fn stairs(rise: f32, step_height: f32) -> f32 {
    let mut entities = vec![json!({ "id": 1, "name": "floor", "components": {
        "Transform": t([0.0, -0.5, 0.0]),
        "Collider": collider(json!({ "Cuboid": { "half_extents": { "x": 5, "y": 0.5, "z": 20 } } })) } })];
    for k in 0..4u64 {
        let top = rise * (k + 1) as f32;
        entities.push(json!({ "id": 10 + k, "name": format!("step{k}"), "components": {
            // Step k rises at z = -0.5 - k and runs on to z = -20.
            "Transform": t([0.0, top * 0.5, (-0.5 - k as f32 - 20.0) * 0.5]),
            "Collider": collider(json!({ "Cuboid": { "half_extents": { "x": 2, "y": top * 0.5, "z": (20.0 - 0.5 - k as f32) * 0.5 } } })) } }));
    }
    let mut c = character(
        [0.0, 0.83, 0.0],
        Some(json!({
        "ride_platforms": true, "keep_platform_velocity": false, "step_height": step_height,
        "step_min_width": 0.2, "max_climb_slope": 45.0, "min_slide_slope": 50.0, "snap_distance": 0.2 })),
    );
    c["CharacterInput"]["move_forward"] = json!(1.0);
    entities.push(json!({ "id": RIDER, "name": "walker", "components": c }));
    let text = json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } },
        "entities": entities
    })
    .to_string();
    let mut s = sim(&text);
    s.step();
    let start = pose(&mut s, RIDER).translation.y;
    for _ in 0..150 {
        s.step();
    }
    pose(&mut s, RIDER).translation.y - start
}

#[test]
fn steps_climbs_low_steps_and_refuses_high_ones() {
    let climbed = stairs(0.25, 0.3);
    assert!((climbed - 1.0).abs() < 0.05, "0.25 m steps: rose {climbed}");
    let refused = stairs(0.4, 0.3);
    assert!(refused.abs() < 0.05, "0.4 m steps: rose {refused}");
}

#[test]
fn platform_runs_repeat_bit_for_bit() {
    let hash = || {
        let mut s = sim(&scene("Dim3", Some(options(true, true))));
        for i in 0..300 {
            let (a, _) = ferry(i);
            let (_, y) = turntable(i);
            step_with(&mut s, a, y);
        }
        s.state_hash()
    };
    assert_eq!(hash(), hash());
}

#[test]
fn a_planet_character_rides_too() {
    // A round world of radius 20 with point gravity; the platform floats above its top.
    let mut rider = character([0.5, 21.32, 0.0], Some(options(true, true)));
    rider["PlanetCharacter"] = json!({ "align_speed": 0.0, "thrust": 0.0, "climb_speed": 0.0,
                                       "thrust_action": "", "face_movement": false });
    let text = json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "mode": "Dim3", "gravity": { "x": 0, "y": 0, "z": 0 } } },
        "entities": [
            { "id": 1, "name": "planet", "components": {
                "Transform": t([0.0, 0.0, 0.0]), "Collider": collider(json!({ "Ball": { "radius": 20.0 } })),
                "GravityWell": { "surface_gravity": 9.81, "radius": 20.0, "range": 0.0 } } },
            { "id": PLATFORM, "name": "platform", "components": {
                "Transform": t([0.0, 20.25, 0.0]),
                "RigidBody": { "kind": "Kinematic", "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": false },
                "Collider": collider(json!({ "Cuboid": { "half_extents": { "x": 2, "y": 0.25, "z": 2 } } })) } },
            { "id": RIDER, "name": "rider", "components": rider }
        ]
    })
    .to_string();
    let mut s = sim(&text);
    for _ in 0..60 {
        step_with(&mut s, [0.0, 20.25, 0.0], 0.0);
    }
    let start = relative(&mut s);
    let mut worst = 0.0f32;
    for i in 1..=600 {
        let (p, _) = ferry(i);
        step_with(
            &mut s,
            [p[0] * 0.5, 20.25 + 0.5 * (1.0 - (i as f32 * DT).cos()), 0.0],
            0.0,
        );
        worst = worst.max(dist(relative(&mut s), start));
    }
    assert!(worst < 0.01, "planet rider drift {worst}");
}
