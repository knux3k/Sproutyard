//! World cells read ahead off the frame (decision 0373, the pending part of WLD-11): with
//! background work on, cell files are read and parsed before the tick that asks for them,
//! and the state hashes are the same as reading inside that tick, also when a file changes
//! after it was read ahead.
//!
//! One test in its own binary: background work is a process-wide switch, so nothing else may
//! run beside it.

use engine_cells::{CellCache, CellReader, CellStats, CellsModule, ReadResult, read_file};
use engine_core::Sim;
use engine_core::module::Modules;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const CELL: f32 = 100.0;
/// What one cell file costs a slow disk.
const SLOW_READ: Duration = Duration::from_millis(15);

fn cell_text(x: i32, z: i32, extra: bool) -> String {
    let (px, pz) = ((x as f32 + 0.5) * CELL, (z as f32 + 0.5) * CELL);
    let more = if extra {
        format!(r#",{{"id":3,"name":"crate","components":{{"Position":{{"x":{px},"y":2.0,"z":{pz}}}}}}}"#)
    } else {
        String::new()
    };
    format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[
        {{"id":1,"name":"rock","components":{{"Position":{{"x":{px},"y":0.0,"z":{pz}}}}}}},
        {{"id":2,"name":"mark","components":{{"Follow":{{"target":1,"gain":1.0}},"Position":{{"x":{px},"y":1.0,"z":{pz}}}}}}}{more}
        ]}}"#
    )
}

fn write_cells(dir: &Path, n: i32) {
    let folder = dir.join("cells");
    std::fs::create_dir_all(&folder).unwrap();
    for x in 0..n {
        for z in 0..n {
            std::fs::write(folder.join(format!("{x}_{z}.cell.json")), cell_text(x, z, false)).unwrap();
        }
    }
}

/// A walker going east at 40 m/s through a 12 by 12 world, loading within 150 m.
const SCENE: &str = r#"{"format":"marionette.scene","version":1,
    "resources":{"WorldCells":{"folder":"cells","cell_m":100.0,"bands":[100.0,300.0],"lead":4,"per_tick":3}},
    "entities":[{"id":1,"name":"walker","components":{
        "Position":{"x":50.0,"y":0.0,"z":550.0},
        "Velocity":{"x":40.0,"y":0.0,"z":2.0},
        "StreamAnchor":{"radius":150.0,"keep":50.0}}}]}"#;

fn slow_disk(path: &Path) -> ReadResult {
    std::thread::sleep(SLOW_READ);
    read_file(path)
}

struct Run {
    hashes: Vec<String>,
    stats: CellStats,
    /// The longest step after the first second (the first step reads the starting cells in
    /// the tick, and the ring around them is read in the background meanwhile), and the
    /// longest of those that read no cell file themselves.
    longest: Duration,
    longest_no_read: Duration,
    /// Cell files read in the first step.
    first_reads: u64,
}

/// Runs `ticks`, rewriting cell `change` with one more entity after tick `change_at`. With
/// `pace`, a step starts no sooner than that after the one before, as frames would.
fn run(dir: &Path, ticks: u64, change: (i32, i32), change_at: u64, pace: Option<Duration>) -> Run {
    let modules: Modules = Arc::new(vec![Box::new(CellsModule)]);
    let mut s = Sim::with_modules(SCENE, None, 1, modules, dir.to_path_buf()).unwrap();
    s.world.insert_resource(CellReader(slow_disk));
    let mut hashes = Vec::new();
    let mut longest = Duration::ZERO;
    let mut first_reads = 0;
    let mut in_tick = 0;
    let mut longest_no_read = Duration::ZERO;
    for t in 0..ticks {
        let start = Instant::now();
        s.step();
        let took = start.elapsed();
        if let Some(p) = pace {
            std::thread::sleep(p.saturating_sub(took));
        }
        let reads = s.world.resource::<CellCache>().stats.read_in_tick;
        if t == 0 {
            first_reads = reads;
        }
        if t >= 60 {
            longest = longest.max(took);
            // A step that read a file itself (the changed one, reading ahead) is left out.
            if reads == in_tick {
                longest_no_read = longest_no_read.max(took);
            }
        }
        in_tick = reads;
        if t == change_at {
            let file = dir
                .join("cells")
                .join(format!("{}_{}.cell.json", change.0, change.1));
            std::fs::write(file, cell_text(change.0, change.1, true)).unwrap();
        }
        if t % 20 == 0 {
            hashes.push(s.state_hash());
        }
    }
    hashes.push(s.state_hash());
    Run {
        hashes,
        stats: s.world.resource::<CellCache>().stats,
        longest,
        longest_no_read,
        first_reads,
    }
}

#[test]
fn reading_ahead_gives_the_same_hashes_and_keeps_the_disk_out_of_the_tick() {
    let ticks = 900;
    // Cell (4, 5) is one cell beyond reach from about tick 150 and is asked for at about
    // tick 300 (40 m/s, 60 ticks a second): rewritten at 240, after it was read ahead.
    let change = (4, 5);
    let change_at = 240;

    let inline_dir = engine_host::temp_dir("cells-ahead-inline").unwrap();
    write_cells(inline_dir.path(), 12);
    engine_jobs::set_background_work(false);
    let inline = run(inline_dir.path(), ticks, change, change_at, None);

    let ahead_dir = engine_host::temp_dir("cells-ahead-bg").unwrap();
    write_cells(ahead_dir.path(), 12);
    engine_jobs::set_background_work(true);
    // Steps 5 ms apart: three times faster than ticks at 60 a second, still giving the
    // background reads time, as frames do.
    let ahead = run(
        ahead_dir.path(),
        ticks,
        change,
        change_at,
        Some(Duration::from_millis(5)),
    );
    engine_jobs::set_background_work(false);

    eprintln!("inline: {:?}, longest step {:?}", inline.stats, inline.longest);
    eprintln!(
        "ahead:  {:?}, longest step {:?}, without an in-tick read {:?}",
        ahead.stats, ahead.longest, ahead.longest_no_read
    );
    assert_eq!(
        inline.hashes, ahead.hashes,
        "reading ahead must not change any state"
    );
    assert_eq!(
        inline.stats.ahead_started, 0,
        "no reading ahead without background work"
    );
    assert_eq!(inline.stats.read_ahead, 0);
    assert!(inline.stats.went_live >= 10, "{:?}", inline.stats);

    let s = ahead.stats;
    assert_eq!(s.went_live, inline.stats.went_live);
    // Only the starting cells are read in a tick (and the changed file, read again).
    let asked = s.read_ahead + s.read_in_tick;
    assert_eq!(asked, inline.stats.read_in_tick, "{s:?}");
    assert_eq!(s.ahead_stale, 1, "the rewritten file is read again: {s:?}");
    assert_eq!(s.read_in_tick, ahead.first_reads + s.ahead_stale, "{s:?}");
    assert!(s.read_ahead >= 20, "{s:?}");
    assert!(s.ahead_held <= 64, "{s:?}");
    // Paced like frames, the reads are done before the ticks that ask (a loaded machine may
    // still make a tick wait for one now and then).
    assert!(s.ahead_waits <= 2, "{s:?}");
    // Timing is printed, not asserted: a loaded machine may slow any step. The inline run
    // pays a whole slow read in every tick that asks for a cell; the run that reads ahead,
    // past its first second, only what is left of a read it had to wait for.
}
