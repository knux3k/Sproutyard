//! Levels of detail of STEP models (AST-22, decision 0798): the surfaces meshed again
//! (`"levels": "surface"`, the default) against the renderer's simplifier on the finest mesh
//! (`"levels": "simplify"`). `levels_drawn_per_method` checks that both draw; the ignored
//! `level_numbers` prints the table in the roadmap's proof line:
//! `WGPU_BACKEND=vulkan cargo test --release -p engine-render --test step_levels -- --ignored --nocapture`.
//! GPU tests skip without an adapter unless SPROUTYARD_REQUIRE_GPU=1.

use engine_assets::glam::{Mat4, Vec3};
use engine_assets::{ModelData, load_model};
use engine_core::{Sim, default_registry};
use engine_render::{Gpu, Offscreen, RenderStats, extract};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const W: u32 = 256;

fn gpu() -> Option<Gpu> {
    match Gpu::headless() {
        Ok(g) => Some(g),
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    }
}

/// A folder holding `fixture` with a sidecar choosing `method`.
fn folder(fixture: &str, method: &str) -> engine_host::TempDir {
    let tmp = engine_host::temp_dir("step-levels").unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../engine-step/tests/fixtures")
            .join(fixture),
        tmp.path().join(fixture),
    )
    .unwrap();
    std::fs::write(
        tmp.path().join(format!("{fixture}.import.json")),
        format!(r#"{{"levels": "{method}"}}"#),
    )
    .unwrap();
    tmp
}

/// One mesh placed in the model: positions and triangles.
struct Placed {
    points: Vec<Vec3>,
    tris: Vec<[u32; 3]>,
}

fn placed(positions: &[[f32; 3]], indices: &[u32], m: Mat4) -> Placed {
    Placed {
        points: positions
            .iter()
            .map(|p| m.transform_point3(Vec3::from(*p)))
            .collect(),
        tris: indices.as_chunks::<3>().0.to_vec(),
    }
}

/// Per part, its finest mesh then each level, by `method`.
fn levels(m: &ModelData, method: &str) -> Vec<Vec<Placed>> {
    m.parts
        .iter()
        .map(|p| {
            let mut out = vec![placed(&p.mesh.positions, &p.mesh.indices, p.transform)];
            if method == "surface" {
                out.extend(
                    p.mesh
                        .levels
                        .iter()
                        .map(|l| placed(&l.positions, &l.indices, p.transform)),
                );
            } else {
                let reduced = engine_render::cull::reduced_levels(&p.mesh.indices, &p.mesh.positions);
                out.extend(reduced.iter().map(|l| placed(&p.mesh.positions, l, p.transform)));
            }
            out
        })
        .collect()
}

fn closest_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    // Ericson, Real-Time Collision Detection 5.1.5.
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denom = 1.0 / (va + vb + vc);
    a + ab * (vb * denom) + ac * (vc * denom)
}

/// Points spread over a mesh: corners, edge middles and centres.
fn samples(m: &Placed) -> Vec<Vec3> {
    let mut out = m.points.clone();
    for t in &m.tris {
        let [a, b, c] = t.map(|i| m.points[i as usize]);
        out.extend([(a + b) * 0.5, (b + c) * 0.5, (c + a) * 0.5, (a + b + c) / 3.0]);
    }
    out
}

fn distance_to(p: Vec3, m: &Placed) -> f32 {
    m.tris
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| m.points[i as usize]);
            closest_on_triangle(p, a, b, c).distance(p)
        })
        .fold(f32::MAX, f32::min)
}

/// The larger of the two ways' largest distances between `a` and `b` (sampled).
fn gap(a: &Placed, b: &Placed) -> f32 {
    let one = |x: &Placed, y: &Placed| samples(x).iter().map(|p| distance_to(*p, y)).fold(0.0, f32::max);
    one(a, b).max(one(b, a))
}

/// Edges not used once each way by the triangles, joined by position (an open or cracked mesh).
fn open_edges(m: &Placed) -> usize {
    let key = |i: u32| m.points[i as usize].to_array().map(f32::to_bits);
    let mut count: HashMap<([u32; 3], [u32; 3]), i32> = HashMap::new();
    for t in &m.tris {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (ka, kb) = (key(a), key(b));
            if ka == kb {
                continue;
            }
            *count.entry((ka, kb)).or_default() += 1;
            *count.entry((kb, ka)).or_default() -= 1;
        }
    }
    count.values().filter(|&&v| v != 0).count() / 2
}

/// A camera looking at the model from its front, so that its bounding sphere spans `share`
/// of the view's height, the model's levels forced by `lod` (`[medium_below, low_below]`, as
/// large as a screen to force a level).
fn scene(dir: &Path, fixture: &str, lod: [f32; 2], share: f32) -> Sim {
    let (lo, hi) = engine_assets::load_bounds(fixture, dir).unwrap();
    let c = (lo + hi) * 0.5;
    let r = (hi - lo).length() * 0.5;
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1,
        "resources": {{"LevelOfDetail": {{"medium_below": {}, "low_below": {}, "hide_below": 0.0}}}},
        "entities": [
          {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}},
              "projection": {{"Perspective": {{"far": 100.0, "fov_y_degrees": 40.0, "near": 0.01}}}}}},
            "Transform": {{"translation": {{"x": {}, "y": {}, "z": {}}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
          {{"id": 2, "name": "sun", "components": {{
            "DirectionalLight": {{"direction": {{"x": -0.3, "y": -0.8, "z": -0.5}}, "color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "illuminance": 3.0}}}}}},
          {{"id": 3, "name": "model", "components": {{"Model": {{"asset": "{fixture}"}},
            "Transform": {{"translation": {{"x": 0, "y": 0, "z": 0}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}}
        ]}}"#,
        lod[0],
        lod[1],
        c.x,
        c.y,
        c.z + r / (share * 20f32.to_radians().tan())
    );
    Sim::from_text(&text, None, default_registry(), 1).unwrap()
}

/// Forcing level 0, 1 or 2.
const FORCE: [[f32; 2]; 3] = [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0]];

/// The picture at `level` (`size` pixels square) and its stats, second frame (models stream
/// in first).
fn picture(
    gpu: &Gpu,
    dir: &Path,
    fixture: &str,
    level: usize,
    share: f32,
    size: u32,
) -> (Vec<u8>, RenderStats) {
    let mut off = Offscreen::new(gpu, size, size, 1, PathBuf::from(dir));
    let frame = extract(&scene(dir, fixture, FORCE[level], share).world);
    off.render(gpu, &frame, None).unwrap();
    off.finish_loading();
    let stats = off.render(gpu, &frame, None).unwrap();
    (off.read_pixels(gpu).unwrap(), stats)
}

/// The picture of each level (0, 1, 2) filling the view.
fn pictures(gpu: &Gpu, dir: &Path, fixture: &str) -> Vec<(Vec<u8>, RenderStats)> {
    (0..3).map(|l| picture(gpu, dir, fixture, l, 1.0, W)).collect()
}

/// Where the renderer starts each level by default: its size on screen.
const SHARE: [f32; 3] = [1.0, 0.2, 0.06];

/// Pixels whose coverage changes from level 0 to `level`, both seen at the size the level
/// starts at on a 1080-line view.
fn change_at_distance(gpu: &Gpu, dir: &Path, fixture: &str, level: usize) -> usize {
    let near = picture(gpu, dir, fixture, 0, SHARE[level], 1080).0;
    let far = picture(gpu, dir, fixture, level, SHARE[level], 1080).0;
    silhouette_change(&near, &far)
}

/// Pixels covered in one picture and not the other: the silhouette's change.
fn silhouette_change(a: &[u8], b: &[u8]) -> usize {
    let covered = |p: &[u8]| p[..3] != [0, 0, 0];
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(x, y)| covered(&x[..]) != covered(&y[..]))
        .count()
}

/// Both methods draw fewer triangles at each forced level, and the levels from the surfaces
/// keep the silhouette within a few pixels.
#[test]
fn levels_drawn_per_method() {
    let Some(gpu) = gpu() else { return };
    for method in ["surface", "simplify"] {
        let tmp = folder("shed.step", method);
        let shots = pictures(&gpu, tmp.path(), "shed.step");
        let tris: Vec<u64> = shots.iter().map(|(_, s)| s.triangles).collect();
        assert!(tris[1] < tris[0] && tris[2] < tris[1], "{method}: {tris:?}");
        let change = silhouette_change(&shots[0].0, &shots[1].0);
        assert!(change < 400, "{method}: level 1 moves {change} pixels");
    }
}

/// The level a part draws when `level` is asked: its most reduced one if it has fewer, as
/// the renderer does.
fn at(p: &[Placed], level: usize) -> Option<&Placed> {
    p.get(level).or(p.last())
}

/// The table for the roadmap's proof line.
#[test]
#[ignore = "measures; run with --release --ignored --nocapture"]
fn level_numbers() {
    let gpu = gpu();
    println!(
        "| fixture | method | level | triangles | largest gap mm | open edges | silhouette px at its distance | load s |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- | --- |");
    for fixture in ["shed.step", "small.step"] {
        for method in ["surface", "simplify"] {
            let tmp = folder(fixture, method);
            let start = std::time::Instant::now();
            let m = load_model(fixture, tmp.path()).unwrap();
            let all = levels(&m, method);
            let load = start.elapsed().as_secs_f64();

            for level in 0..3 {
                // A part with fewer levels draws its most reduced one, as the renderer does.
                let tris: usize = all
                    .iter()
                    .filter_map(|p| at(p, level))
                    .map(|l| l.tris.len())
                    .sum();
                let gaps: Vec<f32> = all
                    .iter()
                    .filter_map(|p| Some(gap(at(p, level)?, p.first()?)))
                    .collect();
                let worst = gaps.iter().copied().fold(0.0f32, f32::max);
                let open: usize = all.iter().filter_map(|p| at(p, level)).map(open_edges).sum();
                let px = gpu.as_ref().map_or("-".to_string(), |g| {
                    change_at_distance(g, tmp.path(), fixture, level).to_string()
                });
                println!(
                    "| {fixture} | {method} | {level} | {tris} | {:.3} | {open} | {px} | {load:.3} |",
                    worst * 1000.0
                );
            }
        }
    }
}
