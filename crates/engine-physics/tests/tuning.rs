//! `PhysicsTuning` and `observe` (package PHY-6, decision 0478): Rapier's own numbers when the
//! resource is absent or at its defaults, a deterministic different result when it is not,
//! sleep numbers that decide who sleeps, and counts a reader can trust.

use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use engine_core::{Module, Sim};
use engine_physics::PhysicsModule;
use engine_physics::components::PhysicsTuning;
use serde_json::{Value, json};
use std::sync::Arc;

fn v(x: f32, y: f32, z: f32) -> Value {
    json!({ "x": x, "y": y, "z": z })
}

fn place(x: f32, y: f32, z: f32) -> Value {
    json!({ "translation": v(x, y, z), "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": v(1.0, 1.0, 1.0) })
}

fn cube() -> Value {
    json!({ "shape": { "Cuboid": { "half_extents": v(0.5, 0.5, 0.5) } }, "friction": 0.6, "restitution": 0, "density": 1, "sensor": false })
}

fn body(kind: &str) -> Value {
    json!({ "kind": kind, "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": false })
}

/// A floor and a tower of `n` cubes, slightly offset so that it leans, with `extra` resources.
fn scene(n: u32, extra: Value) -> String {
    let mut entities = vec![json!({ "id": 1, "components": {
        "Transform": place(0.0, -0.5, 0.0),
        "Collider": { "shape": { "Cuboid": { "half_extents": v(20.0, 0.5, 20.0) } }, "friction": 0.6, "restitution": 0, "density": 1, "sensor": false },
        "RigidBody": body("Fixed") } })];
    for i in 0..n {
        let lean = 0.07 * (i % 5) as f32;
        entities.push(json!({ "id": 2 + i, "components": {
            "Transform": place(lean, 0.5 + 1.02 * i as f32, 0.0),
            "Collider": cube(), "RigidBody": body("Dynamic"),
            "Velocity": v(0.0, 0.0, 0.0) } }));
    }
    let mut resources = json!({ "PhysicsSettings": { "mode": "Dim3", "gravity": v(0.0, -9.81, 0.0) } });
    if let (Some(r), Some(e)) = (resources.as_object_mut(), extra.as_object()) {
        r.extend(e.clone());
    }
    json!({ "format": "marionette.scene", "version": 1, "resources": resources, "entities": entities })
        .to_string()
}

fn sim(text: &str) -> Sim {
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn Module>]);
    Sim::with_modules(text, None, 0, modules, Default::default()).unwrap()
}

fn tuning(t: PhysicsTuning) -> Value {
    json!({ "PhysicsTuning": {
        "substeps": t.substeps, "pgs_iterations": t.pgs_iterations,
        "sleep_speed": t.sleep_speed, "sleep_spin": t.sleep_spin, "sleep_time": t.sleep_time } })
}

fn poses(sim: &mut Sim) -> Vec<(u64, Transform)> {
    let mut q = sim.world.query::<(&SceneId, &Transform)>();
    let mut v: Vec<_> = q.iter(&sim.world).map(|(i, t)| (i.0, *t)).collect();
    v.sort_by_key(|p| p.0);
    v
}

#[test]
fn defaults_step_like_no_resource() {
    let mut plain = sim(&scene(8, json!({})));
    let mut same = sim(&scene(8, tuning(PhysicsTuning::default())));
    plain.run(240);
    same.run(240);
    assert_eq!(poses(&mut plain), poses(&mut same));
}

#[test]
fn more_substeps_change_the_result_the_same_way_every_time() {
    let more = PhysicsTuning {
        substeps: 8,
        ..PhysicsTuning::default()
    };
    let text = scene(8, tuning(more));
    let (mut a, mut b, mut plain) = (sim(&text), sim(&text), sim(&scene(8, json!({}))));
    for s in [&mut a, &mut b, &mut plain] {
        s.run(240);
    }
    assert_eq!(a.state_hash(), b.state_hash());
    assert_ne!(
        poses(&mut a),
        poses(&mut plain),
        "eight substeps must not be a no-op"
    );
    let (stats, applied) = engine_physics::observe(&a.world, 3).unwrap();
    assert_eq!(applied.substeps, 8);
    assert_eq!(stats.dynamic, 8);
}

#[test]
fn sleep_numbers_decide_who_sleeps() {
    let quick = PhysicsTuning {
        sleep_speed: 0.5,
        sleep_time: 0.1,
        ..PhysicsTuning::default()
    };
    let never = PhysicsTuning {
        sleep_speed: 0.0,
        sleep_time: 1.0e6,
        ..PhysicsTuning::default()
    };
    let mut asleep = sim(&scene(4, tuning(quick)));
    let mut awake = sim(&scene(4, tuning(never)));
    asleep.run(900);
    awake.run(900);
    let (a, _) = engine_physics::observe(&asleep.world, 3).unwrap();
    let (b, _) = engine_physics::observe(&awake.world, 3).unwrap();
    assert_eq!(a.awake, 0, "a settled tower sleeps: {a:?}");
    assert_eq!(b.awake, 4, "sleep_time 1e6 never sleeps: {b:?}");
    assert_eq!(a.awake_islands, 0);
    assert!(b.awake_islands >= 1);
}

#[test]
fn counts_and_the_costliest_body_are_what_the_stack_says() {
    let mut s = sim(&scene(5, json!({})));
    s.run(120);
    let (stats, applied) = engine_physics::observe(&s.world, 10).unwrap();
    assert_eq!((stats.dynamic, stats.fixed, stats.kinematic), (5, 1, 0));
    assert_eq!(applied.substeps, 4, "no resource: Rapier's own number");
    assert!(stats.pairs >= 5, "floor and four joins: {stats:?}");
    assert!(stats.points >= stats.pairs);
    // A middle cube touches two others, so it carries the most contact points.
    let first = &stats.top[0];
    assert!(!first.game && first.pairs == 2, "{first:?}");
    assert!(stats.top.windows(2).all(|w| w[0].cost() >= w[1].cost()));
    let (few, _) = engine_physics::observe(&s.world, 2).unwrap();
    assert_eq!(few.top.len(), 2);
    assert_eq!(few.top, stats.top[..2].to_vec());
}

#[test]
fn removing_the_resource_goes_back_to_rapiers_numbers() {
    let more = PhysicsTuning {
        substeps: 9,
        pgs_iterations: 2,
        ..PhysicsTuning::default()
    };
    let mut s = sim(&scene(3, tuning(more)));
    s.run(3);
    assert_eq!(engine_physics::observe(&s.world, 1).unwrap().1.substeps, 9);
    s.world.remove_resource::<PhysicsTuning>();
    s.run(1);
    let applied = engine_physics::observe(&s.world, 1).unwrap().1;
    assert_eq!((applied.substeps, applied.pgs_iterations), (4, 1));
}

#[test]
fn a_tuning_out_of_range_is_refused_by_the_scene_check() {
    let bad = PhysicsTuning {
        substeps: 0,
        ..PhysicsTuning::default()
    };
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn Module>]);
    let loaded = Sim::with_modules(&scene(1, tuning(bad)), None, 0, modules, Default::default());
    assert!(loaded.is_err(), "substeps 0 must be refused");
}

/// The sleep numbers reach a body that turns dynamic, and one spawned in the tick another
/// was removed (the body count stays the same), and the same after a restore.
#[test]
fn sleep_numbers_reach_bodies_that_come_without_a_count_change() {
    use engine_physics::components::{BodyKind, Collider, RigidBody};
    let never = PhysicsTuning {
        sleep_speed: 0.0,
        sleep_time: 1.0e6,
        ..PhysicsTuning::default()
    };
    let mut scene: Value = serde_json::from_str(&scene(3, tuning(never))).unwrap();
    // Three cubes side by side on the floor; the third starts kinematic.
    for (i, e) in scene["entities"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .skip(1)
        .enumerate()
    {
        e["components"]["Transform"] = place(3.0 * i as f32, 0.5, 0.0);
    }
    scene["entities"][3]["components"]["RigidBody"] = body("Kinematic");
    let mut s = sim(&scene.to_string());
    s.run(5);
    let entity = |s: &mut Sim, id: u64| {
        let mut q = s.world.query::<(bevy_ecs::entity::Entity, &SceneId)>();
        q.iter(&s.world).find(|(_, i)| i.0 == id).unwrap().0
    };
    // The kinematic cube turns dynamic; cube 2 goes and a copy of it comes in one tick.
    let third = entity(&mut s, 4);
    s.world.get_mut::<RigidBody>(third).unwrap().kind = BodyKind::Dynamic;
    let second = entity(&mut s, 2);
    let t = *s.world.get::<Transform>(second).unwrap();
    let c = s.world.get::<Collider>(second).unwrap().clone();
    let r = *s.world.get::<RigidBody>(second).unwrap();
    s.world.despawn(second);
    let (copy, _) = engine_core::copy::spawn_scene_entity(&mut s.world, None);
    s.world.entity_mut(copy).insert((t, c, r));
    s.run(1);
    let saved = s.save_state();
    let point = s.checkpoint();
    s.run(900);
    let (stats, _) = engine_physics::observe(&s.world, 3).unwrap();
    assert_eq!(stats.awake, 3, "sleep_time 1e6: nobody sleeps: {stats:?}");
    let straight = s.state_hash();
    s.rewind(&point).unwrap();
    s.run(900);
    assert_eq!(
        s.state_hash(),
        straight,
        "a rewind sleeps bodies as the straight run"
    );
    s.restore(&saved).unwrap();
    s.run(900);
    assert_eq!(
        s.state_hash(),
        straight,
        "a restore sleeps bodies as the straight run"
    );
}
