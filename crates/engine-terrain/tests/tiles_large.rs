//! The package's size proof (WLD-9): a 64 km by 64 km world of 256 m tiles (250 by 250,
//! 62,500 tiles, none of them on disk: noise), loaded by world cells around an anchor that
//! drives across it and digs as it goes, with physics. Resident memory stays under 1 GB and
//! the loaded tiles stay bounded by the anchor, not by the world. A release build drives
//! the whole diagonal (`cargo test --release -p engine-terrain --test tiles_large -- --nocapture`
//! prints the costs); a debug build, where a tick costs ten times as much, drives 6 km.
//! Alone in its test binary so the memory reading is its own.

use engine_core::Sim;
use engine_core::ground::{GroundAccess, GroundEdit, GroundEditMode};
use engine_core::scene::SceneId;
use engine_core::spatial::{BulkDrawContext, BulkDrawHooks};
use engine_terrain::tiles;
use std::sync::Arc;
use std::time::Instant;

const SCENE: &str = r#"{"format":"marionette.scene","version":1,
"resources":{
 "FixedStep":{"dt":0.016666668},
 "PhysicsSettings":{"mode":"Dim3","gravity":{"x":0.0,"y":-9.81,"z":0.0}},
 "WorldCells":{"folder":"cells","cell_m":256.0,"bands":[512.0],"lead":20,"per_tick":50}},
"entities":[
 {"id":1,"name":"ground","components":{
  "TerrainTiles":{"folder":"","tiles_x":250,"tiles_z":250,"tile_cells":256,"cell_mm":1000,"step_mm":10,
   "noise":{"kind":2,"seed":11,"wavelength_m":900.0,"amplitude_m":120.0,"octaves":5},
   "layers":[{"texture":"","color":{"r":0.3,"g":0.5,"b":0.2,"a":1.0},"roughness":0.9,"tiling_m":4.0,"numbers":[]}],
   "follow_cells":true,"loaded":[],"edited":[]},
  "Transform":{"translation":{"x":0.0,"y":0.0,"z":0.0},"rotation":{"x":0.0,"y":0.0,"z":0.0,"w":1.0},"scale":{"x":1.0,"y":1.0,"z":1.0}}}},
 {"id":2,"name":"rover","components":{"Position":{"x":300.0,"y":0.0,"z":300.0},"Velocity":{"x":250.0,"y":0.0,"z":250.0},"StreamAnchor":{"radius":512.0,"keep":128.0}}}
]}"#;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_terrain::TerrainModule),
        Box::new(engine_cells::CellsModule),
    ])
}

/// Resident memory of this process in bytes (Linux), or `None`.
fn rss() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = text.split_whitespace().nth(1)?.parse().ok()?;
    Some(pages * 4096)
}

fn rover(sim: &mut Sim) -> [f64; 2] {
    let mut q = sim.world.query::<(&SceneId, &engine_core::builtin::Position)>();
    let p = q
        .iter(&sim.world)
        .find(|(i, _)| i.0 == 2)
        .map(|(_, p)| *p)
        .unwrap();
    [f64::from(p.x), f64::from(p.z)]
}

#[test]
fn a_64_km_world_of_256_m_tiles_runs_with_a_moving_anchor_in_1_gb() {
    let dir = engine_host::temp_dir("tiles-64km").unwrap();
    let mut sim = Sim::with_modules(SCENE, None, 1, modules(), dir.path().to_path_buf()).unwrap();
    // 250 m/s along the diagonal: 252 s from corner to corner.
    let ticks: u64 = if cfg!(debug_assertions) { 1_400 } else { 15_000 };
    let (mut most, mut peak, mut digs, mut slowest) = (0usize, 0u64, 0usize, 0.0f64);
    let mut edit_ms = Vec::new();
    for t in 0..ticks {
        let start = Instant::now();
        sim.step();
        slowest = slowest.max(start.elapsed().as_secs_f64() * 1000.0);
        // Dig a hole of 64 by 64 cells (radius 32 m) beside the rover every 2 s.
        if t % 120 == 60 {
            let [x, z] = rover(&mut sim);
            let access = *sim.world.resource::<GroundAccess>();
            let e = GroundEdit {
                mode: GroundEditMode::Lower,
                x: x + 40.0,
                z: z - 40.0,
                radius: 32.0,
                amount: 300,
                layer: 0,
                height: 0,
            };
            let start = Instant::now();
            (access.edit)(&mut sim.world, &e).unwrap();
            edit_ms.push(start.elapsed().as_secs_f64() * 1000.0);
            digs += 1;
        }
        if t % 200 == 199 {
            let info = tiles::info(&sim.world, 1).unwrap();
            most = most.max(info.loaded);
            peak = peak.max(rss().unwrap_or(0));
        }
    }
    let info = tiles::info(&sim.world, 1).unwrap();
    let [x, _] = rover(&mut sim);
    // Idle ticks: the rover stops, so no cell changes.
    let e = {
        let mut q = sim.world.query::<(bevy_ecs::entity::Entity, &SceneId)>();
        q.iter(&sim.world).find(|(_, i)| i.0 == 2).unwrap().0
    };
    *sim.world.get_mut::<engine_core::builtin::Velocity>(e).unwrap() =
        engine_core::builtin::Velocity::default();
    sim.run(120);
    let start = Instant::now();
    sim.run(600);
    let idle_ms = start.elapsed().as_secs_f64() * 1000.0 / 600.0;
    // The draw hook over every loaded tile (both eyes ask once each).
    let hooks = sim.world.resource::<BulkDrawHooks>().clone();
    let ctx = BulkDrawContext {
        alpha: 1.0,
        eye: Some([x as f32, 200.0, x as f32]),
        forward: Some([1.0, 0.0, 0.0]),
    };
    let mut out = Vec::new();
    let start = Instant::now();
    for _ in 0..2 {
        out.clear();
        for h in &hooks.0 {
            h(&sim.world, &ctx, &mut out);
        }
    }
    let draw_ms = start.elapsed().as_secs_f64() * 1000.0;
    edit_ms.sort_by(f64::total_cmp);
    let median = edit_ms.get(edit_ms.len() / 2).copied().unwrap_or(0.0);
    println!(
        "drove to x {x:.0} m; most tiles loaded {most}; peak resident {} MiB; {digs} digs, edit median {median:.3} ms; \
         slowest tick {slowest:.1} ms; idle tick {idle_ms:.3} ms; draw hook, two views, {} chunks: {draw_ms:.3} ms; edited tiles {}",
        peak >> 20,
        out.len(),
        info.edited_tiles
    );
    assert!(x > if cfg!(debug_assertions) { 5_000.0 } else { 60_000.0 }, "{x}");
    // One anchor of reach 640 m touches at most 7 by 7 cells of 256 m, each one tile.
    assert!(most <= 49, "{most}");
    assert!(info.edited_tiles >= digs, "{} {digs}", info.edited_tiles);
    if peak > 0 {
        assert!(peak < 1 << 30, "resident {} MiB", peak >> 20);
    }
}
