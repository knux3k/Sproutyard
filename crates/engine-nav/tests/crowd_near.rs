//! Who stands near whom (package NAV-9, decision 0823): the shared lookup gives the same
//! rows, in the same order, as a scan over every row, on flat and round ground; it follows
//! the rows as they walk; bad questions are refused. Its cost (500 questions in 10,000 rows)
//! is timed in release by `engine_budgets crowd_near_budgets`.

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
    ])
}

fn tf(x: f32, y: f32, z: f32) -> Value {
    json!({
        "translation": { "x": x, "y": y, "z": z },
        "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
        "scale": { "x": 1.0, "y": 1.0, "z": 1.0 }
    })
}

const AREA: u64 = 10;
const CROWD: u64 = 100;

fn sim(area: Value, goal: [f32; 3], at: [f32; 3], rows: u32, spread: f32) -> Sim {
    let entities = vec![
        area,
        json!({ "id": CROWD, "name": "crowd", "components": { "Crowd": {
            "area": AREA, "capacity": rows, "arrive_distance": 1.5, "state": [],
            "goals": [ { "x": goal[0], "y": goal[1], "z": goal[2] } ],
            "kinds": [ { "name": "walker", "speed": 2.0, "radius": 0.3, "draw": null, "walk_clip": 0, "idle_clip": 0 } ] } } }),
        json!({ "id": 101, "name": "spawn", "components": { "CrowdSpawn": {
            "crowd": CROWD, "count": rows, "per_tick": 500, "at": { "x": at[0], "y": at[1], "z": at[2] },
            "spread": spread, "goal": 0, "kind": 0, "tag": 1 } } }),
    ];
    let scene = json!({ "format": "marionette.scene", "version": 1, "entities": entities,
        "resources": { "FixedStep": { "dt": 0.016666668 } } });
    Sim::with_modules(
        &scene.to_string(),
        Some("near.scene.json"),
        1,
        modules(),
        std::env::temp_dir(),
    )
    .unwrap()
}

fn flat(rows: u32) -> Sim {
    let area = json!({ "id": AREA, "name": "area", "components": {
        "NavArea": { "size": { "x": 80.0, "y": 4.0, "z": 80.0 }, "cell": 1.0, "max_grade": 1.0,
                     "step_height": 0.5, "clearance": 0.5 },
        "Transform": tf(0.0, 0.0, 0.0) } });
    sim(area, [20.0, 0.0, 20.0], [-10.0, 0.0, -10.0], rows, 20.0)
}

fn round(rows: u32) -> Sim {
    const R: f32 = 60.0;
    let area = json!({ "id": AREA, "name": "planet", "components": {
        "RoundWorld": { "radius_m": R, "face_cells": 3 },
        "NavSurface": { "radius": R, "resolution": 24, "max_grade": 1.0, "probe": 0.0,
                        "sea_level": 0.0, "clearance": 0.0 },
        "Transform": tf(0.0, 0.0, 0.0) } });
    sim(area, [R, 0.0, 0.0], [0.0, R, 0.0], rows, 25.0)
}

/// The rows within `radius` of row `i` by a scan over every row, nearest first.
fn scan(views: &[Option<[f32; 3]>], i: usize, radius: f32, max: usize) -> Vec<u32> {
    let Some(p) = views[i] else { return Vec::new() };
    let mut v: Vec<(f32, u32)> = views
        .iter()
        .enumerate()
        .filter(|&(j, q)| j != i && q.is_some())
        .filter_map(|(j, q)| {
            let q = (*q)?;
            let d = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
            let d2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
            (d2 <= radius * radius).then_some((d2, j as u32))
        })
        .collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    v.truncate(max);
    v.into_iter().map(|(_, j)| j).collect()
}

fn views(sim: &Sim, rows: u32) -> Vec<Option<[f32; 3]>> {
    (0..rows)
        .map(|r| {
            crowd::row_view(&sim.world, CROWD, r)
                .ok()
                .filter(|v| v.status != "out")
                .map(|v| v.position)
        })
        .collect()
}

fn agrees(sim: &mut Sim, rows: u32, radius: f32, max: u32) -> usize {
    let asked: Vec<u32> = (0..rows).collect();
    let got = crowd::near_rows(&mut sim.world, CROWD, &asked, radius, max).unwrap();
    let v = views(sim, rows);
    let mut found = 0;
    for (i, list) in got.iter().enumerate() {
        assert_eq!(*list, scan(&v, i, radius, max as usize), "row {i}");
        found += list.len();
    }
    found
}

#[test]
fn near_rows_match_a_scan_on_flat_ground_as_rows_walk() {
    let mut sim = flat(400);
    // Four threads: 400 questions are seven chunks on the pool.
    sim.world.insert_resource(Jobs::with_threads(4));
    for _ in 0..3 {
        sim.step();
    }
    assert!(agrees(&mut sim, 400, 3.0, 8) > 0);
    // The rows walk: the lookup is built again after each tick.
    for _ in 0..120 {
        sim.step();
    }
    assert!(agrees(&mut sim, 400, 2.5, 256) > 0);
    assert!(agrees(&mut sim, 400, 0.0, 4) < 400);
    // A taken-out row is neither asked nor found.
    let taken = crowd::take(&mut sim.world, CROWD, 7).unwrap();
    assert_ne!(taken, 0);
    agrees(&mut sim, 400, 6.0, 32);
    let got = crowd::near_rows(&mut sim.world, CROWD, &[7], 6.0, 32).unwrap();
    assert!(got[0].is_empty());
}

#[test]
fn near_rows_match_a_scan_on_round_ground() {
    let mut sim = round(300);
    for _ in 0..60 {
        sim.step();
    }
    assert!(agrees(&mut sim, 300, 4.0, 16) > 0);
    let s = crowd::summary(&sim.world, CROWD, &CrowdFilter::default(), 0).unwrap();
    assert_eq!(s.rows, 300);
}

#[test]
fn bad_questions_are_refused() {
    let mut sim = flat(10);
    sim.step();
    assert!(crowd::near_rows(&mut sim.world, CROWD, &[0], -1.0, 4).is_err());
    assert!(crowd::near_rows(&mut sim.world, CROWD, &[0], f32::NAN, 4).is_err());
    assert!(crowd::near_rows(&mut sim.world, 999, &[0], 1.0, 4).is_err());
    let many = vec![0u32; 5000];
    assert!(crowd::near_rows(&mut sim.world, CROWD, &many, 1.0, 4).is_err());
    // Rows past the end give empty lists.
    let got = crowd::near_rows(&mut sim.world, CROWD, &[50_000], 1.0, 4).unwrap();
    assert!(got[0].is_empty());
}
