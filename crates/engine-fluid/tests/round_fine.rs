//! Fine water on a round world (package PHY-18, decision 0599): fine tiles over a round
//! field's face strip, joined across face edges and at a cube corner through the core edge
//! table. Water poured at an edge settles level over both faces at fine scale; at a corner over
//! three; tiles open and close across an edge with the ledger exact; the bytes are the same on
//! 1 and 4 threads and after a save; gases stay refused.

use engine_core::Sim;
use engine_core::round::{EdgeTable, FACES, Sphere};
use engine_fluid::{Region, summary};
use engine_jobs::Jobs;
use std::path::Path;
use std::sync::Arc;

/// Coarse cells a face side, metres a cell (the radius makes a face side a quarter circle).
const N: usize = 32;
const CELL_M: f64 = 1.0;
/// Fine cells per coarse cell and per tile side: tiles of 2 x 2 coarse cells, 16 a face side.
const RATIO: u32 = 4;
const TILE: u32 = 8;
const TILES_A_FACE: usize = N / (TILE / RATIO) as usize;
const HIGH: f64 = 5.0;

fn radius() -> f64 {
    N as f64 * CELL_M / std::f64::consts::FRAC_PI_2
}

fn sphere() -> Sphere {
    Sphere::new(radius(), N as f64 * CELL_M)
}

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_fluid::FluidModule),
    ])
}

/// Ground image over the strip, one pixel a coarse cell: walls but `low` (face, i, j) at 0.
fn ground_png(dir: &Path, low: &[(usize, i64, i64)]) {
    let (w, h) = (6 * N, N);
    let mut rgba = vec![255u8; w * h * 4];
    for &(f, i, j) in low {
        let k = (j as usize * w + f * N + i as usize) * 4;
        rgba[k] = 0;
    }
    std::fs::write(
        dir.join("ground.png"),
        engine_assets::encode_png(w as u32, h as u32, &rgba),
    )
    .unwrap();
}

fn transform(p: [f64; 3]) -> String {
    format!(
        r#""Transform":{{"translation":{{"x":{},"y":{},"z":{}}},"rotation":{{"x":0.0,"y":0.0,"z":0.0,"w":1.0}},"scale":{{"x":1.0,"y":1.0,"z":1.0}}}}"#,
        p[0] as f32, p[1] as f32, p[2] as f32
    )
}

/// The round field with fine tiles, and a focus at `focus` (a world point) of radius 6 m.
fn scene(focus: [f64; 3], air: bool) -> String {
    let air = if air {
        r#","FluidAir":{"gases":[],"chunks":[]}"#
    } else {
        ""
    };
    format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[{{"id":1,"components":{{"RoundWorld":{{"radius_m":{r},"face_cells":{N}}},"FluidField":{{"types":"","cells":{{"x":{x},"z":{N}}},"cell_mm":{c},"layers":1,"ground":{{"Image":{{"image":"ground.png","low":0.0,"high":{HIGH}}}}},"edges":"Closed","every":1,"chunks":[]}},"FluidFine":{{"ratio":{RATIO},"tile_cells":{TILE},"radius":6.0,"keep_ticks":20,"tiles":[]}}{air}}}}},{{"id":2,"components":{{"FluidFocus":{{"field":1,"radius":6.0}},{t}}}}}]}}"#,
        r = radius() as f32,
        x = 6 * N,
        c = (CELL_M * 1000.0) as u32,
        t = transform(focus),
    )
}

fn sim(text: &str, dir: &Path, threads: usize) -> Sim {
    let mut s = Sim::with_modules(text, Some("test.scene.json"), 1, modules(), dir.to_path_buf()).unwrap();
    s.world.insert_resource(Jobs::with_threads(threads));
    s
}

/// Strip metres of a point (`s`, `t` metres) on face `f`.
fn strip_at(f: usize, s: f64, t: f64) -> (f32, f32) {
    ((f as f64 * N as f64 * CELL_M + s) as f32, t as f32)
}

/// Coarse cells within `r` steps of `start`, walking the faces through the edge table.
fn around(start: (usize, i64, i64), r: usize) -> Vec<(usize, i64, i64)> {
    let t = EdgeTable::new(N as i64);
    let mut seen = vec![start];
    let mut ring = vec![start];
    for _ in 0..r {
        let mut next = Vec::new();
        for &(f, i, j) in &ring {
            for d in 0..4 {
                let (g, a, b, _) = t.step(f, i, j, d);
                if !seen.contains(&(g, a, b)) {
                    seen.push((g, a, b));
                    next.push((g, a, b));
                }
            }
        }
        ring = next;
    }
    seen
}

/// Faces of the open tiles, read from their saved strings.
fn open_faces(s: &mut Sim) -> Vec<usize> {
    // The tile strings are written into the component when the world is read as a scene.
    let _ = s.snapshot();
    let mut q = s.world.query::<&engine_fluid::fine::FluidFine>();
    let mut faces: Vec<usize> = q
        .iter(&s.world)
        .flat_map(|f| f.tiles.iter())
        .filter_map(|t| t.split(',').next()?.parse::<usize>().ok())
        .map(|tx| tx / TILES_A_FACE)
        .collect();
    faces.sort_unstable();
    faces.dedup();
    faces
}

fn move_focus(s: &mut Sim, p: [f64; 3]) {
    let mut q = s
        .world
        .query::<(&engine_core::scene::SceneId, &mut engine_core::spatial::Transform)>();
    for (i, mut t) in q.iter_mut(&mut s.world) {
        if i.0 == 2 {
            t.translation.x = p[0] as f32;
            t.translation.y = p[1] as f32;
            t.translation.z = p[2] as f32;
        }
    }
}

/// Surface heights over the fine cells of the basin cells (four sample points a cell).
fn surfaces(s: &Sim, cells: &[(usize, i64, i64)]) -> Vec<(usize, f32)> {
    let mut v = Vec::new();
    for &(f, i, j) in cells {
        for (a, b) in [(0.125, 0.125), (0.875, 0.125), (0.125, 0.875), (0.875, 0.875)] {
            let (x, z) = strip_at(f, (i as f64 + a) * CELL_M, (j as f64 + b) * CELL_M);
            v.push((f, engine_fluid::sample(&s.world, None, x, z).unwrap().surface));
        }
    }
    v
}

fn spread(surf: &[(usize, f32)]) -> (f32, f32) {
    let lo = surf.iter().map(|s| s.1).fold(f32::MAX, f32::min);
    let hi = surf.iter().map(|s| s.1).fold(f32::MIN, f32::max);
    (lo, hi)
}

/// Pours `cm3` into the fine cell at (`s`, `t`) metres on face `f` once its tile is open, and
/// steps `ticks`, checking the ledger.
fn pour_and_settle(s: &mut Sim, f: usize, at: (f64, f64), cm3: u64, ticks: usize) {
    s.step();
    let (x, z) = strip_at(f, at.0, at.1);
    engine_fluid::add(&mut s.world, None, "water", Region::Circle { x, z, r: 0.0 }, cm3).unwrap();
    for t in 0..ticks {
        s.step();
        if t % 100 == 0 {
            assert!(summary(&s.world, None).unwrap().conserved, "tick {t}");
        }
    }
}

#[test]
fn water_poured_on_a_face_edge_spreads_level_over_both_faces_at_fine_scale() {
    let tmp = engine_host::temp_dir("round-fine-edge").unwrap();
    // A basin cut across face 0's +t edge (onto the +Y face, a quarter turn).
    let cells = around((0, 16, (N - 1) as i64), 3);
    ground_png(tmp.path(), &cells);
    let faces: Vec<usize> = (0..FACES).filter(|f| cells.iter().any(|c| c.0 == *f)).collect();
    assert_eq!(faces.len(), 2, "{faces:?}");
    let focus = sphere().point_at(0, 16.5, N as f64 - 0.5, 0.0);
    let mut s = sim(&scene(focus, false), tmp.path(), 4);
    pour_and_settle(&mut s, 0, (16.4, N as f64 - 2.6), 3_000_000, 3000);
    assert_eq!(open_faces(&mut s), faces, "tiles open on both sides of the edge");
    let sum = summary(&s.world, None).unwrap();
    assert!(sum.conserved);
    assert_eq!(sum.types[0].stored, 3_000_000);
    let surf = surfaces(&s, &cells);
    let (lo, hi) = spread(&surf);
    // 3 m3 over 25 cells of 1 m2: about 0.12 m deep.
    assert!(lo > 0.08, "{surf:?}");
    assert!(hi - lo < 0.003, "level within 3 mm over both faces: {lo} to {hi}");
}

#[test]
fn water_poured_at_a_cube_corner_settles_over_three_faces() {
    let tmp = engine_host::temp_dir("round-fine-corner").unwrap();
    let corner = (0, (N - 1) as i64, (N - 1) as i64);
    let cells = around(corner, 3);
    ground_png(tmp.path(), &cells);
    let faces: Vec<usize> = (0..FACES).filter(|f| cells.iter().any(|c| c.0 == *f)).collect();
    assert_eq!(faces.len(), 3, "{faces:?}");
    let side = N as f64 * CELL_M;
    let focus = sphere().point_at(0, side - 0.5, side - 0.5, 0.0);
    let mut s = sim(&scene(focus, false), tmp.path(), 4);
    pour_and_settle(&mut s, 0, (side - 0.6, side - 0.6), 2_000_000, 3000);
    assert_eq!(open_faces(&mut s), faces);
    let sum = summary(&s.world, None).unwrap();
    assert!(sum.conserved);
    assert_eq!(sum.types[0].stored, 2_000_000);
    let surf = surfaces(&s, &cells);
    let (lo, hi) = spread(&surf);
    assert!(lo > 0.05, "{surf:?}");
    assert!(
        hi - lo < 0.003,
        "level within 3 mm over three faces: {lo} to {hi}"
    );
}

#[test]
fn tiles_close_and_open_again_across_an_edge_with_the_ledger_exact() {
    let tmp = engine_host::temp_dir("round-fine-close").unwrap();
    let cells = around((0, 16, (N - 1) as i64), 3);
    ground_png(tmp.path(), &cells);
    let near = sphere().point_at(0, 16.5, N as f64 - 0.5, 0.0);
    let mut s = sim(&scene(near, false), tmp.path(), 2);
    pour_and_settle(&mut s, 0, (16.4, N as f64 - 2.6), 3_000_000, 1500);
    // The focus leaves for the far side of the world: the tiles close after `keep_ticks`.
    move_focus(&mut s, sphere().point_at(5, 16.0, 16.0, 0.0));
    for _ in 0..1500 {
        s.step();
    }
    let far: Vec<usize> = open_faces(&mut s);
    assert!(!far.contains(&0), "tiles near the edge closed: {far:?}");
    let sum = summary(&s.world, None).unwrap();
    assert!(sum.conserved);
    assert_eq!(sum.types[0].stored, 3_000_000);
    let (lo, hi) = spread(&surfaces(&s, &cells));
    assert!(hi - lo < 0.003, "coarse level after closing: {lo} to {hi}");
    // Back again: the tiles open over the water and it stays level, exact.
    move_focus(&mut s, near);
    for _ in 0..1500 {
        s.step();
    }
    assert!(open_faces(&mut s).contains(&0));
    let sum = summary(&s.world, None).unwrap();
    assert!(sum.conserved);
    assert_eq!(sum.types[0].stored, 3_000_000);
    let (lo, hi) = spread(&surfaces(&s, &cells));
    assert!(hi - lo < 0.003, "fine level after opening again: {lo} to {hi}");
}

#[test]
fn round_fine_tiles_hash_alike_on_any_thread_count_and_after_a_save() {
    let tmp = engine_host::temp_dir("round-fine-hash").unwrap();
    let cells = around((0, 16, (N - 1) as i64), 3);
    ground_png(tmp.path(), &cells);
    let focus = sphere().point_at(0, 16.5, N as f64 - 0.5, 0.0);
    let text = scene(focus, false);
    let (mut a, mut b) = (sim(&text, tmp.path(), 1), sim(&text, tmp.path(), 4));
    for s in [&mut a, &mut b] {
        s.step();
        let (x, z) = strip_at(0, 16.4, N as f64 - 1.4);
        engine_fluid::add(
            &mut s.world,
            None,
            "water",
            Region::Circle { x, z, r: 1.0 },
            2_000_000,
        )
        .unwrap();
    }
    for _ in 0..150 {
        a.step();
        b.step();
    }
    assert_eq!(a.state_hash(), b.state_hash());
    let saved = a.snapshot().to_text();
    let mut c = sim(&saved, tmp.path(), 2);
    for _ in 0..150 {
        a.step();
        c.step();
    }
    assert_eq!(a.snapshot().to_text(), c.snapshot().to_text());
}

#[test]
fn gases_on_a_round_world_are_refused_with_their_own_message() {
    let tmp = engine_host::temp_dir("round-fine-air").unwrap();
    ground_png(tmp.path(), &around((0, 16, 16), 2));
    let text = scene(sphere().point_at(0, 16.0, 16.0, 0.0), true);
    let msg = match Sim::with_modules(
        &text,
        Some("test.scene.json"),
        1,
        modules(),
        tmp.path().to_path_buf(),
    ) {
        Ok(s) => format!(
            "{:?}",
            s.world
                .get_resource::<engine_core::EventLog>()
                .map(|l| l.since(0).collect::<Vec<_>>())
        ),
        Err(e) => e.to_string(),
    };
    assert!(
        msg.contains("gases (`FluidAir`) are not built for round worlds"),
        "{msg}"
    );
    assert!(!msg.contains("fine tiles"), "{msg}");
}

/// Fine step cost: the same basin, pour and focus in a face's middle on a flat field, in a
/// face's middle on the round field, and across a face edge on the round field, each also
/// without fine tiles; the fine tiles' share is the difference. Release only:
/// `cargo test --release -p engine-fluid --test round_fine -- --ignored --nocapture`.
#[test]
#[ignore]
fn fine_tiles_on_an_edge_cost_about_what_flat_ones_do() {
    let mid = (0, 16, 16);
    let edge = (0, 16, (N - 1) as i64);
    let runs = [
        ("flat, mid face", mid, false),
        ("round, mid face", mid, true),
        ("round, on an edge", edge, true),
    ];
    let mut sims = Vec::new();
    let mut dirs = Vec::new();
    for fine in [true, false] {
        for (_, at, round) in runs {
            let tmp = engine_host::temp_dir("round-fine-cost").unwrap();
            ground_png(tmp.path(), &around(at, 3));
            let (s0, t0) = (at.1 as f64 + 0.5, at.2 as f64 + 0.5);
            let p = sphere().point_at(0, s0, t0, 0.0);
            let mut text = scene(p, false);
            if !fine {
                // No `FluidFine` and no focus: the coarse field alone.
                let a = text.find(r#","FluidFine""#).unwrap();
                let b = text[a..].find("}}").unwrap() + a + 1;
                text.replace_range(a..b, "");
                let a = text.find(r#",{"id":2"#).unwrap();
                text.replace_range(a..text.len() - 2, "");
            }
            if !round {
                text = text
                    .replacen(
                        &format!(
                            r#""RoundWorld":{{"radius_m":{},"face_cells":{N}}},"#,
                            radius() as f32
                        ),
                        "",
                        1,
                    )
                    .replacen(&transform(p), &transform([s0, 0.0, t0]), 1);
            }
            let mut s = sim(&text, tmp.path(), 1);
            pour_and_settle(&mut s, 0, (s0 - 0.1, t0 - 0.1), 3_000_000, 10);
            sims.push((s, strip_at(0, s0 - 0.1, t0 - 0.1)));
            dirs.push(tmp);
        }
    }
    // Turns taken in rotation, the best of each kept: a busy machine slows all alike.
    let mut ms = [f64::MAX; 6];
    for _ in 0..20 {
        for (k, (s, (x, z))) in sims.iter_mut().enumerate() {
            let clock = std::time::Instant::now();
            for _ in 0..100 {
                // A little more water every tick keeps every wet tile stepping.
                engine_fluid::add(
                    &mut s.world,
                    None,
                    "water",
                    Region::Circle { x: *x, z: *z, r: 0.0 },
                    500,
                )
                .unwrap();
                s.step();
            }
            ms[k] = ms[k].min(clock.elapsed().as_secs_f64() * 1e3 / 100.0);
        }
    }
    let mut share = [0.0; 3];
    for k in 0..3 {
        share[k] = ms[k] - ms[k + 3];
        let faces = open_faces(&mut sims[k].0);
        println!(
            "{}: {:.3} ms a tick, coarse alone {:.3}, fine tiles {:.3}, tiles on faces {faces:?}",
            runs[k].0,
            ms[k],
            ms[k + 3],
            share[k]
        );
    }
    println!(
        "fine tiles: round mid / flat {:.3}; round edge / flat {:.3}",
        share[1] / share[0],
        share[2] / share[0]
    );
}
