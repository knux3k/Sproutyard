//! Baked light for still scenes (REN-11, decisions 0398 to 0400): a room lit only through a
//! door, its light probe grid baked by the renderer, a ball that moves through it picking up
//! the colour of the sunlit floor; the bake is the same bytes twice; more than four
//! reflection probes are used.
//!
//! GPU tests skip without an adapter unless SPROUTYARD_REQUIRE_GPU=1. Set
//! SPROUTYARD_UPDATE_REFERENCES=1 to rewrite the reference images
//! (`examples/reference/baked-light-*.png`). Every scene is built here; no example changes.

use engine_core::{Sim, default_registry};
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::light_grid::Bake;
use engine_render::{Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

const W: u32 = 320;
const H: u32 = 180;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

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

/// A folder of its own per test for bake files.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("baked-light-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const ID: &str = r#""rotation": {"x": 0, "y": 0, "z": 0, "w": 1}"#;

/// A box entity: a cube scaled to `size` at `at`, coloured `rgb`.
fn block(id: u32, at: [f32; 3], size: [f32; 3], rgb: [f32; 3]) -> String {
    format!(
        r#",{{"id": {id}, "components": {{"Model": {{"asset": "primitive:cube"}},
        "Material": {{"base_color": {{"r": {}, "g": {}, "b": {}, "a": 1}}, "metallic": 0.0, "roughness": 0.9}},
        "Transform": {{"translation": {{"x": {}, "y": {}, "z": {}}}, {ID}, "scale": {{"x": {}, "y": {}, "z": {}}}}}}}}}"#,
        rgb[0], rgb[1], rgb[2], at[0], at[1], at[2], size[0], size[1], size[2]
    )
}

/// A closed room 6 m square and 3 m high, red floor, pale walls, one door in the east wall.
/// The sun shines in low through the door onto the floor; the scene's ambient light is a dim
/// blue. A white ball (`NotBaked`) stands at `ball`; `grid` adds the light probe grid.
fn room(ball: [f32; 2], grid: bool) -> Sim {
    let wall = [0.75, 0.75, 0.72];
    let mut e = String::new();
    // Floor, ceiling, west, north and south walls.
    e += &block(10, [0.0, -0.1, 0.0], [6.4, 0.2, 6.4], [0.8, 0.12, 0.05]);
    e += &block(11, [0.0, 3.1, 0.0], [6.4, 0.2, 6.4], wall);
    e += &block(12, [-3.1, 1.5, 0.0], [0.2, 3.0, 6.4], wall);
    e += &block(13, [0.0, 1.5, -3.1], [6.4, 3.0, 0.2], wall);
    e += &block(14, [0.0, 1.5, 3.1], [6.4, 3.0, 0.2], wall);
    // East wall with a door 1.6 m wide and 2.2 m high at z = 0.
    e += &block(15, [3.1, 1.5, -2.0], [0.2, 3.0, 2.4], wall);
    e += &block(16, [3.1, 1.5, 2.0], [0.2, 3.0, 2.4], wall);
    e += &block(17, [3.1, 2.6, 0.0], [0.2, 0.8, 1.6], wall);
    e += &format!(
        r#",{{"id": 20, "name": "ball", "components": {{"Model": {{"asset": "primitive:sphere"}}, "NotBaked": {{}},
        "Material": {{"base_color": {{"r": 0.9, "g": 0.9, "b": 0.9, "a": 1}}, "metallic": 0.0, "roughness": 0.7}},
        "Transform": {{"translation": {{"x": {}, "y": 0.5, "z": {}}}, {ID}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}}"#,
        ball[0], ball[1]
    );
    if grid {
        e += &format!(
            r#",{{"id": 30, "name": "probes", "components": {{
            "LightProbes": {{"extent": {{"x": 2.7, "y": 1.3, "z": 2.7}}, "spacing": 0.9, "file": "room.light", "bounces": 2}},
            "Transform": {{"translation": {{"x": 0, "y": 1.45, "z": 0}}, {ID}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}}"#
        );
    }
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1,
        "resources": {{ "AmbientLight": {{"color": {{"r": 0.55, "g": 0.65, "b": 1, "a": 1}}, "intensity": 0.06}},
            "Shadows": {{"resolution": 2048, "distance": 16.0, "softness": 0.5}} }},
        "entities": [
          {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0.5, "g": 0.65, "b": 0.9, "a": 1}},
              "projection": {{"Perspective": {{"far": 60.0, "fov_y_degrees": 70.0, "near": 0.1}}}}}},
            "LookAt": {{"target": {{"x": 0.3, "y": 0.5, "z": -0.6}}, "up": {{"x": 0, "y": 1, "z": 0}}}},
            "Transform": {{"translation": {{"x": -2.5, "y": 1.9, "z": 2.5}}, {ID}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
          {{"id": 2, "name": "sun", "components": {{
            "DirectionalLight": {{"direction": {{"x": -0.75, "y": -0.55, "z": 0.1}}, "color": {{"r": 1, "g": 0.95, "b": 0.85, "a": 1}}, "illuminance": 6.0}}}}}}
          {e}
        ]}}"#
    );
    Sim::from_text(&text, None, default_registry(), 1).unwrap()
}

/// Renders `sim` with a renderer reading files from `dir`.
fn render(gpu: &Gpu, sim: &Sim, dir: &Path) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, W, H, 4, dir.to_path_buf());
    off.render(gpu, &extract(&sim.world), None).unwrap();
    let px = off.read_pixels(gpu).unwrap();
    if let Ok(dump) = std::env::var("BAKED_LIGHT_DUMP") {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = std::thread::current().name().unwrap_or("x").replace("::", "-");
        std::fs::write(format!("{dump}/{name}-{n}.png"), encode_png(W, H, &px)).unwrap();
    }
    px
}

/// Bakes the grid of `sim` with a fresh renderer and writes it to `dir`; returns the bytes.
fn bake(gpu: &Gpu, sim: &Sim, dir: &Path) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, 64, 64, 4, dir.to_path_buf());
    let started = std::time::Instant::now();
    let bake = off.renderer.bake_light_grid(&extract(&sim.world)).unwrap();
    eprintln!(
        "bake of {:?} probes, {} bounces: {:.1} s on {}",
        bake.grid.counts,
        bake.grid.bounces,
        started.elapsed().as_secs_f64(),
        gpu.describe()
    );
    let bytes = bake.encode();
    std::fs::write(dir.join("room.light"), &bytes).unwrap();
    bytes
}

fn check_reference(name: &str, pixels: &[u8], gpu: &Gpu) {
    let path = repo().join(format!("examples/reference/{name}.png"));
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&path, encode_png(W, H, pixels)).unwrap();
        return;
    }
    let reference = decode_png(&std::fs::read(&path).expect("reference image exists")).unwrap();
    assert_eq!((reference.width, reference.height), (W, H));
    let d = diff(pixels, &reference.rgba, REFERENCE_THRESHOLD);
    eprintln!("{name} on {}: {d:?}", gpu.describe());
    assert!(
        within_reference_tolerance(&d),
        "{name} differs from its reference: {d:?}"
    );
}

/// Mean colour of the pixels that differ between `with` and `without` the ball: the ball.
fn ball_colour(with: &[u8], without: &[u8]) -> [f32; 3] {
    let mut sum = [0.0f64; 3];
    let mut n = 0.0f64;
    for (a, b) in with.as_chunks::<4>().0.iter().zip(without.as_chunks::<4>().0) {
        let d: i32 = (0..3).map(|c| (a[c] as i32 - b[c] as i32).abs()).sum();
        if d > 24 {
            for c in 0..3 {
                sum[c] += a[c] as f64;
            }
            n += 1.0;
        }
    }
    assert!(n > 50.0, "the ball shows ({n} pixels)");
    sum.map(|s| (s / n) as f32)
}

/// The room lit through its door: without the grid the ball in the dark half of the room has
/// only the dim blue ambient light; with the baked grid it is lit by the light the sunlit red
/// floor and the walls pass on, so it turns red. Moved nearer the sunlit patch (still in the
/// wall's shadow) it gets more of that light. Reference images of the ball in two places.
#[test]
fn a_ball_picks_up_the_colour_of_the_sunlit_floor() {
    let Some(gpu) = gpu() else { return };
    let dir = scratch("room");
    let far = [-1.4, -1.4];
    let near = [1.2, -1.4];
    bake(&gpu, &room(far, true), &dir);
    let flat = ball_colour(
        &render(&gpu, &room(far, false), &dir),
        &render(&gpu, &room([9.0, 9.0], false), &dir),
    );
    let baked_far_px = render(&gpu, &room(far, true), &dir);
    let empty = render(&gpu, &room([9.0, 9.0], true), &dir);
    let baked_far = ball_colour(&baked_far_px, &empty);
    let baked_near_px = render(&gpu, &room(near, true), &dir);
    let baked_near = ball_colour(&baked_near_px, &empty);
    eprintln!("ball: ambient only {flat:?}, baked far {baked_far:?}, baked near {baked_near:?}");
    let warmth = |c: [f32; 3]| c[0] / c[2].max(1.0);
    assert!(warmth(flat) < 1.0, "ambient alone is blue: {flat:?}");
    assert!(
        warmth(baked_far) > 1.3,
        "the floor's red shows on the ball: {baked_far:?}"
    );
    assert!(baked_far[0] > flat[0] + 15.0, "{baked_far:?} vs {flat:?}");
    assert!(
        baked_near[0] > baked_far[0] + 15.0,
        "{baked_near:?} vs {baked_far:?}"
    );
    check_reference("baked-light-far", &baked_far_px, &gpu);
    check_reference("baked-light-near", &baked_near_px, &gpu);
    check_reference("baked-light-none", &render(&gpu, &room(far, false), &dir), &gpu);
}

/// The bake is the same bytes from two renderers, and the ball (`NotBaked`) is not in it: a
/// bake with the ball elsewhere is the same too.
#[test]
fn a_bake_is_the_same_bytes_twice() {
    let Some(gpu) = gpu() else { return };
    let dir = scratch("twice");
    let first = bake(&gpu, &room([-1.6, -1.6], true), &dir);
    let second = bake(&gpu, &room([-1.6, -1.6], true), &dir);
    assert!(first == second, "two bakes differ");
    let moved = bake(&gpu, &room([1.0, 1.0], true), &dir);
    assert!(first == moved, "the NotBaked ball changed the bake");
    let read = Bake::decode(&first).unwrap();
    assert_eq!(read.grid.counts, [7, 3, 7]);
    assert_eq!(first.len(), 48 + 7 * 3 * 7 * 12 * 2);
}

/// No bake file yet: the scene draws as without the grid, and says why.
#[test]
fn a_missing_bake_draws_without_the_grid() {
    let Some(gpu) = gpu() else { return };
    let dir = scratch("missing");
    let sim = room([-1.6, -1.6], true);
    let mut off = Offscreen::new(&gpu, W, H, 4, dir.clone());
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    let px = off.read_pixels(&gpu).unwrap();
    let note = off.renderer.light_grid_note().unwrap_or_default().to_string();
    assert!(
        note.contains("room.light") && note.contains("light_bake"),
        "{note}"
    );
    let plain = render(&gpu, &room([-1.6, -1.6], false), &dir);
    assert!(px == plain, "without a bake the grid changes nothing");
}

/// More than four reflection probes (REN-11): five boxes in a row over a mirror floor, a red
/// glowing cube beside the fifth only. The floor in the fifth box reflects it.
#[test]
fn a_fifth_reflection_probe_is_used() {
    let Some(gpu) = gpu() else { return };
    let dir = scratch("probes");
    let mut e = String::new();
    e += r#",{"id": 10, "components": {"Model": {"asset": "primitive:plane"},
        "Material": {"base_color": {"r": 0.8, "g": 0.8, "b": 0.8, "a": 1}, "metallic": 1.0, "roughness": 0.05},
        "Transform": {"translation": {"x": 0, "y": 0, "z": 0}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 30, "y": 1, "z": 6}}}}"#;
    e += r#",{"id": 11, "components": {"Model": {"asset": "primitive:cube"},
        "Material": {"base_color": {"r": 1, "g": 0, "b": 0, "a": 1}, "metallic": 0, "roughness": 0.9},
        "Emissive": {"color": {"r": 1, "g": 0, "b": 0, "a": 1}, "intensity": 1.0},
        "Transform": {"translation": {"x": 8, "y": 1.5, "z": -1.5}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 1, "y": 1, "z": 1}}}}"#;
    for k in 0..5 {
        let x = -8.0 + 4.0 * k as f32;
        e += &format!(
            r#",{{"id": {}, "components": {{"ReflectionProbe": {{"extent": {{"x": 2, "y": 2, "z": 3}}, "resolution": 64}},
            "Transform": {{"translation": {{"x": {x}, "y": 2, "z": 0}}, {ID}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}}"#,
            20 + k
        );
    }
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1,
        "resources": {{ "AmbientLight": {{"color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "intensity": 0.3}} }},
        "entities": [
          {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0.1, "g": 0.1, "b": 0.12, "a": 1}},
              "projection": {{"Perspective": {{"far": 60.0, "fov_y_degrees": 50.0, "near": 0.1}}}}}},
            "LookAt": {{"target": {{"x": 8, "y": 0, "z": -0.5}}, "up": {{"x": 0, "y": 1, "z": 0}}}},
            "Transform": {{"translation": {{"x": 8, "y": 3, "z": 5}}, {ID}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}}
          {e}
        ]}}"#
    );
    let sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    let probed = render(&gpu, &sim, &dir);
    let mut plain_sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    let probes: Vec<_> = plain_sim
        .world
        .query_filtered::<bevy_ecs::entity::Entity, bevy_ecs::query::With<engine_core::spatial::ReflectionProbe>>()
        .iter(&plain_sim.world)
        .collect();
    for p in probes {
        plain_sim
            .world
            .entity_mut(p)
            .remove::<engine_core::spatial::ReflectionProbe>();
    }
    let plain = render(&gpu, &plain_sim, &dir);
    // The floor in front of the cube, below the middle of the picture.
    let red = |px: &[u8]| {
        let (mut sum, mut n) = (0.0f32, 0.0f32);
        for y in 70..95 {
            for x in 135..185 {
                let i = ((y * W + x) * 4) as usize;
                sum += px[i] as f32 - 0.5 * (px[i + 1] as f32 + px[i + 2] as f32);
                n += 1.0;
            }
        }
        sum / n
    };
    eprintln!("red on the floor: probes {}, none {}", red(&probed), red(&plain));
    assert!(
        red(&probed) > red(&plain) + 8.0,
        "{} vs {}",
        red(&probed),
        red(&plain)
    );
}

/// Cost per frame of the grid (`BAKED_LIGHT_COST=1` only, for the package record): the baked
/// room at 1920 x 1080, MSAA 4, 30 frames each with and without the grid drawn in turn (so
/// both see the same machine load), median wall time per frame including the read back.
#[test]
fn grid_cost_per_frame() {
    if std::env::var("BAKED_LIGHT_COST").as_deref() != Ok("1") {
        return;
    }
    let Some(gpu) = gpu() else { return };
    let dir = scratch("cost");
    bake(&gpu, &room([-1.4, -1.4], true), &dir);
    let frames = [false, true].map(|grid| extract(&room([-1.4, -1.4], grid).world));
    let mut offs = [0, 1].map(|_| Offscreen::new(&gpu, 1920, 1080, 4, dir.clone()));
    let mut ms = [Vec::new(), Vec::new()];
    for round in 0..31 {
        for k in 0..2 {
            let t = std::time::Instant::now();
            offs[k].render(&gpu, &frames[k], None).unwrap();
            offs[k].read_pixels(&gpu).unwrap();
            if round > 0 {
                ms[k].push(t.elapsed().as_secs_f64() * 1000.0);
            }
        }
    }
    let [without, with] = ms.map(|mut v| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    });
    eprintln!(
        "1920x1080 MSAA 4 on {}: without grid {without:.2} ms, with grid {with:.2} ms",
        gpu.describe()
    );
}
