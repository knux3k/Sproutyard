//! Times the cell streaming hook alone, tick by tick: an anchor stands still, then walks.
//!
//! `cargo run --release -p engine-cells --example stream_ticks -- <still> <moving> [ahead]`
//! prints the median, 10th and 90th percentile time of one run of the hook while the anchor
//! stands still and while it walks, and a hash of the cell state after each phase. `ahead`
//! turns background reads on, as a windowed run has them. Under `valgrind --tool=dhat` two
//! runs with different tick counts give the allocations per tick.

use engine_cells::{CellView, CellsModule, WorldCellState};
use engine_core::Sim;
use engine_core::builtin::{Position, SimClock};
use engine_core::cells::CellStreamer;
use engine_core::module::Modules;
use engine_core::scene::SceneId;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

const CELL: f32 = 40.0;
const GRID: i32 = 30;

fn write_cells(dir: &Path) -> std::io::Result<()> {
    let folder = dir.join("cells");
    std::fs::create_dir_all(&folder)?;
    for x in 0..GRID {
        for z in 0..GRID {
            let (px, pz) = ((x as f32 + 0.5) * CELL, (z as f32 + 0.5) * CELL);
            let text = format!(
                r#"{{"format":"marionette.scene","version":1,"entities":[
                {{"id":1,"name":"rock","components":{{"Position":{{"x":{px},"y":0.0,"z":{pz}}}}}}},
                {{"id":2,"name":"tree","components":{{"Position":{{"x":{px},"y":1.0,"z":{pz}}}}}}}
                ]}}"#
            );
            std::fs::write(folder.join(format!("{x}_{z}.cell.json")), text)?;
        }
    }
    Ok(())
}

fn scene() -> String {
    let mid = GRID as f32 * CELL / 2.0;
    format!(
        r#"{{"format":"marionette.scene","version":1,
        "resources":{{"WorldCells":{{"folder":"cells","cell_m":{CELL},"bands":[100.0,300.0],"lead":2,"per_tick":500}}}},
        "entities":[{{"id":1,"name":"walker","components":{{
            "Position":{{"x":{mid},"y":0.0,"z":{mid}}},
            "StreamAnchor":{{"radius":200.0,"keep":50.0}}}}}}]}}"#
    )
}

fn walk(sim: &mut Sim, dx: f32) {
    let mut q = sim.world.query::<(&SceneId, &mut Position)>();
    for (id, mut p) in q.iter_mut(&mut sim.world) {
        if id.0 == 1 {
            p.x += dx;
        }
    }
}

/// One run of the hook with the clock one tick on; its time in microseconds.
fn tick(sim: &mut Sim, dir: &Path) -> f64 {
    if let Some(mut c) = sim.world.get_resource_mut::<SimClock>() {
        c.tick += 1;
    }
    let mut world = std::mem::take(&mut sim.world);
    let Some(run) = world.get_resource::<CellStreamer>().map(|s| s.0) else {
        sim.world = world;
        return 0.0;
    };
    let t = Instant::now();
    run(&mut world, sim.registry(), sim.modules(), dir);
    let us = t.elapsed().as_secs_f64() * 1e6;
    world.clear_trackers();
    sim.world = world;
    us
}

fn hash(sim: &Sim) -> String {
    let state = sim
        .world
        .get_resource::<WorldCellState>()
        .map(|s| format!("{s:?}"));
    let view = sim.world.get_resource::<CellView>().map(|v| format!("{v:?}"));
    let d = Sha256::digest(format!("{state:?}{view:?}").as_bytes());
    d.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn report(name: &str, mut t: Vec<f64>) {
    if t.is_empty() {
        return;
    }
    t.sort_by(f64::total_cmp);
    let at = |q: f64| t[((t.len() - 1) as f64 * q) as usize];
    println!(
        "{name}: ticks {} median {:.2} us p10 {:.2} p90 {:.2} max {:.2}",
        t.len(),
        at(0.5),
        at(0.1),
        at(0.9),
        at(1.0)
    );
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let still: usize = args.get(1).map_or(Ok(2000), |a| a.parse())?;
    let moving: usize = args.get(2).map_or(Ok(2000), |a| a.parse())?;
    engine_jobs::set_background_work(args.get(3).is_some_and(|a| a == "ahead"));
    let tmp = engine_host::temp_dir("cells-stream-ticks")?;
    let dir = tmp.path().to_path_buf();
    write_cells(&dir)?;
    let modules: Modules = Arc::new(vec![Box::new(CellsModule)]);
    let mut sim = Sim::with_modules(&scene(), None, 1, modules, dir.clone()).map_err(|e| format!("{e:?}"))?;
    // Warm up: every cell in reach live.
    for _ in 0..20 {
        sim.step();
    }
    let mut t = Vec::with_capacity(still);
    for _ in 0..still {
        t.push(tick(&mut sim, &dir));
    }
    report("still", t);
    println!("hash after still: {}", hash(&sim));
    let mut t = Vec::with_capacity(moving);
    for _ in 0..moving {
        walk(&mut sim, 0.25);
        t.push(tick(&mut sim, &dir));
    }
    report("moving", t);
    println!("hash after moving: {}", hash(&sim));
    Ok(())
}
