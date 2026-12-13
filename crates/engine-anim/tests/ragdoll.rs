//! Ragdolls and springy bones (decisions 0461, 0462, roadmap ANI-6) on
//! `examples/knight-ragdoll.scene.json` (built by `examples/knight-ragdoll.ops.json`): a
//! knight (entity 10) leaning over the top of a flight of stairs with its ragdoll in physics
//! from the start, and a running knight (entity 23) with springy arms. Run with the physics
//! module, as a game does.

use bevy_ecs::entity::Entity;
use engine_anim::{AnimModule, Ragdoll, SpringBonesState};
use engine_core::scene::SceneId;
use engine_core::spatial::{Pose, Transform};
use engine_core::{Module, Sim};
use engine_physics::PhysicsModule;
use engine_physics::components::{Collider, ColliderOffset, ColliderShape, Joint};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

const KNIGHT: u64 = 10;
const SPRINGY: u64 = 23;

fn examples() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"))
}

fn scene() -> Value {
    serde_json::from_str(&std::fs::read_to_string(examples().join("knight-ragdoll.scene.json")).unwrap())
        .unwrap()
}

fn sim_of(scene: &Value) -> Sim {
    let modules = Arc::new(vec![
        Box::new(PhysicsModule) as Box<dyn Module>,
        Box::new(AnimModule) as Box<dyn Module>,
    ]);
    Sim::with_modules(&scene.to_string(), None, 1, modules, examples()).unwrap()
}

fn entity(sim: &mut Sim, id: u64) -> Entity {
    let mut q = sim.world.query::<(Entity, &SceneId)>();
    q.iter(&sim.world).find(|(_, s)| s.0 == id).unwrap().0
}

fn ragdoll(sim: &mut Sim) -> Ragdoll {
    let e = entity(sim, KNIGHT);
    sim.world.get::<Ragdoll>(e).unwrap().clone()
}

fn rot(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let u = [q[0], q[1], q[2]];
    let c = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let t = c(u, v).map(|x| 2.0 * x);
    let ut = c(u, t);
    [0, 1, 2].map(|i| v[i] + q[3] * t[i] + ut[i])
}

fn qmul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

/// A part's shape in the world: axis segment ends and radius.
fn shape(sim: &mut Sim, body: u64) -> ([f32; 3], [f32; 3], f32) {
    let e = entity(sim, body);
    let t = *sim.world.get::<Transform>(e).unwrap();
    let o = *sim.world.get::<ColliderOffset>(e).unwrap();
    let c = sim.world.get::<Collider>(e).unwrap().clone();
    let q = [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w];
    let oq = [o.rotation.x, o.rotation.y, o.rotation.z, o.rotation.w];
    let at = rot(q, [o.translation.x, o.translation.y, o.translation.z]);
    let centre = [
        t.translation.x + at[0],
        t.translation.y + at[1],
        t.translation.z + at[2],
    ];
    let (half, r) = match c.shape {
        ColliderShape::Capsule { half_height, radius } => (half_height, radius),
        ColliderShape::Ball { radius } => (0.0, radius),
        _ => panic!("a ragdoll part is a capsule or a ball"),
    };
    let axis = rot(qmul(q, oq), [0.0, half, 0.0]);
    (
        [0, 1, 2].map(|i| centre[i] - axis[i]),
        [0, 1, 2].map(|i| centre[i] + axis[i]),
        r,
    )
}

fn pos(sim: &mut Sim, id: u64) -> [f32; 3] {
    let e = entity(sim, id);
    let t = sim.world.get::<Transform>(e).unwrap().translation;
    [t.x, t.y, t.z]
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The deepest overlap (metres) between two parts that are not joined.
fn deepest_overlap(sim: &mut Sim) -> (f32, String) {
    let parts = ragdoll(sim).parts;
    let joined: Vec<(u64, u64)> = parts
        .iter()
        .filter_map(|p| {
            let e = entity(sim, p.body);
            sim.world.get::<Joint>(e).map(|j| (p.body, j.other))
        })
        .collect();
    let mut worst = (0.0f32, String::new());
    for (i, a) in parts.iter().enumerate() {
        for b in &parts[i + 1..] {
            if joined.contains(&(a.body, b.body)) || joined.contains(&(b.body, a.body)) {
                continue;
            }
            let (a0, a1, ra) = shape(sim, a.body);
            let (b0, b1, rb) = shape(sim, b.body);
            let gap = engine_anim::ragdoll_plan::segment_distance(a0, a1, b0, b1);
            let depth = ra + rb - gap;
            if depth > worst.0 {
                worst = (depth, format!("{} and {}", a.bone, b.bone));
            }
        }
    }
    worst
}

#[test]
fn the_knight_falls_down_the_stairs_and_rests_without_limbs_passing_through() {
    let mut sim = sim_of(&scene());
    let parts = ragdoll(&mut sim).parts;
    assert_eq!(parts.len(), 12);
    let hips = parts[0].body;
    let start = pos(&mut sim, hips);
    let mut worst = (0.0f32, String::new());
    for _ in 0..30 {
        sim.run(10);
        let w = deepest_overlap(&mut sim);
        if w.0 > worst.0 {
            worst = w;
        }
    }
    // Contacts may sink in by the solver's allowance (a few millimetres), never through.
    assert!(
        worst.0 < 0.02,
        "deepest overlap {} m between {}",
        worst.0,
        worst.1
    );
    let before: Vec<[f32; 3]> = parts.iter().map(|p| pos(&mut sim, p.body)).collect();
    sim.run(10);
    for (p, b) in parts.iter().zip(&before) {
        let moved = dist(pos(&mut sim, p.body), *b);
        assert!(moved < 1e-3, "{} still moves {moved} m at tick 310", p.bone);
    }
    let end = pos(&mut sim, hips);
    assert!(
        end[1] < start[1] - 0.5 && end[2] > start[2] + 0.5,
        "went down the stairs: {start:?} -> {end:?}"
    );
    assert_eq!(ragdoll(&mut sim).blend, 1.0);
}

#[test]
fn two_runs_end_the_same() {
    let mut a = sim_of(&scene());
    let mut b = sim_of(&scene());
    a.run(300);
    b.run(300);
    assert_eq!(a.state_hash(), b.state_hash());
}

#[test]
fn blending_back_to_the_animation_takes_the_set_time() {
    // A twin of the knight without a ragdoll, at the same place, playing the same clip.
    let mut s = scene();
    let knight = s["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == KNIGHT)
        .unwrap()
        .clone();
    let mut twin = knight.clone();
    twin["id"] = json!(500);
    twin["components"].as_object_mut().unwrap().remove("Ragdoll");
    s["entities"].as_array_mut().unwrap().push(twin);
    let mut sim = sim_of(&s);
    sim.run(240);
    let k = entity(&mut sim, KNIGHT);
    let mut rd = ragdoll(&mut sim);
    rd.physics = false;
    rd.blend_time = 0.5;
    sim.world.entity_mut(k).insert(rd);
    sim.run(15);
    let half = ragdoll(&mut sim).blend;
    assert!((half - 0.5).abs() < 0.02, "half way after 0.25 s: {half}");
    sim.run(14);
    assert!(ragdoll(&mut sim).blend > 0.0, "not there one tick early");
    sim.run(1);
    assert_eq!(ragdoll(&mut sim).blend, 0.0, "there after 0.5 s");
    let t = entity(&mut sim, 500);
    let (a, b) = (
        sim.world.get::<Pose>(k).unwrap().nodes.clone(),
        sim.world.get::<Pose>(t).unwrap().nodes.clone(),
    );
    for (i, (x, y)) in a.iter().zip(&b).enumerate() {
        for c in 0..16 {
            assert!((x[c] - y[c]).abs() < 1e-4, "node {i} differs from the animation");
        }
    }
    // Held again, the bodies follow the bones.
    sim.run(2);
    let parts = ragdoll(&mut sim).parts;
    let hips = pos(&mut sim, parts[0].body);
    let kt = *sim.world.get::<Transform>(k).unwrap();
    let pose = sim.world.get::<Pose>(k).unwrap().nodes.clone();
    let rig_hips = {
        let m = pose[30];
        let p = rot(
            [kt.rotation.x, kt.rotation.y, kt.rotation.z, kt.rotation.w],
            [m[12], m[13], m[14]],
        );
        [
            p[0] + kt.translation.x,
            p[1] + kt.translation.y,
            p[2] + kt.translation.z,
        ]
    };
    assert!(
        dist(hips, rig_hips) < 1e-4,
        "hips body {hips:?} on the hips bone {rig_hips:?}"
    );
}

#[test]
fn springy_arms_swing_behind_the_run_and_repeat() {
    let mut a = sim_of(&scene());
    a.run(120);
    let e = entity(&mut a, SPRINGY);
    let state = a.world.get::<SpringBonesState>(e).unwrap().clone();
    assert_eq!(state.tips.len(), 4);
    assert!(
        state
            .speeds
            .iter()
            .any(|s| s.x.abs() + s.y.abs() + s.z.abs() > 0.05),
        "the arms swing"
    );
    let mut b = sim_of(&scene());
    b.run(120);
    let e2 = entity(&mut b, SPRINGY);
    assert_eq!(b.world.get::<SpringBonesState>(e2), Some(&state));
}
