//! What a crowd of rows with places of their own costs a tick on a large flat area, phase by
//! phase (decision 0826). Ignored: a timing, run by hand in release:
//!
//! `cargo test --release -p engine-nav --test crowd_cost -- --ignored --nocapture`
//!
//! `ROWS` (default 500) and `THREADS` (default 4) set the size. Each line gives the mean, the
//! median, the 99th percentile and the worst of the crowd's own time a tick (`crowd:` scopes).

use bevy_ecs::prelude::{Entity, With};
use engine_core::Sim;
use engine_core::module::{CrowdFilter, CrowdTarget};
use engine_core::spatial::Transform;
use engine_nav::{NavObstacle, crowd};
use serde_json::{Value, json};
use std::sync::Arc;

const CROWD: u64 = 100;

fn tf(x: f32, z: f32) -> Value {
    json!({ "translation": { "x": x, "y": 0.0, "z": z },
            "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
            "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } })
}

/// Row `r`'s place in round `k`: ten groups round an 80 m ring, each row a few metres off
/// its group's point; round 1 puts each group half way round the ring.
fn place(r: u32, k: u32) -> [f32; 3] {
    let h = r
        .wrapping_mul(0x9E37_79B9)
        .wrapping_add(k.wrapping_mul(0x85EB_CA6B));
    let turn = ((r + k * 5) % 10) as f32 * std::f32::consts::TAU / 10.0;
    let off = |v: u32| (v & 0xffff) as f32 / 65_535.0 * 20.0 - 10.0;
    [80.0 * turn.cos() + off(h), 0.0, 80.0 * turn.sin() + off(h >> 16)]
}

fn status(sim: &Sim, name: &str) -> u64 {
    let s = crowd::summary(&sim.world, CROWD, &CrowdFilter::default(), 0).unwrap();
    s.status.get(name).copied().unwrap_or(0)
}

/// Steps until `stop` and prints the crowd's time a tick over those ticks.
fn phase(sim: &mut Sim, name: &str, stop: &dyn Fn(&Sim, u32) -> bool) {
    let mut ms: Vec<f64> = Vec::new();
    while !stop(sim, ms.len() as u32) {
        sim.step();
        let p = sim.profile().unwrap();
        let last = p.last().unwrap();
        let crowd_ns: u64 = p
            .names()
            .iter()
            .zip(&last.ns)
            .filter(|(n, _)| n.starts_with("crowd:"))
            .map(|(_, ns)| u64::from(*ns))
            .sum();
        ms.push(crowd_ns as f64 / 1e6);
    }
    let n = ms.len();
    let mean = ms.iter().sum::<f64>() / n.max(1) as f64;
    ms.sort_by(f64::total_cmp);
    let at = |q: usize| {
        ms.get((n * q / 100).min(n.saturating_sub(1)))
            .copied()
            .unwrap_or(0.0)
    };
    println!(
        "{name}: {n} ticks, mean {mean:.3} ms, p50 {:.3}, p99 {:.3}, worst {:.3}",
        at(50),
        at(99),
        ms.last().copied().unwrap_or(0.0)
    );
}

#[test]
#[ignore]
fn crowd_cost_on_a_large_area() {
    let rows: u32 = std::env::var("ROWS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(500);
    let threads: usize = std::env::var("THREADS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);
    let scene = json!({ "format": "marionette.scene", "version": 1,
        "resources": { "FixedStep": { "dt": 0.016666668 } },
        "entities": [
            { "id": 10, "name": "area", "components": {
                "NavArea": { "size": { "x": 512.0, "y": 4.0, "z": 512.0 }, "cell": 1.0, "max_grade": 0.9,
                             "step_height": 0.9, "clearance": 0.3 },
                "Transform": tf(0.0, 0.0) } },
            { "id": CROWD, "name": "crowd", "components": { "Crowd": {
                "area": 10, "capacity": 5000, "arrive_distance": 0.5, "state": [],
                "goals": [ { "x": 0.0, "y": 0.0, "z": 0.0 } ],
                "kinds": [ { "name": "walker", "speed": 1.4, "radius": 0.3, "draw": null,
                             "walk_clip": 0, "idle_clip": 0 } ] } } },
            { "id": 20, "name": "post", "components": {
                "NavObstacle": { "surface": 10, "radius": 1.5 }, "Transform": tf(200.0, 200.0) } }
        ] });
    let modules: engine_core::Modules = Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_nav::NavModule),
        Box::new(crowd::CrowdModule),
    ]);
    let mut sim = Sim::with_modules(
        &scene.to_string(),
        Some("cost.scene.json"),
        1,
        modules,
        std::env::temp_dir(),
    )
    .unwrap();
    sim.world
        .insert_resource(engine_jobs::Jobs::with_threads(threads));
    for _ in 0..5 {
        sim.step();
    }
    sim.profile_start(Default::default());
    // Each row added and sent to where it stands: the area's tile graph is built meanwhile.
    for r in 0..rows {
        crowd::add_rows(&mut sim.world, CROWD, place(r, 0), 0.0, 1, 0, 0, r).unwrap();
        crowd::send_row(&mut sim.world, CROWD, r, CrowdTarget::Point(place(r, 0))).unwrap();
    }
    let all = u64::from(rows);
    phase(&mut sim, "1 sent to where they stand, graph built", &|s, t| {
        t >= 160 && status(s, "arrived") == all
    });
    // Each row sent half way round the ring (about 160 m): the route queue drains.
    for r in 0..rows {
        crowd::send_row(&mut sim.world, CROWD, r, CrowdTarget::Point(place(r, 1))).unwrap();
    }
    phase(&mut sim, "2 sent across, routes found", &|s, _| {
        status(s, "waiting") == 0
    });
    phase(&mut sim, "3 walking", &|_, t| t >= 300);
    // A post far from every row steps 3 m aside: the graph is made again round it and every
    // row asks for its route again.
    let post = {
        let w = &mut sim.world;
        w.query_filtered::<Entity, With<NavObstacle>>()
            .iter(w)
            .next()
            .unwrap()
    };
    sim.world.get_mut::<Transform>(post).unwrap().translation.x += 3.0;
    phase(&mut sim, "4 walking, a far post moved", &|_, t| t >= 150);
}
