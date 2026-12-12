//! Crowds on a round world (package PHY-15, decision 0608): 2,000 rows walk from the top of
//! a planet to the far side over its face edges, in all three bands measured from a stream
//! anchor across the faces, and keep their rows; the same state on 1 and 4 threads.

use engine_core::Sim;
use engine_core::module::CrowdFilter;
use engine_jobs::Jobs;
use engine_nav::crowd;
use serde_json::{Value, json};
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_nav::NavModule),
        Box::new(engine_nav::crowd::CrowdModule),
        Box::new(engine_cells::CellsModule),
    ])
}

fn tf(x: f32, y: f32, z: f32) -> Value {
    json!({
        "translation": { "x": x, "y": y, "z": z },
        "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
        "scale": { "x": 1.0, "y": 1.0, "z": 1.0 }
    })
}

const PLANET: u64 = 10;
const CROWD: u64 = 100;
const R: f32 = 100.0;

/// A smooth planet of radius 100 m (five world cells a face), `rows` rows spawned round the
/// top heading for the bottom, and a stream anchor at the top: bands 0 (30 m), 1 (60 m) and
/// 2 beyond.
fn planet(rows: u32) -> Sim {
    let cell_m = R * std::f32::consts::FRAC_PI_2 / 5.0;
    let entities = vec![
        json!({ "id": PLANET, "name": "planet", "components": {
            "RoundWorld": { "radius_m": R, "face_cells": 5 },
            "NavSurface": { "radius": R, "resolution": 32, "max_grade": 1.0, "probe": 0.0,
                            "sea_level": 0.0, "clearance": 0.0 },
            "Transform": tf(0.0, 0.0, 0.0) } }),
        json!({ "id": 11, "name": "anchor", "components": {
            "StreamAnchor": { "radius": 10.0, "keep": 5.0 }, "Transform": tf(0.0, R, 0.0) } }),
        json!({ "id": CROWD, "name": "crowd", "components": { "Crowd": {
            "area": PLANET, "capacity": rows + 10, "arrive_distance": 20.0, "state": [],
            "goals": [ { "x": 0.0, "y": -R, "z": 0.0 } ],
            "kinds": [ { "name": "runner", "speed": 6.0, "radius": 0.3, "draw": null, "walk_clip": 0, "idle_clip": 0 } ] } } }),
        json!({ "id": 101, "name": "top", "components": { "CrowdSpawn": {
            "crowd": CROWD, "count": rows, "per_tick": 500, "at": { "x": 0.0, "y": R, "z": 0.0 },
            "spread": 12.0, "goal": 0, "kind": 0, "tag": 1 } } }),
    ];
    let scene = json!({
        "format": "marionette.scene", "version": 1, "entities": entities,
        "resources": {
            "FixedStep": { "dt": 0.016666668 },
            "WorldCells": { "folder": "round-crowd-cells", "cell_m": cell_m, "bands": [30.0, 60.0], "lead": 0, "per_tick": 100 }
        }
    });
    let dir = std::env::temp_dir();
    Sim::with_modules(
        &scene.to_string(),
        Some("round-crowd.scene.json"),
        1,
        modules(),
        dir,
    )
    .unwrap()
}

fn rows(sim: &Sim) -> Vec<crowd::Row> {
    sim.world
        .resource::<crowd::CrowdWorld>()
        .rows(CROWD)
        .unwrap_or_default()
        .to_vec()
}

fn status(sim: &Sim, name: &str) -> u64 {
    let s = crowd::summary(&sim.world, CROWD, &CrowdFilter::default(), 0).unwrap();
    s.status.get(name).copied().unwrap_or(0)
}

#[test]
fn two_thousand_rows_walk_to_the_far_side_of_a_round_world() {
    let mut sim = planet(2000);
    let mut seen = std::collections::BTreeSet::new();
    let mut t = 0;
    // Each row keeps its index all the way: a row's place a second later is never further
    // than it can walk (a far row's pass included), so no row jumps or swaps at a face edge.
    let mut last: Vec<crowd::Row> = Vec::new();
    let mut crossed = 0usize;
    while status(&sim, "arrived") < 2000 {
        sim.step();
        t += 1;
        if t % 60 == 0 {
            let s = crowd::summary(&sim.world, CROWD, &CrowdFilter::default(), 0).unwrap();
            seen.extend(s.bands.keys().copied());
            assert_eq!(s.status.get("blocked"), None, "tick {t}: {:?}", s.status);
            let now = rows(&sim);
            for (a, b) in last.iter().zip(&now) {
                let d: f32 = (0..3).map(|k| (a.pos[k] - b.pos[k]).powi(2)).sum::<f32>().sqrt();
                // A far row moves a pass (half a second) at a time: up to 1.5 s of walking.
                assert!(d <= 6.0 * 1.5 + 1.0, "tick {t}: a row moved {d} m in a second");
                assert_eq!((a.tag, a.goal, a.kind), (b.tag, b.goal, b.kind));
                let face = |p: [f32; 3]| engine_core::round::face_of(p.map(f64::from));
                crossed += usize::from(face(a.pos) != face(b.pos));
            }
            last = now;
        }
        assert!(
            t < 150 * 60,
            "{} of 2000 arrived in 150 s",
            status(&sim, "arrived")
        );
    }
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), vec![0, 1, 2]);
    // Every row went over at least two face edges (top face to a side face to the bottom).
    assert!(crossed >= 2 * 2000, "{crossed} edge crossings");
    // They stand on the far side: below the equator, near the bottom.
    for r in rows(&sim) {
        let p = r.pos;
        let len = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
        assert!((len - R).abs() < 1.0, "on the ground: {p:?}");
        assert!(p[1] < -0.8 * R, "on the far side: {p:?}");
    }
}

#[test]
fn round_crowds_match_on_one_and_four_threads() {
    let run = |threads: usize| {
        let mut sim = planet(600);
        sim.world.insert_resource(Jobs::with_threads(threads));
        for _ in 0..900 {
            sim.step();
        }
        sim.state_hash()
    };
    assert_eq!(run(1), run(4));
}
