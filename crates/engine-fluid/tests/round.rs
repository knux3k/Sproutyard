//! Fluids on a round world (package PHY-15, decision 0607): one field over the six faces of
//! a sphere, joined at the edges through the core edge table. A lake poured across a face
//! edge settles level with the ledger exact; a river runs through a cube corner; the bytes
//! are the same on 1 and 4 threads and after a save.

use engine_core::Sim;
use engine_core::round::{EdgeTable, FACES, Sphere};
use engine_fluid::{Region, summary};
use engine_jobs::Jobs;
use std::path::Path;
use std::sync::Arc;

/// Cells a face side, metres a cell, and the radius whose quarter circle is a face side.
const N: usize = 32;
const CELL_M: f64 = 1.0;
fn radius() -> f64 {
    N as f64 * CELL_M / std::f64::consts::FRAC_PI_2
}
/// Highest ground in the image (metres): walls.
const HIGH: f64 = 5.0;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_fluid::FluidModule),
    ])
}

/// A ground image over the strip (one pixel a cell): walls everywhere but `low`, each
/// `(face, i, j, metres)`.
fn ground_png(dir: &Path, low: &[(usize, i64, i64, f64)]) {
    let (w, h) = (6 * N, N);
    let mut rgba = vec![255u8; w * h * 4];
    for &(f, i, j, m) in low {
        let x = f * N + i as usize;
        let k = (j as usize * w + x) * 4;
        rgba[k] = (m / HIGH * 255.0).round() as u8;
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

fn scene(extra: &str) -> String {
    let sep = if extra.is_empty() { "" } else { "," };
    format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[{{"id":1,"components":{{"RoundWorld":{{"radius_m":{r},"face_cells":{N}}},"FluidField":{{"types":"","cells":{{"x":{x},"z":{N}}},"cell_mm":{c},"layers":1,"ground":{{"Image":{{"image":"ground.png","low":0.0,"high":{HIGH}}}}},"edges":"Closed","every":1,"chunks":[]}}}}}}{sep}{extra}]}}"#,
        r = radius() as f32,
        x = 6 * N,
        c = (CELL_M * 1000.0) as u32,
    )
}

fn sim(text: &str, dir: &Path, threads: usize) -> Sim {
    let mut s = Sim::with_modules(text, Some("test.scene.json"), 1, modules(), dir.to_path_buf()).unwrap();
    s.world.insert_resource(Jobs::with_threads(threads));
    s
}

/// Strip metres of the centre of cell `(i, j)` of face `f`.
fn strip(f: usize, i: i64, j: i64) -> (f32, f32) {
    (
        ((f * N) as f64 + (i as f64 + 0.5) * CELL_M) as f32,
        ((j as f64 + 0.5) * CELL_M) as f32,
    )
}

/// Cells within `r` steps of `(f, i, j)`, walking the faces through the edge table.
fn around(t: &EdgeTable, start: (usize, i64, i64), r: usize) -> Vec<(usize, i64, i64)> {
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

/// A lake whose basin is cut across face 0's +t edge (onto the +Y face, a quarter turn).
fn lake(dir: &Path) -> Vec<(usize, i64, i64)> {
    let t = EdgeTable::new(N as i64);
    let cells = around(&t, (0, 16, (N - 1) as i64), 5);
    // The faces it reaches: face 0 and the face over its +t edge.
    let low: Vec<_> = cells.iter().map(|&(f, i, j)| (f, i, j, 0.0)).collect();
    ground_png(dir, &low);
    cells
}

#[test]
fn a_lake_poured_across_a_face_edge_settles_level_and_exact() {
    let tmp = engine_host::temp_dir("round-lake").unwrap();
    let cells = lake(tmp.path());
    let faces: Vec<usize> = (0..FACES).filter(|f| cells.iter().any(|c| c.0 == *f)).collect();
    assert_eq!(faces.len(), 2, "{faces:?}");
    let mut s = sim(&scene(""), tmp.path(), 4);
    // Poured on face 0, three cells from the edge.
    let (x, z) = strip(0, 16, (N - 3) as i64);
    engine_fluid::add(
        &mut s.world,
        None,
        "water",
        Region::Circle { x, z, r: 0.0 },
        9_000_000,
    )
    .unwrap();
    for t in 0..6000 {
        s.step();
        if t % 50 == 0 {
            assert!(summary(&s.world, None).unwrap().conserved, "tick {t}");
        }
    }
    let sum = summary(&s.world, None).unwrap();
    assert!(sum.conserved);
    assert_eq!(sum.types[0].stored, 9_000_000);
    // Every cell of the basin, on both faces, at one level.
    let surf: Vec<(usize, f32)> = cells
        .iter()
        .map(|&(f, i, j)| {
            let (x, z) = strip(f, i, j);
            (f, engine_fluid::sample(&s.world, None, x, z).unwrap().surface)
        })
        .collect();
    let lo = surf.iter().map(|s| s.1).fold(f32::MAX, f32::min);
    let hi = surf.iter().map(|s| s.1).fold(f32::MIN, f32::max);
    // 9 m3 over 61 cells of 1 m2: about 0.15 m deep.
    assert!(lo > 0.1, "{surf:?}");
    assert!(hi - lo < 0.002, "level within 2 mm: {lo} to {hi}");
    let other = faces.iter().find(|f| **f != 0).copied().unwrap();
    assert!(
        surf.iter().any(|s| s.0 == other && s.1 > 0.1),
        "water crossed onto face {other}"
    );
}

/// A channel along face 0's +t edge into its corner cell, across the corner onto the next
/// face and on: downhill from a source to a sink.
fn river(dir: &Path) -> Vec<(usize, i64, i64)> {
    let t = EdgeTable::new(N as i64);
    let mut path = vec![(0usize, 20i64, (N - 1) as i64)];
    let mut d = 0usize;
    for _ in 0..22 {
        let &(f, i, j) = path.last().unwrap();
        let (g, a, b, back) = t.step(f, i, j, d);
        if g != f {
            // Go on straight: away from the edge just crossed.
            d = back ^ 1;
        }
        path.push((g, a, b));
    }
    let len = path.len() as f64;
    let low: Vec<_> = path
        .iter()
        .enumerate()
        .map(|(k, &(f, i, j))| (f, i, j, 2.0 - 1.5 * k as f64 / len))
        .collect();
    ground_png(dir, &low);
    path
}

#[test]
fn a_river_runs_through_a_corner() {
    let tmp = engine_host::temp_dir("round-river").unwrap();
    let path = river(tmp.path());
    // It passes the corner cell of face 0.
    assert!(path.contains(&(0, (N - 1) as i64, (N - 1) as i64)));
    let end = *path.last().unwrap();
    assert_ne!(end.0, 0);
    let sp = Sphere::new(radius(), N as f64 * CELL_M);
    let at =
        |f: usize, i: i64, j: i64| sp.point_at(f, (i as f64 + 0.5) * CELL_M, (j as f64 + 0.5) * CELL_M, 0.0);
    let src = format!(
        r#"{{"id":2,"components":{{"FluidSource":{{"field":1,"kind":"water","rate":0.05,"radius":0.0}},{}}}}},{{"id":3,"components":{{"FluidSink":{{"field":1,"kind":"","rate":0.0,"radius":0.0}},{}}}}}"#,
        transform(at(path[0].0, path[0].1, path[0].2)),
        transform(at(end.0, end.1, end.2)),
    );
    let mut s = sim(&scene(&src), tmp.path(), 2);
    for t in 0..3000 {
        s.step();
        if t % 100 == 0 {
            assert!(summary(&s.world, None).unwrap().conserved, "tick {t}");
        }
    }
    let sum = summary(&s.world, None).unwrap();
    let w = &sum.types[0];
    assert!(sum.conserved);
    // Most of what came in has gone out at the far end.
    assert!(w.removed > w.added / 2, "{w:?}");
    // No water off the channel.
    let wet_off = (0..6 * N * N)
        .filter(|c| {
            let (x, z) = (c % (6 * N), c / (6 * N));
            let (f, i) = (x / N, (x % N) as i64);
            !path.contains(&(f, i, z as i64))
                && engine_fluid::sample(&s.world, None, x as f32 + 0.5, z as f32 + 0.5)
                    .is_some_and(|p| p.depth > 0.0)
        })
        .count();
    assert_eq!(wet_off, 0);
}

#[test]
fn a_river_through_a_corner_gives_the_same_bytes_with_dry_chunks_left_out() {
    let tmp = engine_host::temp_dir("round-river-awake").unwrap();
    let path = river(tmp.path());
    let end = *path.last().unwrap();
    let sp = Sphere::new(radius(), N as f64 * CELL_M);
    let at =
        |f: usize, i: i64, j: i64| sp.point_at(f, (i as f64 + 0.5) * CELL_M, (j as f64 + 0.5) * CELL_M, 0.0);
    let src = format!(
        r#"{{"id":2,"components":{{"FluidSource":{{"field":1,"kind":"water","rate":0.05,"radius":0.0}},{}}}}},{{"id":3,"components":{{"FluidSink":{{"field":1,"kind":"","rate":0.0,"radius":0.0}},{}}}}}"#,
        transform(at(path[0].0, path[0].1, path[0].2)),
        transform(at(end.0, end.1, end.2)),
    );
    let run = |always: bool| {
        let mut s = sim(&scene(&src), tmp.path(), 2);
        engine_fluid::set_always_awake(&mut s.world, always);
        for _ in 0..1500 {
            s.step();
        }
        let t = s.snapshot().to_text();
        let i = t.find("\"chunks\"").unwrap_or(0);
        let j = t.find("\"edges\"").unwrap_or(t.len());
        t[i..j].to_string()
    };
    assert_eq!(run(false), run(true));
}

#[test]
fn round_fields_hash_alike_on_any_thread_count_and_after_a_save() {
    let tmp = engine_host::temp_dir("round-hash").unwrap();
    lake(tmp.path());
    let (mut a, mut b) = (sim(&scene(""), tmp.path(), 1), sim(&scene(""), tmp.path(), 4));
    for s in [&mut a, &mut b] {
        let (x, z) = strip(0, 16, (N - 2) as i64);
        engine_fluid::add(
            &mut s.world,
            None,
            "water",
            Region::Circle { x, z, r: 2.0 },
            4_000_000,
        )
        .unwrap();
    }
    for _ in 0..200 {
        a.step();
        b.step();
    }
    assert_eq!(a.state_hash(), b.state_hash());
    let text = a.snapshot().to_text();
    let mut c = sim(&text, tmp.path(), 2);
    for _ in 0..200 {
        a.step();
        c.step();
    }
    assert_eq!(a.snapshot().to_text(), c.snapshot().to_text());
}

#[test]
fn a_round_field_that_does_not_fit_its_sphere_is_refused() {
    let tmp = engine_host::temp_dir("round-bad").unwrap();
    lake(tmp.path());
    let bad = scene("").replace(r#""cell_mm":1000"#, r#""cell_mm":1500"#);
    let e = Sim::with_modules(
        &bad,
        Some("test.scene.json"),
        1,
        modules(),
        tmp.path().to_path_buf(),
    );
    let text = match e {
        Ok(s) => format!(
            "{:?}",
            s.world
                .get_resource::<engine_core::EventLog>()
                .map(|l| l.since(0).count())
        ),
        Err(e) => e.to_string(),
    };
    assert!(text.contains("quarter great circle"), "{text}");
}
