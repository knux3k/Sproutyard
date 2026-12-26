//! What a coarse water field pays to read tiled ground it covers at load (decision 0898):
//! every tile not loaded answers from coarse samples made from its file.

use engine_core::Sim;
use serde_json::json;
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_terrain::TerrainModule),
        Box::new(engine_cells::CellsModule),
        Box::new(engine_fluid::FluidModule),
    ])
}

/// `n` x `n` tiles of 64 cells of 1 m, each with a file of gentle slopes, and a water field
/// of 4 m cells over all of them reading the ground at `detail` samples a side.
fn scene(dir: &std::path::Path, n: u32, detail: u32) -> String {
    let side = 65usize;
    let folder = dir.join("tiles");
    std::fs::create_dir_all(&folder).unwrap();
    for tz in 0..n {
        for tx in 0..n {
            let h: Vec<u16> = (0..side * side)
                .map(|k| ((k % side) as u32 * (tx + 1) + (k / side) as u32 * (tz + 2)) as u16 % 4000)
                .collect();
            std::fs::write(
                engine_terrain::tiles::tile_path(&folder, tx, tz),
                engine_terrain::tiles::encode_tile(side, &h, &vec![[255, 0, 0, 0]; side * side]),
            )
            .unwrap();
        }
    }
    let cells = n * 16;
    let at = json!({"translation": {"x": 0.0, "y": 0.0, "z": 0.0},
        "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0}, "scale": {"x": 1.0, "y": 1.0, "z": 1.0}});
    json!({"format": "marionette.scene", "version": 1,
    "resources": {"FixedStep": {"dt": 1.0 / 60.0},
        "PhysicsSettings": {"mode": "Dim3", "gravity": {"x": 0.0, "y": 0.0, "z": 0.0}}},
    "entities": [
        {"id": 1, "name": "ground", "components": {"Transform": at, "TerrainTiles": {
            "folder": "tiles", "tiles_x": n, "tiles_z": n, "tile_cells": 64, "cell_mm": 1000, "step_mm": 5,
            "noise": {"kind": 1, "seed": 7, "wavelength_m": 30.0, "amplitude_m": 12.0, "octaves": 3},
            "layers": [], "follow_cells": true, "loaded": [], "edited": []}}},
        {"id": 2, "name": "sea", "components": {"FluidField": {"types": "", "cells": {"x": cells, "z": cells},
            "cell_mm": 4000, "layers": 1, "ground": {"Ground": {"detail": detail}}, "edges": "Closed",
            "every": 4, "chunks": []}}}
    ]})
    .to_string()
}

/// Release only (`cargo test --release -p engine-terrain --test coarse_ground_cost -- --ignored
/// --nocapture`): load and first tick of 1,024 tiles under a 512 x 512 field, 4 threads.
#[test]
#[ignore]
fn a_wide_field_over_1024_tiles_loads_quickly() {
    let dir = engine_host::temp_dir("coarse-cost").unwrap();
    let text = scene(dir.path(), 32, 1);
    for run in 0..3 {
        let t = std::time::Instant::now();
        let mut s = Sim::with_modules(&text, None, 1, modules(), dir.path().to_path_buf()).unwrap();
        s.world.insert_resource(engine_jobs::Jobs::with_threads(4));
        let made = t.elapsed().as_secs_f64() * 1000.0;
        let t = std::time::Instant::now();
        s.step();
        let first = t.elapsed().as_secs_f64() * 1000.0;
        println!(
            "run {run}: scene made {made:.1} ms, first tick {first:.1} ms, hash {}",
            &s.state_hash()[..16]
        );
    }
}

/// Decision 0898: tiles read together on the pool, from their heights alone, give the bytes
/// of tiles read one by one, whole: pinned from before, on 1 and 4 threads. Water poured
/// over 8 x 8 tiles of files settles on their coarse ground.
#[test]
fn a_field_over_many_tiles_reads_the_same_ground_on_any_thread_count() {
    let dir = engine_host::temp_dir("coarse-same").unwrap();
    let text = scene(dir.path(), 8, 1);
    let run = |threads: usize| {
        let mut s = Sim::with_modules(&text, None, 1, modules(), dir.path().to_path_buf()).unwrap();
        s.world.insert_resource(engine_jobs::Jobs::with_threads(threads));
        s.step();
        engine_fluid::fill_level(&mut s.world, None, "water", engine_fluid::Region::All, 8.0).unwrap();
        s.run(60);
        s.state_hash()
    };
    let (a, b) = (run(1), run(4));
    assert_eq!(a, b);
    assert_eq!(
        a,
        "5e6583006af6474b6a3339f82e2ada56b1812944119f35a439b85f92486b69e6"
    );
}
