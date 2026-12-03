//! One-way platforms (package PHY-2, decision 0472): characters and dynamic bodies pass
//! through from behind, land on the front, and characters drop through on request. Each
//! case runs in 3D and 2D.

use bevy_ecs::entity::Entity;
use marionette_core::Sim;
use marionette_core::builtin::Velocity;
use marionette_core::scene::SceneId;
use marionette_core::spatial::Transform;
use marionette_physics::components::{CharacterInput, CharacterState, OneWayDrop};
use marionette_physics::{GameBody, PhysicsModule, add_body, body_state, set_body_one_way};
use serde_json::{Value, json};
use std::sync::Arc;

const PLATFORM: u64 = 2;
const HERO: u64 = 3;
/// The platform's front face (top) in both modes.
const TOP: f32 = 3.25;

fn t(p: [f32; 3]) -> Value {
    json!({ "translation": { "x": p[0], "y": p[1], "z": p[2] }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
            "scale": { "x": 1, "y": 1, "z": 1 } })
}

fn cuboid(mode: &str, x: f32, y: f32, z: f32) -> Value {
    let z = if mode == "Dim2" { 0.0 } else { z };
    json!({ "shape": { "Cuboid": { "half_extents": { "x": x, "y": y, "z": z } } },
            "friction": 0.7, "restitution": 0, "density": 1, "sensor": false })
}

fn dynamic() -> Value {
    json!({ "kind": "Dynamic", "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": false })
}

fn one_way() -> Value {
    json!({ "direction": { "x": 0, "y": 1, "z": 0 } })
}

fn hero(at: [f32; 3]) -> Value {
    json!({
        "Transform": t(at),
        "RigidBody": { "kind": "Kinematic", "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": true },
        "Collider": { "shape": { "Capsule": { "half_height": 0.5, "radius": 0.3 } },
                      "friction": 0.7, "restitution": 0, "density": 1, "sensor": false },
        "CharacterController": { "speed": 4.0, "jump_speed": 9.0, "gravity": 9.81, "mass": 70.0,
                                 "move_x": "", "move_forward": "", "jump": "" },
        "CharacterInput": { "move_x": 0.0, "move_forward": 0.0, "jump": false },
        "OneWayDrop": { "action": "", "drop": false, "dropping": false }
    })
}

/// A wide floor with its top at y 0, a 4 m one-way platform with its top at `TOP`, and
/// `more` entities after them.
fn scene(mode: &str, more: Vec<Value>) -> String {
    let mut entities = vec![
        json!({ "id": 1, "name": "floor", "components": {
            "Transform": t([0.0, -0.5, 0.0]), "Collider": cuboid(mode, 50.0, 0.5, 50.0) } }),
        json!({ "id": PLATFORM, "name": "ledge", "components": {
            "Transform": t([0.0, 3.0, 0.0]), "Collider": cuboid(mode, 2.0, 0.25, 2.0), "OneWay": one_way() } }),
    ];
    entities.extend(more);
    json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "mode": mode, "gravity": { "x": 0, "y": -9.81, "z": 0 } } },
        "entities": entities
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

fn y(sim: &mut Sim, id: u64) -> f32 {
    let e = entity(sim, id);
    sim.world.get::<Transform>(e).unwrap().translation.y
}

fn grounded(sim: &mut Sim) -> bool {
    let e = entity(sim, HERO);
    sim.world.get::<CharacterState>(e).unwrap().grounded
}

fn dropping(sim: &mut Sim) -> bool {
    let e = entity(sim, HERO);
    sim.world.get::<OneWayDrop>(e).unwrap().dropping
}

/// The capsule's half height plus radius: its centre stands this far above what it is on.
const FEET: f32 = 0.8;

fn jump_up_stand_and_drop(mode: &str) {
    let mut s = sim(&scene(
        mode,
        vec![json!({ "id": HERO, "components": hero([0.5, 0.82, 0.0]) })],
    ));
    s.run(30);
    assert!(grounded(&mut s), "{mode}: stands on the floor");
    let floor_y = y(&mut s, HERO);
    assert!((floor_y - FEET).abs() < 0.05, "{mode}: on the floor at {floor_y}");

    // Jump straight up under the platform: through it, then onto it.
    let e = entity(&mut s, HERO);
    s.world.get_mut::<CharacterInput>(e).unwrap().jump = true;
    let mut inside = false;
    for _ in 0..150 {
        s.step();
        let c = y(&mut s, HERO);
        inside |= (c - TOP).abs() < 0.3;
    }
    assert!(inside, "{mode}: passed through the platform");
    assert!(grounded(&mut s), "{mode}: landed");
    let top_y = y(&mut s, HERO);
    assert!(
        (top_y - (TOP + FEET)).abs() < 0.05,
        "{mode}: stands on the platform at {top_y}"
    );

    // Standing still on it for a while: it holds.
    s.run(120);
    assert!((y(&mut s, HERO) - top_y).abs() < 1e-3, "{mode}: stays on top");

    // Drop through.
    s.world.get_mut::<OneWayDrop>(e).unwrap().drop = true;
    s.step();
    assert!(dropping(&mut s), "{mode}: drop started");
    assert!(
        !s.world.get::<OneWayDrop>(e).unwrap().drop,
        "{mode}: request consumed"
    );
    s.run(120);
    assert!(grounded(&mut s), "{mode}: back on the floor");
    assert!(!dropping(&mut s), "{mode}: drop over");
    assert!(
        (y(&mut s, HERO) - floor_y).abs() < 0.05,
        "{mode}: at floor height"
    );

    // A drop asked on the plain floor does nothing (and is consumed).
    s.world.get_mut::<OneWayDrop>(e).unwrap().drop = true;
    s.step();
    assert!(!dropping(&mut s), "{mode}: no drop from solid ground");
    assert!(grounded(&mut s), "{mode}: still standing");
}

#[test]
fn a_character_jumps_up_through_stands_and_drops_in_3d() {
    jump_up_stand_and_drop("Dim3");
}

#[test]
fn a_character_jumps_up_through_stands_and_drops_in_2d() {
    jump_up_stand_and_drop("Dim2");
}

/// Without `OneWay` the same jump hits its head: the platform is what changed.
#[test]
fn a_solid_platform_stops_the_same_jump() {
    let text = scene(
        "Dim3",
        vec![json!({ "id": HERO, "components": hero([0.5, 0.82, 0.0]) })],
    )
    .replace(r#","OneWay":{"direction":{"x":0,"y":1,"z":0}}"#, "");
    assert!(!text.contains("OneWay\":{\"direction"), "platform made solid");
    let mut s = sim(&text);
    s.run(30);
    let e = entity(&mut s, HERO);
    s.world.get_mut::<CharacterInput>(e).unwrap().jump = true;
    let mut highest = 0.0f32;
    for _ in 0..150 {
        s.step();
        highest = highest.max(y(&mut s, HERO));
    }
    assert!(
        highest < 2.75 - FEET + 0.05,
        "head stopped under the platform, rose to {highest}"
    );
}

fn box_at(id: u64, mode: &str, at: [f32; 3], vy: f32) -> Value {
    json!({ "id": id, "components": {
        "Transform": t(at), "RigidBody": dynamic(), "Collider": cuboid(mode, 0.25, 0.25, 0.25),
        "Velocity": { "x": 0, "y": vy, "z": 0 } } })
}

fn boxes_rest_on_top(mode: &str) {
    // One falls on it from above; one is thrown up from below, passes and lands on it.
    let mut s = sim(&scene(
        mode,
        vec![
            box_at(10, mode, [-1.0, 6.0, 0.0], 0.0),
            box_at(11, mode, [1.0, 1.0, 0.0], 10.0),
        ],
    ));
    let mut above = false;
    for _ in 0..300 {
        s.step();
        above |= y(&mut s, 11) > TOP + 1.0;
    }
    assert!(above, "{mode}: thrown box rose past the platform");
    for id in [10, 11] {
        let at = y(&mut s, id);
        assert!(
            (at - (TOP + 0.25)).abs() < 0.03,
            "{mode}: box {id} rests on top at {at}"
        );
        let e = entity(&mut s, id);
        let v = s.world.get::<Velocity>(e).unwrap();
        assert!(v.y.abs() < 0.05, "{mode}: box {id} at rest, vy {}", v.y);
    }
}

#[test]
fn dynamic_boxes_pass_up_through_and_rest_on_top_in_3d() {
    boxes_rest_on_top("Dim3");
}

#[test]
fn dynamic_boxes_pass_up_through_and_rest_on_top_in_2d() {
    boxes_rest_on_top("Dim2");
}

/// Game bodies (what tile maps build) become one-way through `set_body_one_way`.
#[test]
fn a_game_body_made_one_way_lets_a_box_up_through() {
    for mode in ["Dim3", "Dim2"] {
        let text = scene(mode, vec![box_at(11, mode, [6.0, 1.0, 0.0], 10.0)]);
        let mut s = sim(&text);
        let shelf = GameBody {
            kind: marionette_physics::components::BodyKind::Fixed,
            shape: marionette_physics::components::ColliderShape::Cuboid {
                half_extents: marionette_core::spatial::Vec3::new(
                    1.0,
                    0.25,
                    if mode == "Dim2" { 0.0 } else { 1.0 },
                ),
            },
            position: [6.0, 3.0, 0.0],
            ..GameBody::default()
        };
        add_body(&mut s.world, 7, &shelf).unwrap();
        assert!(set_body_one_way(&mut s.world, 7, Some([0.0, 1.0, 0.0])));
        assert!(!set_body_one_way(&mut s.world, 8, None), "no such body");
        s.run(300);
        let at = y(&mut s, 11);
        assert!(
            (at - (TOP + 0.25)).abs() < 0.03,
            "{mode}: box rests on the game body at {at}"
        );
        assert!(body_state(&s.world, 7).is_some());
    }
}

/// 100 bodies (boxes, balls and characters) thrown through five one-way shelves over 10,000
/// ticks: two runs end with the same hash, and a snapshot taken half way continues the same.
fn many(mode: &str) -> String {
    let mut more = Vec::new();
    for k in 0..5u64 {
        let x = k as f32 * 5.0 - 10.0;
        more.push(json!({ "id": 20 + k, "components": {
            "Transform": t([x, 2.0 + k as f32, 0.0]), "Collider": cuboid(mode, 2.0, 0.2, 3.0), "OneWay": one_way() } }));
    }
    for i in 0..100u64 {
        let x = (i % 25) as f32 - 12.0;
        let z = if mode == "Dim2" {
            0.0
        } else {
            (i / 25) as f32 - 1.5
        };
        let id = 100 + i;
        let c = match i % 10 {
            0 => {
                let mut h = hero([x, 0.82, z]);
                h["CharacterInput"]["move_x"] = json!(if i % 20 == 0 { 0.5 } else { -0.5 });
                h
            }
            n => {
                let shape = if n % 2 == 0 {
                    json!({ "Ball": { "radius": 0.2 } })
                } else {
                    json!({ "Cuboid": { "half_extents": { "x": 0.2, "y": 0.2, "z": if mode == "Dim2" { 0.0 } else { 0.2 } } } })
                };
                json!({ "Transform": t([x, 0.3 + (i / 25) as f32 * 0.5, z]), "RigidBody": dynamic(),
                        "Collider": { "shape": shape, "friction": 0.5, "restitution": 0.3, "density": 1, "sensor": false },
                        "Velocity": { "x": (i % 7) as f32 - 3.0, "y": 6.0 + (i % 5) as f32 * 2.0, "z": 0 } })
            }
        };
        more.push(json!({ "id": id, "components": c }));
    }
    // Walls keep everything near the shelves.
    for (id, x) in [(90u64, -16.0f32), (91, 16.0)] {
        more.push(json!({ "id": id, "components": {
            "Transform": t([x, 10.0, 0.0]), "Collider": cuboid(mode, 0.5, 10.0, 50.0) } }));
    }
    scene(mode, more)
}

/// Every 97 ticks each character jumps; every 151 it asks to drop.
fn drive(s: &mut Sim, tick: u32) {
    for i in (0..100u64).step_by(10) {
        let e = entity(s, 100 + i);
        if tick % 97 == (i as u32) % 97 {
            s.world.get_mut::<CharacterInput>(e).unwrap().jump = true;
        }
        if tick % 151 == (i as u32) % 151 {
            s.world.get_mut::<OneWayDrop>(e).unwrap().drop = true;
        }
    }
}

fn soak(mode: &str) {
    let text = many(mode);
    let run = |from: Option<&marionette_core::SimSnapshot>, start: u32, end: u32| {
        let mut s = sim(&text);
        if let Some(snap) = from {
            s.restore(snap).unwrap();
        }
        let mut half = None;
        for tick in start..end {
            if tick == 5_000 {
                half = Some(s.save_state());
            }
            drive(&mut s, tick);
            s.step();
        }
        // Bodies resting up on the shelves (their tops are 2.2 to 6.2 m up).
        let mut up = 0;
        for i in 0..100u64 {
            let h = y(&mut s, 100 + i);
            up += usize::from(h > 2.2 && h < 7.5);
        }
        (s.state_hash(), half, up)
    };
    let (a, half, up) = run(None, 0, 10_000);
    assert!(up >= 10, "{mode}: only {up} bodies ended up on the shelves");
    let (b, ..) = run(None, 0, 10_000);
    assert_eq!(a, b, "{mode}: two runs agree");
    let half = half.unwrap();
    let (c, ..) = run(Some(&half), 5_000, 10_000);
    assert_eq!(a, c, "{mode}: restored half way, the same end");
}

#[test]
fn a_hundred_bodies_through_one_way_shelves_are_deterministic_in_3d() {
    soak("Dim3");
}

#[test]
fn a_hundred_bodies_through_one_way_shelves_are_deterministic_in_2d() {
    soak("Dim2");
}
