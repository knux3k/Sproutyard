//! Stepping for any stance (decisions 0836, 0837, roadmap ANI-15) on
//! `examples/knight-gait.scene.json` (built by `examples/knight-gait.ops.json`): a knight
//! (entity 4) whose `AnimGait` steps its legs and swings its arms while it is moved round a
//! circle of 3 m: it stands, walks, runs, slows and stops. Here the test moves it the way
//! `scripts/knight-walker.ts` does, with the physics module giving the ground ray, as a game
//! does.

use bevy_ecs::entity::Entity;
use engine_anim::{AnimGait, AnimGaitState, AnimModule, GaitKind};
use engine_core::scene::SceneId;
use engine_core::spatial::{Pose, Quat, Transform};
use engine_core::{Module, Sim};
use engine_physics::PhysicsModule;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

const WALKER: u64 = 4;
const RADIUS: f32 = 3.0;

fn examples() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"))
}

/// The scene without its script (the test moves the knight itself).
fn scene() -> Value {
    let mut v: Value =
        serde_json::from_str(&std::fs::read_to_string(examples().join("knight-gait.scene.json")).unwrap())
            .unwrap();
    for e in v["entities"].as_array_mut().unwrap() {
        if let Some(c) = e["components"].as_object_mut() {
            c.remove("Script");
        }
    }
    v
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

/// The speed the walker script asks for at `tick`.
fn speed(tick: u64) -> f32 {
    let t = (tick % 720) as f32 / 60.0;
    match t {
        t if (1.0..2.0).contains(&t) => 1.1 * (t - 1.0),
        t if (2.0..5.0).contains(&t) => 1.1,
        t if (5.0..6.0).contains(&t) => 1.1 + 1.1 * (t - 5.0),
        t if (6.0..9.0).contains(&t) => 2.2,
        t if (9.0..10.0).contains(&t) => 2.2 * (10.0 - t),
        _ => 0.0,
    }
}

/// Moves the walker one tick along its circle, as the script does.
fn drive(sim: &mut Sim, e: Entity) {
    let tick = sim.tick();
    let mut tr = *sim.world.get::<Transform>(e).unwrap();
    let angle = tr.translation.x.atan2(tr.translation.z) + speed(tick) / 60.0 / RADIUS;
    tr.translation.x = angle.sin() * RADIUS;
    tr.translation.z = angle.cos() * RADIUS;
    let yaw = angle + std::f32::consts::FRAC_PI_2;
    tr.rotation = Quat {
        x: 0.0,
        y: (yaw / 2.0).sin(),
        z: 0.0,
        w: (yaw / 2.0).cos(),
    };
    sim.world.entity_mut(e).insert(tr);
}

fn rot(q: Quat, v: [f32; 3]) -> [f32; 3] {
    let u = [q.x, q.y, q.z];
    let c = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let t = c(u, v).map(|x| x * 2.0);
    let ut = c(u, t);
    [0, 1, 2].map(|k| v[k] + t[k] * q.w + ut[k])
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// World positions of the walker's foot bones, from its pose.
fn feet(sim: &mut Sim, e: Entity, nodes: &[usize]) -> Vec<[f32; 3]> {
    let tr = *sim.world.get::<Transform>(e).unwrap();
    let pose = sim.world.get::<Pose>(e).unwrap();
    nodes
        .iter()
        .map(|&i| {
            let m = pose.nodes[i];
            let r = rot(tr.rotation, [m[12], m[13], m[14]]);
            [
                r[0] + tr.translation.x,
                r[1] + tr.translation.y,
                r[2] + tr.translation.z,
            ]
        })
        .collect()
}

#[test]
fn the_knight_walks_runs_and_stops_with_its_feet_planted() {
    let scene = scene();
    let mut sim = sim_of(&scene);
    let e = entity(&mut sim, WALKER);
    let rig = engine_assets::rig::load_rig("assets/knight.glb", &examples()).unwrap();
    let gait = sim.world.get::<AnimGait>(e).unwrap().clone();
    // The two legs (pair 1); the arms (pair 0) swing.
    let legs: Vec<usize> = (0..gait.legs.len()).filter(|&k| gait.legs[k].pair == 1).collect();
    let nodes: Vec<usize> = legs
        .iter()
        .map(|&k| rig.node(&gait.legs[k].bones[2]).unwrap())
        .collect();
    let mut held: Vec<Option<([f32; 3], engine_core::spatial::Vec3)>> = vec![None; legs.len()];
    let (mut slide, mut gaits, mut strides) = (0.0f32, Vec::new(), 0u32);
    let mut last_phase = 0.0;
    for _ in 0..720 {
        drive(&mut sim, e);
        sim.step();
        let st = sim.world.get::<AnimGaitState>(e).unwrap().clone();
        if gaits.last() != Some(&st.gait) {
            gaits.push(st.gait);
        }
        if st.phase < last_phase {
            strides += 1;
        }
        last_phase = st.phase;
        let at = feet(&mut sim, e, &nodes);
        for (j, &k) in legs.iter().enumerate() {
            let foot = &st.feet[k];
            if foot.planted {
                match held[j] {
                    Some((first, p)) if p == foot.at => slide = slide.max(dist(at[j], first)),
                    _ => held[j] = Some((at[j], foot.at)),
                }
            } else {
                held[j] = None;
            }
        }
    }
    println!("knight: slide {slide:.4} m, {strides} strides, gaits {gaits:?}");
    assert!(slide <= 0.02, "a planted foot slid {slide} m");
    assert_eq!(
        gaits,
        vec![
            GaitKind::Stand,
            GaitKind::Walk,
            GaitKind::Trot,
            GaitKind::Walk,
            GaitKind::Stand
        ]
    );
    let st = sim.world.get::<AnimGaitState>(e).unwrap();
    assert!(
        legs.iter().all(|&k| st.feet[k].planted),
        "stopped with a foot in the air"
    );
}

#[test]
fn a_restored_snapshot_resumes_the_same_stride() {
    let scene = scene();
    let mut a = sim_of(&scene);
    let ea = entity(&mut a, WALKER);
    for _ in 0..300 {
        drive(&mut a, ea);
        a.step();
    }
    let snap = a.save_state();
    let mut b = sim_of(&scene);
    b.restore(&snap).unwrap();
    let eb = entity(&mut b, WALKER);
    for _ in 0..120 {
        drive(&mut a, ea);
        a.step();
        drive(&mut b, eb);
        b.step();
    }
    assert_eq!(a.world.get::<AnimGaitState>(ea), b.world.get::<AnimGaitState>(eb));
    assert_eq!(a.state_hash(), b.state_hash());
}

/// Cost of the stepping: 100 walkers on the example's ground, each driven round the circle
/// from its own start, with and without their `AnimGait`. Release builds only; prints the
/// mean tick (the budget itself is in `engine_budgets`, `animation_gait_budgets`).
#[test]
#[ignore = "timing: run with --release"]
fn timing_of_100_walkers() {
    let mut ms = Vec::new();
    for with_gait in [false, true] {
        let mut scene = scene();
        let entities = scene["entities"].as_array_mut().unwrap();
        let walker = entities.iter().find(|e| e["id"] == WALKER).unwrap().clone();
        let mut next = 100u64;
        for i in 0..100u32 {
            let mut w = walker.clone();
            w["id"] = next.into();
            next += 1;
            let a = i as f32 * std::f32::consts::TAU / 100.0;
            w["components"]["Transform"]["translation"] =
                serde_json::json!({ "x": a.sin() * RADIUS, "y": 0.0, "z": a.cos() * RADIUS });
            if !with_gait {
                w["components"].as_object_mut().unwrap().remove("AnimGait");
            }
            entities.push(w);
        }
        let mut sim = sim_of(&scene);
        let ids: Vec<Entity> = (100..next).map(|id| entity(&mut sim, id)).collect();
        for _ in 0..60 {
            for &e in &ids {
                drive(&mut sim, e);
            }
            sim.step();
        }
        let start = std::time::Instant::now();
        for _ in 0..300 {
            for &e in &ids {
                drive(&mut sim, e);
            }
            sim.step();
        }
        ms.push(start.elapsed().as_secs_f64() * 1000.0 / 300.0);
    }
    println!(
        "100 walkers: {:.3} ms a tick without gait, {:.3} ms with (gait {:.3} ms)",
        ms[0],
        ms[1],
        ms[1] - ms[0]
    );
}
