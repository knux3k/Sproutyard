//! Fine water over ground that streams (decision 0962): when the ground under an open fine
//! tile unloads, the tile closes into the coarse sea, whose ground does not depend on what is
//! loaded, and it does not open again before the ground is back. A still sea stays still.

use engine_core::Sim;
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use serde_json::{Value, json};
use std::path::Path;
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

fn at(x: f32, z: f32) -> Value {
    json!({"translation": {"x": x, "y": 0.0, "z": z},
        "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0}, "scale": {"x": 1.0, "y": 1.0, "z": 1.0}})
}

/// 8 x 8 ground tiles of 64 m, the ones near an anchor loaded, under a sea of cells of
/// `cell_mm` with fine tiles of cells an eighth of that round a focus. `noise` metres of
/// hills on the bed.
fn scene(noise: f32, cell_mm: u32) -> String {
    json!({"format": "marionette.scene", "version": 1,
    "resources": {"FixedStep": {"dt": 1.0 / 60.0},
        "PhysicsSettings": {"mode": "Dim3", "gravity": {"x": 0.0, "y": 0.0, "z": 0.0}},
        "WorldCells": {"folder": "cells", "cell_m": 64.0, "bands": [100.0], "lead": 2, "per_tick": 50}},
    "entities": [
        {"id": 1, "components": {"Transform": at(0.0, 0.0), "TerrainTiles": {
            "folder": "", "tiles_x": 8, "tiles_z": 8, "tile_cells": 64, "cell_mm": 1000, "step_mm": 5,
            "noise": {"kind": 1, "seed": 7, "wavelength_m": 60.0, "amplitude_m": noise, "octaves": 3},
            "layers": [], "follow_cells": true, "loaded": [], "edited": []}}},
        {"id": 2, "components": {"Transform": at(0.0, 0.0),
            "FluidField": {"types": "", "cells": {"x": 512_000 / cell_mm, "z": 512_000 / cell_mm},
            "cell_mm": cell_mm, "layers": 1, "ground": {"Ground": {"detail": 1}}, "edges": "Closed",
            "every": 4, "chunks": []},
            "FluidFine": {"ratio": 8, "tile_cells": 16, "radius": 10.0, "keep_ticks": 600, "tiles": []}}},
        {"id": 3, "components": {"Transform": at(100.0, 100.0), "StreamAnchor": {"radius": 40.0, "keep": 8.0}}},
        {"id": 4, "components": {"Transform": at(100.0, 100.0), "FluidFocus": {"field": 2, "radius": 10.0}}}
    ]})
    .to_string()
}

fn go(s: &mut Sim, id: u64, x: f32, z: f32) {
    let mut q = s.world.query::<(&SceneId, &mut Transform)>();
    for (i, mut t) in q.iter_mut(&mut s.world) {
        if i.0 == id {
            t.translation.x = x;
            t.translation.z = z;
        }
    }
}

/// Lowest and highest water surface on a 2 m grid within `r` metres of the focus.
fn surfaces(s: &Sim, r: f32) -> (f32, f32) {
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for j in 0..40 {
        for i in 0..40 {
            let (x, z) = (60.3 + i as f32 * 2.0, 60.3 + j as f32 * 2.0);
            if (x - 100.0).hypot(z - 100.0) > r {
                continue;
            }
            let y = engine_fluid::sample(&s.world, None, x, z).unwrap().surface;
            (lo, hi) = (lo.min(y), hi.max(y));
        }
    }
    (lo, hi)
}

fn tiles_open(s: &Sim) -> usize {
    engine_fluid::summary(&s.world, None).unwrap().tiles.len()
}

fn total(s: &Sim) -> u64 {
    let all = engine_fluid::volume(&s.world, None, engine_fluid::Region::All, None).unwrap();
    all.iter().map(|v| v.1).sum()
}

/// A sea 40 m up, at rest, with fine tiles open over loaded ground.
fn sea(noise: f32, cell_mm: u32, dir: &Path) -> Sim {
    let mut s = Sim::with_modules(&scene(noise, cell_mm), None, 1, modules(), dir.to_path_buf()).unwrap();
    s.run(10);
    engine_fluid::fill_level(&mut s.world, None, "water", engine_fluid::Region::All, 40.0).unwrap();
    s.run(200);
    s
}

#[test]
fn a_still_sea_stays_still_when_the_ground_under_its_fine_tiles_unloads() {
    let dir = engine_host::temp_dir("fine-streams").unwrap();
    // On a flat bed nothing moves at all; over hills the coarse bed differs a little from the
    // fine one, as whenever a tile closes.
    for (noise, near) in [(0.0, 0.001), (12.0, 0.1)] {
        let mut s = sea(noise, 4000, dir.path());
        let (open, held) = (tiles_open(&s), total(&s));
        assert!(open > 0);
        let calm = |s: &Sim, what: &str| {
            let (lo, hi) = surfaces(s, 60.0);
            assert!(
                lo > 40.0 - near && hi < 40.0 + near,
                "{what}, tick {}, hills of {noise} m: {lo} to {hi}",
                s.tick()
            );
            assert_eq!(total(s), held);
        };
        go(&mut s, 3, 400.0, 400.0);
        for _ in 0..200 {
            s.run(2);
            calm(&s, "ground gone");
        }
        // The focus is still there: its tiles wait for their ground, then open again.
        assert_eq!(tiles_open(&s), 0);
        go(&mut s, 3, 100.0, 100.0);
        for _ in 0..200 {
            s.run(2);
            calm(&s, "ground back");
        }
        assert_eq!(tiles_open(&s), open);
    }
}

/// Coarse cells finer than the ground answers unloaded (4 m here) lose their ground too: the
/// water on them is held where it is, and is a still sea again when the ground is back.
#[test]
fn a_sea_whose_coarse_ground_unloads_is_held() {
    let dir = engine_host::temp_dir("fine-streams-coarse").unwrap();
    let mut s = sea(12.0, 2000, dir.path());
    let held = total(&s);
    go(&mut s, 3, 400.0, 400.0);
    s.run(400);
    assert_eq!(total(&s), held);
    go(&mut s, 3, 100.0, 100.0);
    s.run(20);
    for _ in 0..200 {
        s.run(2);
        // Within the anchor's reach: further out some ground was never loaded.
        let (lo, hi) = surfaces(&s, 36.0);
        assert!(lo > 39.9 && hi < 40.1, "tick {}: {lo} to {hi}", s.tick());
    }
    assert_eq!(total(&s), held);
}

#[test]
fn unloading_ground_gives_the_same_bytes_on_any_thread_count_and_after_a_load() {
    let dir = engine_host::temp_dir("fine-streams-same").unwrap();
    let run = |threads: usize, reload: bool| {
        let mut s = sea(12.0, 4000, dir.path());
        s.world.insert_resource(engine_jobs::Jobs::with_threads(threads));
        engine_fluid::add(
            &mut s.world,
            None,
            "water",
            engine_fluid::Region::Circle {
                x: 90.0,
                z: 100.0,
                r: 3.0,
            },
            50_000_000,
        )
        .unwrap();
        go(&mut s, 3, 400.0, 400.0);
        // Tick 252: a load restarts the clock, and the coarse grid steps every 4th tick.
        s.run(42);
        if reload {
            let text = s.snapshot().to_text();
            s = Sim::with_modules(&text, None, 1, modules(), dir.path().to_path_buf()).unwrap();
        }
        s.run(100);
        go(&mut s, 3, 100.0, 100.0);
        s.run(100);
        s.snapshot().to_text()
    };
    let one = run(1, false);
    assert!(one == run(4, false), "threads");
    assert!(one == run(1, true), "a load");
}
