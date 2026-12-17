//! Water drawn on round worlds (package WLD-20, decision 0653): a round field's surface is
//! bent onto the sphere, a face at a time. Where two faces meet (an edge, or a cube corner
//! where three do) their meshes put the same vertices at the same place while the water
//! flows, so no crack shows; still water lies at one radius with its normals pointing out;
//! the hook places each chunk where it lies and picks levels by the eye's distance; fine
//! tiles are bent the same way.

use engine_core::Sim;
use engine_core::mesh::GameMeshes;
use engine_core::spatial::{BulkDraw, BulkDrawContext, BulkDrawHooks};
use engine_fluid::Region;
use engine_fluid::draw::EASE_K;
use std::path::Path;
use std::sync::Arc;

/// Cells a face side (one chunk), metres a cell.
const N: usize = 32;
const CELL_M: f64 = 1.0;
const HIGH: f64 = 5.0;

fn radius() -> f64 {
    N as f64 * CELL_M / std::f64::consts::FRAC_PI_2
}

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_fluid::FluidModule),
    ])
}

/// Ground image over the strip, one pixel a cell: walls (5 m) but `low` (face, i, j) at 0.
fn ground_png(dir: &Path, low: &[(usize, usize, usize)]) {
    let (w, h) = (6 * N, N);
    let mut rgba = vec![255u8; w * h * 4];
    for &(f, i, j) in low {
        let k = (j * w + f * N + i) * 4;
        rgba[k] = 0;
    }
    std::fs::write(
        dir.join("ground.png"),
        engine_assets::encode_png(w as u32, h as u32, &rgba),
    )
    .unwrap();
}

/// A round field with a surface; `fine`: fine tiles round a focus at `focus`.
fn sim(dir: &Path, fine: Option<[f64; 3]>) -> Sim {
    let (tiles, focus) = match fine {
        Some(p) => (
            r#","FluidFine":{"ratio":4,"tile_cells":8,"radius":6.0,"keep_ticks":20,"tiles":[]}"#.to_string(),
            format!(
                r#",{{"id":2,"components":{{"FluidFocus":{{"field":1,"radius":6.0}},"Transform":{{"translation":{{"x":{},"y":{},"z":{}}},"rotation":{{"x":0.0,"y":0.0,"z":0.0,"w":1.0}},"scale":{{"x":1.0,"y":1.0,"z":1.0}}}}}}}}"#,
                p[0] as f32, p[1] as f32, p[2] as f32
            ),
        ),
        None => (String::new(), String::new()),
    };
    let text = format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[{{"id":1,"components":{{"RoundWorld":{{"radius_m":{r},"face_cells":{N}}},"FluidField":{{"types":"","cells":{{"x":{x},"z":{N}}},"cell_mm":{c},"layers":1,"ground":{{"Image":{{"image":"ground.png","low":0.0,"high":{HIGH}}}}},"edges":"Closed","every":1,"chunks":[]}},"FluidSurface":{{"roughness":0.1,"waves":0.3,"fade_m":1.0,"min_depth_mm":2,"chunks_per_tick":32}}{tiles}}}}}{focus}]}}"#,
        r = radius() as f32,
        x = 6 * N,
        c = (CELL_M * 1000.0) as u32,
    );
    Sim::with_modules(&text, Some("test.scene.json"), 1, modules(), dir.to_path_buf()).unwrap()
}

fn draws(s: &Sim, eye: Option<[f32; 3]>) -> Vec<BulkDraw> {
    let hooks = s.world.resource::<BulkDrawHooks>().clone();
    let ctx = BulkDrawContext {
        alpha: 1.0,
        eye,
        forward: None,
    };
    let mut out = Vec::new();
    for h in &hooks.0 {
        h(&s.world, &ctx, &mut out);
    }
    out
}

/// One drawn vertex: world position, unit normal, normal length, and which mesh it is in.
struct Vert {
    p: [f64; 3],
    n: [f64; 3],
    len: f64,
    mesh: usize,
}

/// Every vertex a triangle of what the hook draws uses (seen from `eye`), placed in the world.
fn drawn(s: &Sim, eye: Option<[f32; 3]>) -> Vec<Vert> {
    let meshes = s.world.resource::<GameMeshes>();
    let mut out = Vec::new();
    for (k, d) in draws(s, eye).iter().enumerate() {
        let m = meshes.get(d.asset.trim_start_matches("mesh:")).unwrap();
        let t = d.transforms[0];
        let mut used = vec![false; m.positions.len()];
        for i in &m.indices {
            used[*i as usize] = true;
        }
        for ((p, n), _) in m.positions.iter().zip(&m.normals).zip(&used).filter(|x| *x.1) {
            let n = n.map(f64::from);
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            out.push(Vert {
                p: [0, 1, 2].map(|i| f64::from(t[9 + i]) + f64::from(p[i])),
                n: n.map(|v| v / len),
                len,
                mesh: k,
            });
        }
    }
    out
}

fn norm(p: [f64; 3]) -> f64 {
    (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt()
}

/// Whether direction `p` is on a cube edge (its two largest components equal in size).
fn on_edge(p: [f64; 3]) -> bool {
    let mut a = p.map(f64::abs);
    a.sort_by(f64::total_cmp);
    (a[2] - a[1]) / a[2] < 1e-6
}

/// The largest gap between a vertex on a face edge and the vertex of another mesh in the same
/// direction from the centre (within a millimetre on the ground), over the edge vertices that
/// have one: where water lies on both sides they must be one point. An edge vertex with no
/// such vertex is where the water ends at the edge.
fn worst_edge_gap(v: &[Vert]) -> (f64, usize) {
    let mut worst = 0.0f64;
    let mut count = 0;
    let r = radius();
    for a in v.iter().filter(|a| on_edge(a.p)) {
        let da = a.p.map(|c| c / norm(a.p));
        let twin = v
            .iter()
            .filter(|b| b.mesh != a.mesh)
            .filter(|b| {
                let db = b.p.map(|c| c / norm(b.p));
                norm([0, 1, 2].map(|i| da[i] - db[i])) * r < 1e-3
            })
            .map(|b| norm([0, 1, 2].map(|i| a.p[i] - b.p[i])))
            .fold(f64::MAX, f64::min);
        if twin < f64::MAX {
            count += 1;
            worst = worst.max(twin);
        }
    }
    (worst, count)
}

/// Cells of a channel: along face 2's +s edge row 16 into the next face, and round the
/// cube corner of face 2's (+s, +t) corner, so water crosses an edge and a corner.
fn channel() -> Vec<(usize, usize, usize)> {
    let t = engine_core::round::EdgeTable::new(N as i64);
    let mut cells = Vec::new();
    // A band two cells wide from face 2's middle to its +s edge and on into the next face.
    let mut walk = |start: (usize, i64, i64), d: usize, len: usize| {
        let mut c = start;
        let mut dir = d;
        for _ in 0..len {
            cells.push((c.0, c.1 as usize, c.2 as usize));
            let (g, a, b, back) = t.step(c.0, c.1, c.2, dir);
            // Keep going straight across an edge: away from the side that looks back.
            if g != c.0 {
                dir = back ^ 1;
            }
            c = (g, a, b);
        }
    };
    walk((2, 16, 16), 0, 32);
    walk((2, 16, 17), 0, 32);
    // A pond at face 2's (+s, +t) corner, three cells a side on each of the three faces.
    for (f, i, j) in [(2usize, 29i64, 29i64)] {
        for a in 0..3 {
            for b in 0..3 {
                cells.push((f, (i + a) as usize, (j + b) as usize));
            }
        }
    }
    let corner: Vec<(usize, i64, i64)> = {
        let mut seen = vec![(2usize, 31i64, 31i64)];
        let mut ring = seen.clone();
        for _ in 0..3 {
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
    };
    cells.extend(corner.iter().map(|&(f, i, j)| (f, i as usize, j as usize)));
    cells.sort_unstable();
    cells.dedup();
    cells
}

#[test]
fn flowing_water_across_an_edge_and_a_corner_draws_without_a_crack() {
    let dir = engine_host::temp_dir("round-surface-flow").unwrap();
    let low = channel();
    ground_png(dir.path(), &low);
    let mut s = sim(dir.path(), None);
    s.step();
    // Pour at the channel's start and at the corner pond; look while it still runs.
    let at = |f: usize, i: f64, j: f64| ((f * N) as f32 + i as f32, j as f32);
    for (x, z) in [at(2, 16.5, 16.5), at(2, 30.5, 30.5)] {
        engine_fluid::add(
            &mut s.world,
            None,
            "water",
            Region::Circle { x, z, r: 0.0 },
            2_000_000_000,
        )
        .unwrap();
    }
    let faces = |v: &[Vert]| {
        let mut f: Vec<usize> = v
            .iter()
            .map(|x| {
                engine_core::round::Sphere::new(radius(), N as f64 * CELL_M)
                    .locate(x.p)
                    .0
            })
            .collect();
        f.sort_unstable();
        f.dedup();
        f
    };
    let mut checked = 0;
    for tick in 0..240 {
        s.step();
        if tick % 40 != 39 {
            continue;
        }
        let v = drawn(&s, None);
        assert!(
            faces(&v).len() >= 3,
            "water drawn on at least three faces by tick {tick}"
        );
        let (gap, n) = worst_edge_gap(&v);
        assert!(n > 0, "vertices on face edges at tick {tick}");
        assert!(
            gap < 1e-3,
            "edge vertex off its twin across the edge at tick {tick}: {gap} m"
        );
        checked += n;
    }
    assert!(checked > 100, "edge vertices checked: {checked}");
}

#[test]
fn still_water_lies_at_one_radius_with_its_normals_pointing_out() {
    let dir = engine_host::temp_dir("round-surface-still").unwrap();
    let all: Vec<(usize, usize, usize)> = (0..6)
        .flat_map(|f| (0..N).flat_map(move |j| (0..N).map(move |i| (f, i, j))))
        .collect();
    ground_png(dir.path(), &all);
    let mut s = sim(dir.path(), None);
    s.step();
    // One metre of water on every face (6 N^2 cells of 1 m2).
    let cm3 = (6 * N * N) as u64 * 1_000_000;
    engine_fluid::add(&mut s.world, None, "water", Region::All, cm3).unwrap();
    for _ in 0..120 {
        s.step();
    }
    let v = drawn(&s, None);
    let faces = draws(&s, None).len();
    assert_eq!(faces, 6, "one chunk mesh a face");
    let want = radius() + 1.0;
    let skirt = engine_fluid::draw::EDGE_SKIRT_M as f64;
    for x in &v {
        let r = norm(x.p);
        // The top, or a skirt hanging below a face edge.
        let off = (r - want).abs().min((r - (want - skirt)).abs());
        assert!(off < 2e-3, "vertex at radius {r}, water at {want}");
        let up = x.p.map(|c| c / r);
        let dot: f64 = (0..3).map(|i| up[i] * x.n[i]).sum();
        assert!(dot > 0.999, "normal leans {dot} from straight up");
        assert!(
            (x.len - f64::from(EASE_K)).abs() < 1e-3,
            "still: no easing, {}",
            x.len
        );
    }
    let (gap, n) = worst_edge_gap(&v);
    assert!(
        n > 0 && gap < 1e-3,
        "edges of a still sea: {gap} m over {n} vertices"
    );
}

#[test]
fn the_hook_places_chunks_on_the_sphere_and_draws_far_ones_coarser() {
    let dir = engine_host::temp_dir("round-surface-levels").unwrap();
    let all: Vec<(usize, usize, usize)> = (0..6)
        .flat_map(|f| (0..N).flat_map(move |j| (0..N).map(move |i| (f, i, j))))
        .collect();
    ground_png(dir.path(), &all);
    let mut s = sim(dir.path(), None);
    s.step();
    engine_fluid::add(
        &mut s.world,
        None,
        "water",
        Region::All,
        (6 * N * N) as u64 * 500_000,
    )
    .unwrap();
    for _ in 0..30 {
        s.step();
    }
    let r = radius() as f32;
    // 50 m above face 2 (+Y): its chunk (32 m a side) is nearer than two sides and drawn in
    // full; the far face (-Y), past two sides, a level coarser.
    let d = draws(&s, Some([0.0, r + 50.0, 0.0]));
    let level = |pick: &dyn Fn([f32; 3]) -> bool| {
        d.iter()
            .find(|b| pick([b.transforms[0][9], b.transforms[0][10], b.transforms[0][11]]))
            .map(|b| b.asset.rsplit('/').next().unwrap().to_string())
    };
    assert_eq!(level(&|p| p[1] > 0.5 * r).as_deref(), Some("0"));
    assert_eq!(level(&|p| p[1] < -0.5 * r).as_deref(), Some("1"));
    // Every chunk is placed at a point of the sphere.
    for b in &d {
        let t = &b.transforms[0];
        let at = [t[9], t[10], t[11]].map(f64::from);
        assert!(
            (norm(at) - radius()).abs() < 1e-3,
            "placed off the sphere: {}",
            norm(at)
        );
    }
}

#[test]
fn fine_tiles_on_an_edge_are_bent_and_meet_across_it() {
    let dir = engine_host::temp_dir("round-surface-fine").unwrap();
    let all: Vec<(usize, usize, usize)> = (0..6)
        .flat_map(|f| (0..N).flat_map(move |j| (0..N).map(move |i| (f, i, j))))
        .collect();
    ground_png(dir.path(), &all);
    // A focus on face 2 (+Y) at its +s edge, so tiles open on both faces.
    let sph = engine_core::round::Sphere::new(radius(), N as f64 * CELL_M);
    let focus = sph.point_at(2, N as f64 * CELL_M - 0.5, 0.5 * N as f64 * CELL_M, 0.0);
    let mut s = sim(dir.path(), Some(focus));
    s.step();
    engine_fluid::add(
        &mut s.world,
        None,
        "water",
        Region::All,
        (6 * N * N) as u64 * 500_000,
    )
    .unwrap();
    for _ in 0..60 {
        s.step();
    }
    let d = draws(&s, None);
    let tile_meshes: Vec<usize> = (0..d.len()).filter(|k| d[*k].asset.contains("/t")).collect();
    assert!(tile_meshes.len() >= 2, "tiles drawn: {}", tile_meshes.len());
    let v = drawn(&s, None);
    let want = radius() + 0.5;
    let tops: Vec<&Vert> = v
        .iter()
        .filter(|x| tile_meshes.contains(&x.mesh) && (norm(x.p) - want).abs() < 0.01)
        .collect();
    assert!(!tops.is_empty(), "tile tops at the water's radius");
    let mut f: Vec<usize> = tops.iter().map(|x| sph.locate(x.p).0).collect();
    f.sort_unstable();
    f.dedup();
    assert!(f.len() >= 2, "bent tile tops on both faces: {f:?}");
    // Tops bent onto the sphere: all of a tile's top within a centimetre of the water.
    let off = v
        .iter()
        .filter(|x| {
            tile_meshes.contains(&x.mesh) && x.n.iter().zip(x.p).map(|(a, b)| a * b).sum::<f64>() > 0.0
        })
        .filter(|x| (norm(x.p) - want).abs() < 0.3)
        .map(|x| (norm(x.p) - want).abs())
        .fold(0.0f64, f64::max);
    assert!(off < 0.01, "tile top off the water's radius by {off} m");
}

/// A field of 6 N x N cells of 1 m holding `fill` m of water over flat ground, round or a
/// flat strip of the same cells, drawn or not, every chunk rebuilt each tick.
fn timing_sim(dir: &Path, n: usize, round: bool, surface: bool) -> Sim {
    let r = n as f64 / std::f64::consts::FRAC_PI_2;
    let planet = if round {
        format!(r#""RoundWorld":{{"radius_m":{},"face_cells":{n}}},"#, r as f32)
    } else {
        String::new()
    };
    let surf = if surface {
        r#","FluidSurface":{"roughness":0.1,"waves":0.3,"fade_m":1.0,"min_depth_mm":2,"chunks_per_tick":100000}"#
    } else {
        ""
    };
    let text = format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[{{"id":1,"components":{{{planet}"FluidField":{{"types":"","cells":{{"x":{x},"z":{n}}},"cell_mm":1000,"layers":1,"ground":{{"Flat":{{"height":0.0}}}},"edges":"Closed","every":1,"chunks":[]}}{surf}}}}}]}}"#,
        x = 6 * n,
    );
    let mut s = Sim::with_modules(&text, Some("t.scene.json"), 1, modules(), dir.to_path_buf()).unwrap();
    engine_fluid::add(
        &mut s.world,
        None,
        "water",
        Region::All,
        (6 * n * n) as u64 * 1_000_000,
    )
    .unwrap();
    s
}

/// Package WLD-20's cost line: building every chunk of a round surface against a flat strip
/// of the same cells. A thin layer of water added over the whole field each tick changes every
/// chunk, so every chunk is rebuilt every tick; the same run without a surface is taken off.
/// Run in release:
/// `cargo test --release -p engine-fluid --test round_surface -- --ignored --nocapture`
/// (`ROUND_SURFACE_ONLY=round` or `flat` runs one side, for an instruction count).
#[test]
#[ignore]
fn a_round_surface_costs_about_what_a_flat_one_does() {
    let dir = engine_host::temp_dir("round-surface-cost").unwrap();
    let n = 128;
    let only = std::env::var("ROUND_SURFACE_ONLY").ok();
    let time = |round: bool, surface: bool| {
        let mut s = timing_sim(dir.path(), n, round, surface);
        let mut ticks = Vec::new();
        for k in 0..60 {
            engine_fluid::add(
                &mut s.world,
                None,
                "water",
                Region::All,
                (6 * n * n) as u64 * 1_000,
            )
            .unwrap();
            let t = std::time::Instant::now();
            s.step();
            if k >= 20 {
                ticks.push(t.elapsed().as_secs_f64() * 1000.0);
            }
        }
        if surface {
            assert!(
                engine_fluid::surface_stats(&s.world).0 >= 96 * 3,
                "every chunk rebuilt"
            );
        }
        ticks.sort_by(f64::total_cmp);
        ticks[ticks.len() / 2]
    };
    if let Some(side) = only {
        time(side == "round", true);
        return;
    }
    let mut ratios = Vec::new();
    for _ in 0..5 {
        let flat = time(false, true) - time(false, false);
        let round = time(true, true) - time(true, false);
        eprintln!("surface per tick, every chunk rebuilt: flat {flat:.2} ms, round {round:.2} ms");
        ratios.push(round / flat);
    }
    ratios.sort_by(f64::total_cmp);
    eprintln!("round / flat: {:.3}", ratios[2]);
}
