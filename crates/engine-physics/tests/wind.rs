//! Wind, wind zones and blasts on bodies (PHY-7, decision 0479): a light box moves faster than
//! a heavy one by the ratio its area and mass predict, a zone changes the wind in its box, a
//! blast pushes ten boxes the same way in two runs, and no wind leaves bodies alone.

use engine_core::builtin::Velocity;
use engine_core::scene::SceneId;
use engine_core::wind::{Blast, BlastFalloff, Blasts};
use engine_core::{Module, Sim};
use engine_physics::PhysicsModule;
use serde_json::{Value, json};
use std::sync::Arc;

fn vec3(x: f32, y: f32, z: f32) -> Value {
    json!({ "x": x, "y": y, "z": z })
}

/// A dynamic box with `half` sides and `density`, in zero gravity.
fn crate_at(id: u64, p: [f32; 3], half: [f32; 3], density: f32) -> Value {
    json!({ "id": id, "components": {
        "Transform": { "translation": vec3(p[0], p[1], p[2]),
            "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": vec3(1.0, 1.0, 1.0) },
        "Velocity": vec3(0.0, 0.0, 0.0),
        "RigidBody": { "kind": "Dynamic", "linear_damping": 0, "angular_damping": 0,
            "gravity_scale": 0, "lock_rotations": true },
        "Collider": { "shape": { "Cuboid": { "half_extents": vec3(half[0], half[1], half[2]) } },
            "friction": 0.5, "restitution": 0, "density": density, "sensor": false } } })
}

fn zone(id: u64, p: [f32; 3], half: [f32; 3], v: [f32; 3], replace: bool) -> Value {
    json!({ "id": id, "components": {
        "Transform": { "translation": vec3(p[0], p[1], p[2]),
            "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": vec3(1.0, 1.0, 1.0) },
        "WindZone": { "half_extents": vec3(half[0], half[1], half[2]), "velocity": vec3(v[0], v[1], v[2]),
            "replace": replace } } })
}

fn sim(wind: Option<Value>, entities: Vec<Value>) -> Sim {
    let mut resources = json!({ "PhysicsSettings": { "mode": "Dim3", "gravity": vec3(0.0, 0.0, 0.0) } });
    if let Some(w) = wind {
        resources["Wind"] = w;
    }
    let text = json!({ "format": "marionette.scene", "version": 1,
        "resources": resources, "entities": entities })
    .to_string();
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn Module>]);
    Sim::with_modules(&text, None, 0, modules, Default::default()).expect("scene loads")
}

fn speed(sim: &mut Sim, id: u64) -> [f32; 3] {
    let mut q = sim.world.query::<(&SceneId, &Velocity)>();
    let v = q.iter(&sim.world).find(|(i, _)| i.0 == id).expect("entity").1;
    [v.x, v.y, v.z]
}

fn steady(strength: f32) -> Value {
    json!({ "direction": vec3(1.0, 0.0, 0.0), "strength": strength, "gustiness": 0.0 })
}

#[test]
fn wind_moves_light_and_broad_bodies_by_area_over_mass() {
    // Cube 1 m, 200 kg; the same cube at 800 kg; a 1 x 2 x 1 box of the 200 kg density (400 kg,
    // twice the area facing the wind: it accelerates like the 200 kg cube).
    let mut s = sim(
        Some(steady(10.0)),
        vec![
            crate_at(2, [0.0, 0.0, 0.0], [0.5, 0.5, 0.5], 200.0),
            crate_at(3, [0.0, 5.0, 0.0], [0.5, 0.5, 0.5], 800.0),
            crate_at(4, [0.0, 10.0, 0.0], [0.5, 1.0, 0.5], 200.0),
        ],
    );
    s.run(60);
    let (light, heavy, tall) = (speed(&mut s, 2)[0], speed(&mut s, 3)[0], speed(&mut s, 4)[0]);
    assert!(light > 0.0 && heavy > 0.0);
    // Mass ratio 4, same area: 4 times the speed (the wind is far above these speeds).
    let r = light / heavy;
    assert!(
        (r - 4.0).abs() / 4.0 < 0.05,
        "light/heavy speed ratio {r}, wanted 4 within 5%"
    );
    // Twice the area and twice the mass: the same speed.
    let t = tall / light;
    assert!(
        (t - 1.0).abs() < 0.05,
        "tall/light speed ratio {t}, wanted 1 within 5%"
    );
    // Straight along the wind: no sideways drift.
    assert!(speed(&mut s, 2)[1].abs() < 1e-4 && speed(&mut s, 2)[2].abs() < 1e-4);
}

#[test]
fn a_body_in_a_steady_wind_ends_near_the_wind_speed() {
    let mut s = sim(
        Some(steady(8.0)),
        vec![crate_at(2, [0.0; 3], [0.5, 0.5, 0.5], 2.0)],
    );
    s.run(1200);
    let v = speed(&mut s, 2)[0];
    assert!((v - 8.0).abs() < 0.3, "speed {v} after 20 s in an 8 m/s wind");
}

#[test]
fn still_air_leaves_bodies_alone() {
    let mut s = sim(None, vec![crate_at(2, [0.0; 3], [0.5, 0.5, 0.5], 10.0)]);
    s.run(120);
    assert_eq!(speed(&mut s, 2), [0.0, 0.0, 0.0]);
}

#[test]
fn a_zone_adds_to_or_replaces_the_wind_inside_its_box_only() {
    let mut s = sim(
        Some(steady(4.0)),
        vec![
            // Inside an adding zone (+6 along z), inside a replacing one (-5 along x), outside both.
            crate_at(2, [0.0, 0.0, 0.0], [0.5, 0.5, 0.5], 200.0),
            crate_at(3, [0.0, 20.0, 0.0], [0.5, 0.5, 0.5], 200.0),
            crate_at(4, [0.0, 40.0, 0.0], [0.5, 0.5, 0.5], 200.0),
            zone(10, [0.0, 0.0, 0.0], [3.0, 3.0, 3.0], [0.0, 0.0, 6.0], false),
            zone(11, [0.0, 20.0, 0.0], [3.0, 3.0, 3.0], [-5.0, 0.0, 0.0], true),
        ],
    );
    s.run(30);
    let (a, b, c) = (speed(&mut s, 2), speed(&mut s, 3), speed(&mut s, 4));
    assert!(
        a[0] > 0.0 && a[2] > 0.0,
        "adding zone pushes along x and z: {a:?}"
    );
    assert!(
        b[0] < 0.0 && b[2].abs() < 1e-5,
        "replacing zone pushes against x: {b:?}"
    );
    assert!(
        c[0] > 0.0 && c[2].abs() < 1e-5,
        "outside, the scene's wind alone: {c:?}"
    );
}

fn ten_boxes() -> Vec<Value> {
    (0..10)
        .map(|i| {
            crate_at(
                2 + i,
                [i as f32 * 1.5 - 6.0, 0.5 * (i % 3) as f32, 0.3 * i as f32],
                [0.4, 0.4, 0.4],
                50.0,
            )
        })
        .collect()
}

fn blasted() -> Vec<[f32; 3]> {
    let mut s = sim(None, ten_boxes());
    s.world.insert_resource(Blasts {
        list: vec![
            Blast {
                at: engine_core::spatial::Vec3::new(0.0, -1.0, 0.0),
                radius: 12.0,
                impulse: 400.0,
                falloff: BlastFalloff::Linear,
                lift: 0.3,
            },
            Blast {
                at: engine_core::spatial::Vec3::new(3.0, 0.0, 0.0),
                radius: 4.0,
                impulse: 200.0,
                falloff: BlastFalloff::Sharp,
                lift: 0.0,
            },
        ],
    });
    s.run(30);
    (2..12).map(|id| speed(&mut s, id)).collect()
}

#[test]
fn a_blast_moves_ten_boxes_the_same_way_in_two_runs() {
    let (a, b) = (blasted(), blasted());
    assert_eq!(a, b, "two runs differ");
    assert!(
        a.iter().filter(|v| v.iter().any(|c| c.abs() > 0.01)).count() >= 9,
        "most boxes were hit: {a:?}"
    );
    // Linear fall-off from the first blast: a box nearer its centre goes faster than one near
    // the edge (box 0 is 6 m out along -x, the others further along +x until the centre).
    let speed_of = |v: &[f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    assert!(
        speed_of(&a[4]) > speed_of(&a[0]),
        "nearer the centre, a harder push"
    );
    // The waiting list is spent by the step.
    let mut s = sim(None, ten_boxes());
    s.world.insert_resource(Blasts::default());
    s.run(2);
    assert!(s.world.resource::<Blasts>().list.is_empty());
}

#[test]
fn a_blast_outside_its_radius_does_nothing() {
    let mut s = sim(None, vec![crate_at(2, [10.0, 0.0, 0.0], [0.5; 3], 50.0)]);
    s.world.insert_resource(Blasts {
        list: vec![Blast {
            at: engine_core::spatial::Vec3::new(0.0, 0.0, 0.0),
            radius: 5.0,
            impulse: 1000.0,
            falloff: BlastFalloff::Flat,
            lift: 0.0,
        }],
    });
    s.run(10);
    assert_eq!(speed(&mut s, 2), [0.0, 0.0, 0.0]);
}
