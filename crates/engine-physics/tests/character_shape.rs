//! A character's shape follows its `Collider` (decision 0358, PHY-17): a changed shape is
//! taken in the same tick, in place, with the feet kept where they were; a shape that would
//! overlap the world is refused with `character_shape_refused` and the component set back.
//! Runs repeat bit for bit, also across a save made while crouched. 3D and 2D.

use engine_core::Sim;
use engine_core::module::RayFilter;
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use engine_physics::components::{CharacterInput, Collider, ColliderShape};
use engine_physics::{PhysicsModule, SHAPE_REFUSED};
use serde_json::{Value, json};
use std::sync::Arc;

/// Standing: 1.8 m (half height 0.6, radius 0.3). Crouched: 1.1 m.
const STAND: f32 = 0.6;
const CROUCH: f32 = 0.25;
const R: f32 = 0.3;
/// The character, the ground and a ceiling 1.3 m over the ground, from z = -1 to 1 (3D) or
/// x = 4 to 6 (2D).
const ME: u64 = 3;
const CEILING: u64 = 2;

fn t(p: [f32; 3]) -> Value {
    json!({ "translation": { "x": p[0], "y": p[1], "z": p[2] }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
            "scale": { "x": 1, "y": 1, "z": 1 } })
}

fn capsule(half_height: f32) -> Value {
    json!({ "shape": { "Capsule": { "half_height": half_height, "radius": R } },
            "friction": 0.7, "restitution": 0, "density": 1, "sensor": false })
}

fn slab(half: [f32; 3]) -> Value {
    json!({ "shape": { "Cuboid": { "half_extents": { "x": half[0], "y": half[1], "z": half[2] } } },
            "friction": 0.7, "restitution": 0, "density": 1, "sensor": false })
}

/// `two_d`: Rapier 2D in the XY plane. `at`: where the character starts, `half`: its half
/// height there (it starts standing on the ground).
fn scene(two_d: bool, at: [f32; 2], half: f32) -> String {
    let (ceiling_at, ceiling_half) = if two_d {
        ([5.0, 1.55, 0.0], [1.0, 0.25, 1.0])
    } else {
        ([0.0, 1.55, 0.0], [3.0, 0.25, 1.0])
    };
    let feet = 0.02;
    let me = if two_d {
        [at[0], feet + half + R, 0.0]
    } else {
        [at[0], feet + half + R, at[1]]
    };
    json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "mode": if two_d { "Dim2" } else { "Dim3" },
                                            "gravity": { "x": 0, "y": -9.81, "z": 0 } } },
        "entities": [
            { "id": 1, "name": "ground", "components": {
                "Transform": t([0.0, -0.5, 0.0]), "Collider": slab([30.0, 0.5, 30.0]) } },
            { "id": CEILING, "name": "ceiling", "components": {
                "Transform": t(ceiling_at), "Collider": slab(ceiling_half) } },
            { "id": ME, "name": "me", "components": {
                "Transform": t(me),
                "RigidBody": { "kind": "Kinematic", "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": true },
                "Collider": capsule(half),
                "CharacterController": { "speed": 2.0, "jump_speed": 5.0, "gravity": 9.81, "mass": 70.0,
                                         "move_x": "", "move_forward": "", "jump": "" },
                "CharacterInput": { "move_x": 0.0, "move_forward": 0.0, "jump": false } } }
        ]
    })
    .to_string()
}

fn sim(text: &str) -> Sim {
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn engine_core::Module>]);
    Sim::with_modules(text, None, 1, modules, Default::default()).unwrap()
}

fn me(s: &mut Sim) -> bevy_ecs::entity::Entity {
    let mut q = s.world.query::<(bevy_ecs::entity::Entity, &SceneId)>();
    q.iter(&s.world).find(|(_, i)| i.0 == ME).unwrap().0
}

fn y(s: &mut Sim) -> f32 {
    let e = me(s);
    s.world.get::<Transform>(e).unwrap().translation.y
}

fn half(s: &mut Sim) -> f32 {
    let e = me(s);
    match s.world.get::<Collider>(e).unwrap().shape {
        ColliderShape::Capsule { half_height, .. } => half_height,
        _ => panic!("not a capsule"),
    }
}

fn set_half(s: &mut Sim, h: f32) {
    let e = me(s);
    s.world.get_mut::<Collider>(e).unwrap().shape = ColliderShape::Capsule {
        half_height: h,
        radius: R,
    };
}

fn walk(s: &mut Sim, x: f32, forward: f32) {
    let e = me(s);
    let mut i = s.world.get_mut::<CharacterInput>(e).unwrap();
    i.move_x = x;
    i.move_forward = forward;
}

/// The lowest point of the character.
fn feet(s: &mut Sim) -> f32 {
    y(s) - half(s) - R
}

/// A ray across the character's place at `height` over the ground: does it hit the character?
fn ray_hits(s: &mut Sim, two_d: bool, height: f32) -> bool {
    let e = me(s);
    let p = s.world.get::<Transform>(e).unwrap().translation;
    let (origin, dir) = if two_d {
        ([p.x - 3.0, height, 0.0], [1.0, 0.0, 0.0])
    } else {
        ([p.x - 3.0, height, p.z], [1.0, 0.0, 0.0])
    };
    engine_physics::raycast(&s.world, origin, dir, 6.0, RayFilter::default()).is_some_and(|h| h.entity == ME)
}

fn refused(s: &Sim, tick: u64) -> Vec<Option<u64>> {
    s.events()
        .of_tick(tick)
        .filter(|e| e.kind == SHAPE_REFUSED && e.entity == Some(ME))
        .map(|e| e.other)
        .collect()
}

/// Out in the open (3D: x = -6; 2D: x = -6): crouch, the ray at head height misses; stand, it
/// hits; the feet stay at the ground the whole time.
fn crouch_and_stand(two_d: bool) {
    let mut s = sim(&scene(two_d, [-6.0, 0.0], STAND));
    s.run(30);
    let ground = feet(&mut s);
    assert!(ground.abs() < 0.05, "standing on the ground: {ground}");
    assert!(
        ray_hits(&mut s, two_d, 1.5),
        "a ray at head height hits a standing character"
    );
    let before = y(&mut s);
    set_half(&mut s, CROUCH);
    s.step();
    assert_eq!(half(&mut s), CROUCH, "shrinking always works");
    // The controller keeps a gap of 1 % of the height under the feet, so the smaller body
    // settles a few millimetres lower in the same step.
    assert!(
        (y(&mut s) - (before - (STAND - CROUCH))).abs() < 0.01,
        "the body went down by the change, in the same tick: {} from {before}",
        y(&mut s)
    );
    assert!((feet(&mut s) - ground).abs() < 0.01, "the feet stay");
    assert!(
        !ray_hits(&mut s, two_d, 1.5),
        "a ray at head height misses a crouched character"
    );
    assert!(ray_hits(&mut s, two_d, 0.8), "and still hits its body");
    s.run(30);
    assert!(feet(&mut s).abs() < 0.02, "crouched, it rests on the ground");
    let ground = feet(&mut s);
    set_half(&mut s, STAND);
    s.step();
    assert_eq!(half(&mut s), STAND, "nothing over the head: it stands");
    assert!((feet(&mut s) - ground).abs() < 0.01, "the feet stay");
    assert!(ray_hits(&mut s, two_d, 1.5), "standing again, the ray hits");
    assert!(refused(&s, s.tick() - 1).is_empty());
}

#[test]
fn a_character_crouches_and_stands_in_3d() {
    crouch_and_stand(false);
}

#[test]
fn a_character_crouches_and_stands_in_2d() {
    crouch_and_stand(true);
}

/// Under the ceiling (1.3 m clear) crouched: standing up is refused every tick it is asked,
/// with the event naming the ceiling, the component set back and the body unchanged; walked
/// out from under it, the same ask stands it up.
fn refused_under_a_ceiling(two_d: bool) {
    let start = if two_d { [5.0, 0.0] } else { [0.0, 0.0] };
    let mut s = sim(&scene(two_d, start, CROUCH));
    s.run(60);
    let (y0, ground) = (y(&mut s), feet(&mut s));
    for _ in 0..10 {
        set_half(&mut s, STAND);
        s.step();
        assert_eq!(half(&mut s), CROUCH, "refused: the component is set back");
        assert!((y(&mut s) - y0).abs() < 1e-4, "the body did not move");
        assert_eq!(
            refused(&s, s.tick() - 1),
            vec![Some(CEILING)],
            "the event names the ceiling"
        );
    }
    // Walk out: 3D forward (-Z) past z = -1, 2D right past x = 6.
    if two_d {
        walk(&mut s, 1.0, 0.0);
    } else {
        walk(&mut s, 0.0, 1.0);
    }
    let mut stood = None;
    for i in 0..120 {
        set_half(&mut s, STAND);
        s.step();
        if half(&mut s) == STAND {
            stood = Some(i);
            break;
        }
    }
    let i = stood.expect("stands once out from under the ceiling");
    assert!(i > 10, "not before it is out: tick {i}");
    assert!((feet(&mut s) - ground).abs() < 0.01, "the feet stay");
    let e = me(&mut s);
    let p = s.world.get::<Transform>(e).unwrap().translation;
    let out = if two_d { p.x - R > 6.0 } else { p.z + R < -1.0 };
    assert!(out, "it stood only clear of the ceiling: {p:?}");
}

#[test]
fn standing_up_under_a_low_ceiling_is_refused_in_3d() {
    refused_under_a_ceiling(false);
}

#[test]
fn standing_up_under_a_low_ceiling_is_refused_in_2d() {
    refused_under_a_ceiling(true);
}

/// Crouch at tick 30, walk, stand at tick 90 (in the open), walk on to tick 150.
fn script(s: &mut Sim, from: u64, to: u64) {
    for tick in from..to {
        match tick {
            30 => set_half(s, CROUCH),
            40 => walk(s, 0.5, 0.5),
            90 => set_half(s, STAND),
            _ => {}
        }
        s.step();
    }
}

fn repeats(two_d: bool) {
    let run = || {
        let mut s = sim(&scene(two_d, [-6.0, 4.0], STAND));
        script(&mut s, 0, 150);
        (s.state_hash(), half(&mut s))
    };
    let (a, h) = run();
    assert_eq!(h, STAND);
    assert_eq!(a, run().0, "two runs give the same hash");
    // A save made while crouched (tick 60), restored into a fresh simulation, goes on to the
    // same end.
    let mut s = sim(&scene(two_d, [-6.0, 4.0], STAND));
    script(&mut s, 0, 60);
    assert_eq!(half(&mut s), CROUCH);
    let snap = s.save_state();
    let mut r = sim(&scene(two_d, [-6.0, 4.0], STAND));
    r.restore(&snap).unwrap();
    script(&mut r, 60, 150);
    assert_eq!(half(&mut r), STAND, "stood up after the restore");
    assert_eq!(
        r.state_hash(),
        a,
        "the same hash after a save made while crouched"
    );
}

#[test]
fn crouch_and_stand_repeat_bit_for_bit_in_3d() {
    repeats(false);
}

#[test]
fn crouch_and_stand_repeat_bit_for_bit_in_2d() {
    repeats(true);
}

/// A shape that cannot be built (a cylinder in 2D) is set back with a `physics_error`.
#[test]
fn a_shape_that_cannot_be_built_is_set_back() {
    let mut s = sim(&scene(true, [-6.0, 0.0], STAND));
    s.run(5);
    let e = me(&mut s);
    s.world.get_mut::<Collider>(e).unwrap().shape = ColliderShape::Cylinder {
        half_height: 0.9,
        radius: R,
    };
    s.step();
    assert_eq!(half(&mut s), STAND);
    let tick = s.tick() - 1;
    assert!(
        s.events()
            .of_tick(tick)
            .any(|e| e.kind == "physics_error" && e.entity == Some(ME))
    );
}

/// On terrain (a flat `HeightField` 1 m up) a character crouches and stands like on a slab:
/// the ground under its feet does not refuse the taller shape.
#[test]
fn a_character_stands_up_on_a_height_field() {
    let rgba = [128u8, 128, 128, 255].repeat(25);
    let img = engine_assets::Image {
        width: 5,
        height: 5,
        rgba,
        srgb: false,
    };
    engine_assets::generated::put("phy17-flat", Arc::new(img));
    let field = json!({ "shape": { "HeightField": { "heights": "generated:phy17-flat",
                            "size": { "x": 20.0, "y": 2.0, "z": 20.0 } } },
                        "friction": 0.7, "restitution": 0, "density": 1, "sensor": false });
    let mut v: Value = serde_json::from_str(&scene(false, [1.0, 1.0], STAND)).unwrap();
    let list = v["entities"].as_array_mut().unwrap();
    list.retain(|e| e["id"] == ME);
    list.push(json!({ "id": 1, "name": "terrain", "components": {
        "Transform": t([0.0, 0.0, 0.0]), "Collider": field } }));
    list[0]["components"]["Transform"]["translation"]["y"] = json!(1.1 + STAND + R);
    let mut s = sim(&v.to_string());
    s.run(40);
    let ground = feet(&mut s);
    assert!((ground - 1.0).abs() < 0.1, "standing on the terrain: {ground}");
    set_half(&mut s, CROUCH);
    s.run(30);
    assert_eq!(half(&mut s), CROUCH);
    let ground = feet(&mut s);
    set_half(&mut s, STAND);
    s.step();
    assert_eq!(half(&mut s), STAND, "the terrain under the feet does not refuse");
    assert!((feet(&mut s) - ground).abs() < 0.01, "the feet stay");
    assert!(refused(&s, s.tick() - 1).is_empty());
}
