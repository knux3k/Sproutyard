//! Crowds and paths on round ground (package NAV-7, decision 0359): a `NavSurface` with a
//! `NavGround` reads its heights through the core ground seam, face by face, so agents and
//! crowd rows stand on the ground and not on the bare sphere; a ridge too steep to climb is
//! closed; a change is followed a capped number of cells per tick; ground that unloads is
//! kept; the same state on 1 and 4 threads and after a snapshot taken with reads waiting.
//!
//! The ground comes from a small test module that answers the seam on the face strip of a
//! round world from boxes in strip millimetres, so these tests do not depend on the terrain
//! crate (the scale scene in `engine-cli` uses real tiles).

use bevy_ecs::prelude::*;
use engine_core::Sim;
use engine_core::ground::{GroundAccess, GroundFaces, GroundRead, GroundRect, NO_GROUND};
use engine_core::module::Stage;
use engine_core::round::Sphere;
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use engine_jobs::Jobs;
use engine_nav::{NavAgentState, NavStatus, NavWorld, crowd};
use serde_json::{Value, json};
use std::sync::Arc;

const R: f32 = 100.0;
/// Five world cells of R * pi / 10 a face: a face side of R * pi / 2.
const FACE_MM: i64 = 157_080;
/// Every sample of the strip stands this high above the sphere, but inside the boxes.
const BASE_MM: i64 = 30_000;
const PLANET: u64 = 10;
const CROWD: u64 = 100;

/// Boxes `(x0, x1, z0, z1, height)` in strip mm; later ones win. `NO_GROUND` makes a hole.
/// `pending` is what `changed` reports; it is cleared at the end of each tick.
#[derive(Resource, Default, Clone)]
struct Strip {
    boxes: Vec<[i64; 5]>,
    pending: Vec<GroundRect>,
}

fn height_at(b: &Strip, x: i64, z: i64) -> i64 {
    if !(0..6 * FACE_MM).contains(&x) || !(0..FACE_MM).contains(&z) {
        return NO_GROUND;
    }
    b.boxes
        .iter()
        .rev()
        .find(|q| x >= q[0] && x < q[1] && z >= q[2] && z < q[3])
        .map_or(BASE_MM, |q| q[4])
}

fn heights(world: &World, r: &GroundRead, out: &mut [i64]) -> usize {
    let Some(b) = world.get_resource::<Strip>() else {
        return 0;
    };
    let mut on = 0;
    for j in 0..r.rows {
        for i in 0..r.columns {
            let x = r.x_mm + i as i64 * r.cell_mm + r.cell_mm / 2;
            let z = r.z_mm + j as i64 * r.cell_mm + r.cell_mm / 2;
            let h = height_at(b, x, z);
            on += usize::from(h != NO_GROUND);
            out[j * r.columns + i] = h;
        }
    }
    on
}

fn changed(world: &World, out: &mut Vec<GroundRect>) {
    if let Some(b) = world.get_resource::<Strip>() {
        out.extend_from_slice(&b.pending);
    }
}

fn end(mut b: ResMut<Strip>) {
    b.pending.clear();
}

struct TestStrip;

impl engine_core::Module for TestStrip {
    fn name(&self) -> &'static str {
        "test_strip"
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(end.in_set(Stage::End));
    }

    fn init(&self, world: &mut World) -> engine_core::Result<()> {
        world.insert_resource(Strip::default());
        world.insert_resource(GroundAccess {
            heights,
            weights: |_, r, out| {
                out[..r.len()].fill([255, 0, 0, 0]);
                r.len()
            },
            version: |_, _, _| 0,
            changed,
            numbers: |_, _, _, _, _| {},
            height_at: |_, _, _| None,
            edit: |_, _| Err("test ground".into()),
            coarse_heights: |w, r, _, out| heights(w, r, out),
        });
        world.insert_resource(GroundFaces {
            face_mm: |_| Some(FACE_MM),
        });
        Ok(())
    }

    /// The ground is part of the state a snapshot keeps, as real terrain's tiles are.
    fn save(&self, world: &World) -> Option<Vec<u8>> {
        let b = world.get_resource::<Strip>()?;
        let pending: Vec<[i64; 4]> = b
            .pending
            .iter()
            .map(|r| [r.x_mm, r.z_mm, r.width_mm, r.depth_mm])
            .collect();
        serde_json::to_vec(&(&b.boxes, pending)).ok()
    }

    fn load(&self, world: &mut World, bytes: &[u8]) -> engine_core::Result<()> {
        let (boxes, pending): (Vec<[i64; 5]>, Vec<[i64; 4]>) = serde_json::from_slice(bytes).unwrap();
        world.insert_resource(Strip {
            boxes,
            pending: pending
                .into_iter()
                .map(|r| GroundRect {
                    x_mm: r[0],
                    z_mm: r[1],
                    width_mm: r[2],
                    depth_mm: r[3],
                })
                .collect(),
        });
        Ok(())
    }
}

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(TestStrip),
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

/// A planet of radius 100 m whose surface follows the ground (`cap` cells a tick), an agent
/// from the top (+Y, face 2) to 30 degrees toward +X, and `rows` crowd rows round the top heading for the
/// bottom.
fn planet(cap: u32, rows: u32) -> Sim {
    let top = R + 30.0;
    let mut entities = vec![
        json!({ "id": PLANET, "name": "planet", "components": {
            "RoundWorld": { "radius_m": R, "face_cells": 5 },
            "NavSurface": { "radius": R, "resolution": 32, "max_grade": 1.0, "probe": 0.0,
                            "sea_level": 0.0, "clearance": 0.0 },
            "NavGround": { "cells_per_tick": cap, "cost_number": -1 },
            "Transform": tf(0.0, 0.0, 0.0) } }),
        json!({ "id": 20, "name": "walker", "components": {
            "NavAgent": { "surface": PLANET, "goal": { "x": top * 0.5, "y": top * 0.866, "z": 0.0 }, "active": true,
                "speed": 8.0, "acceleration": 20.0, "radius": 0.3, "height": 0.0,
                "arrive_distance": 2.0, "drive": "Direct" },
            "Transform": tf(0.0, top, 0.0) } }),
    ];
    if rows > 0 {
        entities.push(json!({ "id": CROWD, "name": "crowd", "components": { "Crowd": {
            "area": PLANET, "capacity": rows + 10, "arrive_distance": 20.0, "state": [],
            "goals": [ { "x": 0.0, "y": -top, "z": 0.0 } ],
            "kinds": [ { "name": "runner", "speed": 6.0, "radius": 0.3, "draw": null, "walk_clip": 0, "idle_clip": 0 } ] } } }));
        entities.push(
            json!({ "id": 101, "name": "spawn", "components": { "CrowdSpawn": {
            "crowd": CROWD, "count": rows, "per_tick": 500, "at": { "x": 0.0, "y": top, "z": 0.0 },
            "spread": 12.0, "goal": 0, "kind": 0, "tag": 1 } } }),
        );
    }
    let scene = json!({
        "format": "marionette.scene", "version": 1, "entities": entities,
        "resources": { "FixedStep": { "dt": 0.016666668 } }
    });
    Sim::with_modules(
        &scene.to_string(),
        Some("round-ground.scene.json"),
        1,
        modules(),
        std::env::temp_dir(),
    )
    .unwrap()
}

/// The seam's ground under a surface point, as distance from the centre (the test's own map).
fn ground_r(b: &Strip, p: [f32; 3]) -> f64 {
    let sphere = Sphere::new(f64::from(R), FACE_MM as f64 / 1000.0);
    let (f, s, t) = sphere.locate(p.map(f64::from));
    let mm = |m: f64| ((m * 1000.0).round() as i64).clamp(0, FACE_MM - 1);
    let h = height_at(b, f as i64 * FACE_MM + mm(s), mm(t));
    f64::from(R) + h as f64 / 1000.0
}

fn put(s: &mut Sim, q: [i64; 5]) {
    let mut b = s.world.resource_mut::<Strip>();
    b.boxes.push(q);
    b.pending.push(GroundRect {
        x_mm: q[0],
        z_mm: q[2],
        width_mm: q[1] - q[0],
        depth_mm: q[3] - q[2],
    });
}

fn agent(s: &mut Sim) -> (NavStatus, [f32; 3]) {
    let mut q = s.world.query::<(&SceneId, &NavAgentState, &Transform)>();
    let (_, st, t) = q.iter(&s.world).find(|(i, _, _)| i.0 == 20).unwrap();
    (st.status, [t.translation.x, t.translation.y, t.translation.z])
}

fn norm3(p: [f32; 3]) -> f64 {
    p.iter()
        .map(|v| f64::from(*v) * f64::from(*v))
        .sum::<f64>()
        .sqrt()
}

/// Face 2 (+Y) is strip columns 2 * FACE_MM to 3 * FACE_MM; its middle is the planet's top.
const TOP_X: i64 = 2 * FACE_MM + FACE_MM / 2;
const TOP_Z: i64 = FACE_MM / 2;

#[test]
fn every_cell_stands_on_the_seams_ground() {
    let mut s = planet(0, 0);
    // A plateau 12 m higher on the top face, set before the first read.
    s.world.resource_mut::<Strip>().boxes.push([
        TOP_X - 20_000,
        TOP_X + 20_000,
        TOP_Z - 20_000,
        TOP_Z + 20_000,
        42_000,
    ]);
    s.step();
    s.step();
    let strip = s.world.resource::<Strip>().clone();
    let nav = s.world.resource::<NavWorld>();
    let g = nav.grid(PLANET).unwrap();
    let mut plateau = 0;
    for c in 0..g.cells() {
        let d = g.centre[c];
        let want = ground_r(&strip, [d[0] * R, d[1] * R, d[2] * R]);
        let got = f64::from(g.height[c]);
        assert!((got - want).abs() < 2e-3, "cell {c}: {got} vs {want}");
        plateau += usize::from(want > f64::from(R) + 41.0);
    }
    assert!(plateau > 10, "the plateau holds {plateau} cells");
    // The plateau's sides rise 12 m over about one cell (5 m): too steep for a grade of 1.
    let edge = g.cell_of([20.5 / (R + 42.0), 1.0, 0.0]);
    let inner = g.cell_of([0.0, 1.0, 0.0]);
    assert!(g.weight(inner) > 0, "the plateau's top is walkable");
    let closed = (0..g.cells() as u32).filter(|&c| g.weight(c) == 0).count();
    assert!(closed > 0, "the plateau's sides are closed (cell {edge})");
}

#[test]
fn an_agent_walks_on_the_ground_not_the_sphere() {
    let mut s = planet(0, 0);
    let strip = s.world.resource::<Strip>().clone();
    for t in 0..900 {
        s.step();
        let (_, p) = agent(&mut s);
        if t > 2 {
            let want = ground_r(&strip, p);
            let got = norm3(p);
            // Half a cell of the grid (about 2.5 m) is the promise; flat ground meets it closely.
            assert!(
                (got - want).abs() < 0.05,
                "tick {t}: {got} above the centre, ground {want}"
            );
        }
    }
    let (st, p) = agent(&mut s);
    assert_eq!(st, NavStatus::Arrived, "at {p:?}");
}

#[test]
fn crowd_rows_stand_on_the_ground() {
    let mut s = planet(0, 300);
    let strip = s.world.resource::<Strip>().clone();
    for _ in 0..240 {
        s.step();
    }
    let rows = s
        .world
        .resource::<crowd::CrowdWorld>()
        .rows(CROWD)
        .unwrap_or_default()
        .to_vec();
    assert_eq!(rows.len(), 300);
    for r in &rows {
        let p = r.pos;
        let (got, want) = (norm3(p), ground_r(&strip, p));
        assert!((got - want).abs() < 0.05, "row at {p:?}: {got} vs ground {want}");
    }
}

#[test]
fn a_change_is_followed_a_capped_number_of_cells_a_tick_and_unloaded_ground_is_kept() {
    let mut s = planet(64, 0);
    s.step();
    s.step();
    // Raise a 30 m square on the top face by 5 m.
    put(
        &mut s,
        [
            TOP_X - 15_000,
            TOP_X + 15_000,
            TOP_Z - 15_000,
            TOP_Z + 15_000,
            35_000,
        ],
    );
    s.step();
    let waiting = s.world.resource::<NavWorld>().ground_waiting(PLANET).unwrap();
    assert!(waiting > 0, "cells wait after the first capped read");
    let mut ticks = 1;
    while s.world.resource::<NavWorld>().ground_waiting(PLANET) != Some(0) {
        s.step();
        ticks += 1;
        assert!(ticks < 200, "the change is read in time");
    }
    let top = {
        let nav = s.world.resource::<NavWorld>();
        let g = nav.grid(PLANET).unwrap();
        g.height[g.cell_of([0.0, 1.0, 0.0]) as usize]
    };
    assert!((top - (R + 35.0)).abs() < 2e-3, "{top}");
    // The tiles unload: the seam has no ground there any more, and the cells keep theirs.
    put(
        &mut s,
        [
            TOP_X - 15_000,
            TOP_X + 15_000,
            TOP_Z - 15_000,
            TOP_Z + 15_000,
            NO_GROUND,
        ],
    );
    for _ in 0..40 {
        s.step();
    }
    let nav = s.world.resource::<NavWorld>();
    let g = nav.grid(PLANET).unwrap();
    let c = g.cell_of([0.0, 1.0, 0.0]);
    assert!((g.height[c as usize] - (R + 35.0)).abs() < 2e-3);
    assert!(g.weight(c) > 0);
}

fn run(threads: usize, snapshot_at: Option<u32>) -> String {
    let mut s = planet(32, 200);
    s.world.insert_resource(Jobs::with_threads(threads));
    for t in 0..180 {
        if t == 20 {
            put(
                &mut s,
                [
                    TOP_X - 25_000,
                    TOP_X + 5_000,
                    TOP_Z - 5_000,
                    TOP_Z + 25_000,
                    38_000,
                ],
            );
        }
        if Some(t) == snapshot_at {
            let snap = s.save_state();
            assert!(s.world.resource::<NavWorld>().ground_waiting(PLANET).unwrap() > 0);
            s.restore(&snap).unwrap();
        }
        s.step();
    }
    s.state_hash()
}

#[test]
fn the_same_state_on_one_and_four_threads_and_after_a_snapshot() {
    let one = run(1, None);
    assert_eq!(one, run(4, None));
    assert_eq!(one, run(1, Some(21)));
}
