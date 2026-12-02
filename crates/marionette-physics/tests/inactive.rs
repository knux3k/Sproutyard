//! Decision 0342: an off entity has no body or collider; it comes back where it was, at rest.

use marionette_core::active::Inactive;
use marionette_core::builtin::Velocity;
use marionette_core::module::{RayCaster, RayFilter};
use marionette_core::scene::SceneId;
use marionette_core::spatial::Transform;
use marionette_core::{Module, Sim};
use marionette_physics::PhysicsModule;
use serde_json::{Value, json};
use std::sync::Arc;

fn place(x: f32, y: f32) -> Value {
    json!({ "translation": { "x": x, "y": y, "z": 0 }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
            "scale": { "x": 1, "y": 1, "z": 1 } })
}

fn ball() -> Value {
    json!({ "shape": { "Ball": { "radius": 0.5 } }, "friction": 0.5, "restitution": 0, "density": 1, "sensor": false })
}

/// A falling ball (2), a fixed ball (3) and a parent (4) of a collider (5).
fn load() -> Sim {
    let text = json!({
        "format": "marionette.scene",
        "version": 1,
        "resources": { "PhysicsSettings": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } },
        "entities": [
            { "id": 2, "components": { "Transform": place(0.0, 50.0), "Collider": ball(), "Velocity": { "x": 0, "y": 0, "z": 0 },
                "RigidBody": { "kind": "Dynamic", "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": false } } },
            { "id": 3, "components": { "Transform": place(5.0, 0.0), "Collider": ball() } },
            { "id": 4, "components": { "Transform": place(10.0, 0.0) } },
            { "id": 5, "components": { "ChildOf": { "parent": 4, "translation": { "x": 0, "y": 0, "z": 0 },
                "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } }, "Collider": ball() } },
        ]
    })
    .to_string();
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn Module>]);
    Sim::with_modules(&text, None, 0, modules, Default::default()).unwrap()
}

fn entity(sim: &mut Sim, id: u64) -> bevy_ecs::entity::Entity {
    let mut q = sim.world.query::<(bevy_ecs::entity::Entity, &SceneId)>();
    q.iter(&sim.world).find(|(_, s)| s.0 == id).unwrap().0
}

fn switch(sim: &mut Sim, id: u64, on: bool) {
    let e = entity(sim, id);
    if on {
        sim.world.entity_mut(e).remove::<Inactive>();
    } else {
        sim.world.entity_mut(e).insert(Inactive);
    }
}

fn hit(sim: &Sim, x: f32) -> Option<u64> {
    let cast = sim.world.resource::<RayCaster>().0;
    cast(
        &sim.world,
        [x, 5.0, 0.0],
        [0.0, -1.0, 0.0],
        10.0,
        RayFilter::default(),
    )
    .map(|h| h.entity)
}

#[test]
fn an_off_body_stops_and_comes_back_at_rest() {
    let mut sim = load();
    sim.run(30);
    let e = entity(&mut sim, 2);
    assert!(sim.world.get::<Velocity>(e).unwrap().y < -4.0);
    switch(&mut sim, 2, false);
    sim.run(1);
    let at = *sim.world.get::<Transform>(e).unwrap();
    assert_eq!(*sim.world.get::<Velocity>(e).unwrap(), Velocity::default());
    sim.run(60);
    assert_eq!(
        *sim.world.get::<Transform>(e).unwrap(),
        at,
        "an off body does not move"
    );
    switch(&mut sim, 2, true);
    sim.run(1);
    let v = sim.world.get::<Velocity>(e).unwrap().y;
    assert!(v < 0.0 && v > -0.5, "it starts falling again from rest, got {v}");
    let y = sim.world.get::<Transform>(e).unwrap().translation.y;
    assert!((y - at.translation.y).abs() < 0.05);
}

#[test]
fn an_off_collider_is_not_hit_and_a_parent_takes_its_children_along() {
    let mut sim = load();
    sim.run(1);
    assert_eq!(hit(&sim, 5.0), Some(3));
    assert_eq!(hit(&sim, 10.0), Some(5));
    switch(&mut sim, 3, false);
    switch(&mut sim, 4, false);
    sim.run(1);
    assert_eq!(hit(&sim, 5.0), None);
    assert_eq!(hit(&sim, 10.0), None, "the child of an off parent is off");
    switch(&mut sim, 3, true);
    switch(&mut sim, 4, true);
    sim.run(1);
    assert_eq!(hit(&sim, 5.0), Some(3));
    assert_eq!(hit(&sim, 10.0), Some(5));
}

#[test]
fn switching_many_times_leaves_no_body_behind() {
    let mut sim = load();
    sim.run(1);
    let bodies = marionette_physics::body_count(&sim.world);
    assert_eq!(bodies, 3);
    for i in 0..200 {
        switch(&mut sim, 2 + (i % 3), i % 2 == 1);
        sim.run(2);
    }
    for id in 2..5 {
        switch(&mut sim, id, true);
    }
    sim.run(1);
    assert_eq!(marionette_physics::body_count(&sim.world), bodies);
}

#[test]
fn a_snapshot_with_entities_off_restores_and_continues_the_same() {
    let mut sim = load();
    sim.run(20);
    switch(&mut sim, 2, false);
    switch(&mut sim, 4, false);
    sim.run(5);
    let snap = sim.save_state();
    assert!(!snap.scene.contains("\"Off\""), "Off is never saved");
    let hash = sim.state_hash();
    switch(&mut sim, 2, true);
    sim.run(40);
    let end = sim.state_hash();

    let mut back = load();
    back.restore(&snap).unwrap();
    assert_eq!(back.state_hash(), hash);
    assert_eq!(hit(&back, 10.0), None);
    switch(&mut back, 2, true);
    back.run(40);
    assert_eq!(back.state_hash(), end);
}
