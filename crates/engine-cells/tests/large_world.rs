//! The package's size proof (WLD-11): a 100 km world of 10,000 cells of 1 km, two anchors
//! walking apart from the middle for an hour of ticks (216,000 at 60 Hz) in a release build,
//! ten minutes (36,000) in a debug build, where a tick costs ten times as much and CI runs the
//! whole suite: `cargo test --release -p engine-cells --test large_world` is the hour. Loaded
//! cells, member entities and memory stay bounded by the anchors, not by the world; the same
//! input gives the same state. Alone in its test binary so the memory reading is its own.

use engine_cells::{CellCache, CellsModule, InCell, WorldCellState};
use engine_core::Sim;
use engine_core::module::Modules;
use std::path::Path;
use std::sync::Arc;

const CELLS: i32 = 100;
const CELL_M: f32 = 1000.0;
const PER_CELL: usize = 5;

fn write_world(dir: &Path) {
    let folder = dir.join("cells");
    std::fs::create_dir_all(&folder).unwrap();
    for x in 0..CELLS {
        for z in 0..CELLS {
            let mut ents = Vec::new();
            for i in 0..PER_CELL {
                let px = x as f32 * CELL_M + 100.0 + 150.0 * i as f32;
                let pz = z as f32 * CELL_M + 500.0;
                ents.push(format!(
                    r#"{{"id":{},"components":{{"Position":{{"x":{px},"y":0.0,"z":{pz}}}}}}}"#,
                    i + 1
                ));
            }
            let text = format!(
                r#"{{"format":"marionette.scene","version":1,"entities":[{}]}}"#,
                ents.join(",")
            );
            std::fs::write(folder.join(format!("{x}_{z}.cell.json")), text).unwrap();
        }
    }
}

const SCENE: &str = r#"{"format":"marionette.scene","version":1,
"resources":{"WorldCells":{"folder":"cells","cell_m":1000.0,"bands":[500.0,1500.0],"lead":30,"per_tick":50}},
"entities":[
 {"id":1,"name":"east","components":{"Position":{"x":50000.0,"y":0.0,"z":50000.0},"Velocity":{"x":13.0,"y":0.0,"z":1.0},"StreamAnchor":{"radius":1500.0,"keep":500.0}}},
 {"id":2,"name":"west","components":{"Position":{"x":49990.0,"y":0.0,"z":50000.0},"Velocity":{"x":-13.0,"y":0.0,"z":-1.0},"StreamAnchor":{"radius":1500.0,"keep":500.0}}}
]}"#;

/// Resident memory of this process in bytes (Linux), or `None`.
fn rss() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = text.split_whitespace().nth(1)?.parse().ok()?;
    Some(pages * 4096)
}

fn run(dir: &Path, ticks: u64) -> (String, Vec<(usize, usize, u64)>) {
    let modules: Modules = Arc::new(vec![Box::new(CellsModule)]);
    let mut sim = Sim::with_modules(SCENE, None, 1, modules, dir.to_path_buf()).unwrap();
    let mut samples = Vec::new();
    for t in 0..ticks {
        sim.step();
        if t % 21_600 == 21_599 || t + 1 == ticks {
            let st = sim.world.resource::<WorldCellState>().clone();
            let members = sim
                .world
                .try_query::<&InCell>()
                .map_or(0, |mut q| q.iter(&sim.world).count());
            assert!(st.stored.is_empty(), "nothing changed, so nothing is kept");
            // Two anchors each reach at most a 5 by 5 square of cells.
            assert!(st.live.len() + st.arriving.len() <= 50, "{}", st.live.len());
            assert!(members <= 50 * PER_CELL, "{members}");
            samples.push((st.live.len(), members, rss().unwrap_or(0)));
        }
    }
    let stats = sim.world.resource::<CellCache>().stats;
    assert!(
        ticks < 36_000 || stats.went_live > 60,
        "the anchors crossed many cells: {stats:?}"
    );
    assert!(
        stats.most_in_a_tick as usize <= 50.max(25 * PER_CELL),
        "{stats:?}"
    );
    (sim.state_hash(), samples)
}

#[test]
fn a_100_km_world_runs_an_hour_with_flat_memory() {
    let dir = engine_host::temp_dir("cells-100km").unwrap();
    write_world(dir.path());
    let ticks = if cfg!(debug_assertions) { 36_000 } else { 216_000 };
    let (_, samples) = run(dir.path(), ticks);
    println!("live cells, members, resident bytes every 6 minutes: {samples:?}");
    // Memory after the first sample against the end: flat within 8 MiB.
    let (first, last) = (samples[0].2, samples[samples.len() - 1].2);
    if first > 0 {
        assert!(last <= first + (8 << 20), "{samples:?}");
    }
    // The same input gives the same state.
    let (a, _) = run(dir.path(), 6_000);
    let (b, _) = run(dir.path(), 6_000);
    assert_eq!(a, b);
}
