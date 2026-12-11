//! Water (WLD-5, decisions 0433 and 0434). GPU tests: they skip without a GPU unless
//! SPROUTYARD_REQUIRE_GPU=1. The reference images above and below the surface are checked by
//! the scenario tests `examples/water-above.test.json` and `water-below.test.json`
//! (`cargo test -p engine-cli --test water`).
//!
//! `examples/water.scene.json` is a pool: coloured tiles on its floor, a shore rising out of
//! it at the back, a rock and a post standing in it and a crate floating in it; camera 1 looks
//! down at it from above, camera 2 from under the surface. The physics parts (the crate's
//! body and the `FluidVolume`) are left out here: these tests draw the scene as loaded.

use engine_core::water::Water;
use engine_core::{Sim, default_registry};
use engine_render::{FrameData, Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

const SIZE: (u32, u32) = (480, 270);
/// The water entity of the example.
const WATER: u64 = 14;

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

/// The example without its physics parts, with `water` as the pool's `Water` (none: removed).
fn pool(water: Option<Water>) -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/water.scene.json")).unwrap();
    let mut scene: serde_json::Value = serde_json::from_str(&text).unwrap();
    let entities = scene["entities"].as_array_mut().unwrap();
    entities.retain(|e| e["name"] != "pool volume");
    for e in entities.iter_mut() {
        let is_water = e["id"] == WATER;
        let c = e["components"].as_object_mut().unwrap();
        for physics in ["RigidBody", "Collider", "Velocity"] {
            c.remove(physics);
        }
        if is_water {
            match water {
                Some(w) => {
                    let mut v = c["Water"].clone();
                    v["under_fog"] = serde_json::json!(w.under_fog);
                    v["waves"] = serde_json::json!(w.waves);
                    c.insert("Water".into(), v);
                }
                None => {
                    c.remove("Water");
                }
            }
        }
    }
    resources_keep_plain(&mut scene);
    Sim::from_text(&scene.to_string(), None, default_registry(), 1).unwrap()
}

/// Drops `PhysicsSettings`, which the plain registry does not know.
fn resources_keep_plain(scene: &mut serde_json::Value) {
    if let Some(r) = scene["resources"].as_object_mut() {
        r.remove("PhysicsSettings");
    }
}

fn the_water() -> Water {
    Water {
        waves: 0.4,
        under_fog: 0.25,
        ..Water::default()
    }
}

fn frame_of(sim: &Sim, camera: u64, time: f32) -> (FrameData, u64) {
    let mut frame = extract(&sim.world);
    frame.time = time;
    (frame, camera)
}

fn draw_at(gpu: &Gpu, (frame, camera): &(FrameData, u64), size: (u32, u32), samples: u32) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, size.0, size.1, samples, repo().join("examples"));
    off.render(gpu, frame, Some(*camera)).unwrap();
    off.read_pixels(gpu).unwrap()
}

fn draw(gpu: &Gpu, at: &(FrameData, u64)) -> Vec<u8> {
    draw_at(gpu, at, SIZE, 4)
}

fn rgb(pixels: &[u8], (x, y): (u32, u32)) -> [u8; 3] {
    let i = ((y * SIZE.0 + x) * 4) as usize;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

/// Pixels of a rectangle that differ by more than 8 levels in some channel.
fn changed(a: &[u8], b: &[u8], (x0, y0, x1, y1): (u32, u32, u32, u32)) -> usize {
    let mut n = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let (p, q) = (rgb(a, (x, y)), rgb(b, (x, y)));
            n += usize::from((0..3).any(|c| p[c].abs_diff(q[c]) > 8));
        }
    }
    n
}

#[test]
fn without_water_the_frame_has_no_water() {
    let with = extract(&pool(Some(the_water())).world);
    assert_eq!(with.water.len(), 1);
    assert_eq!(with.water[0].entity, WATER);
    assert!(with.see_through.iter().any(|(id, _)| *id == WATER));
    let without = extract(&pool(None).world);
    assert!(without.water.is_empty());
    assert!(without.see_through.is_empty(), "the pool's plane is plain alpha");
    assert_eq!(
        with.fog, without.fog,
        "the frame's fog is chosen when it is drawn"
    );
}

#[test]
fn water_reads_the_scene_and_plain_alpha_does_not() {
    let Some(gpu) = gpu() else { return };
    let water = draw(&gpu, &frame_of(&pool(Some(the_water())), 1, 1.0));
    let plain = draw(&gpu, &frame_of(&pool(None), 1, 1.0));
    // The lower half of the picture is water over the tiles.
    let n = changed(&water, &plain, (0, 140, SIZE.0, SIZE.1));
    assert!(n > 20_000, "water differs from plain alpha in {n} pixels");
    // Deeper is darker and bluer: the tiles' red at the near edge is mostly gone.
    let tile = rgb(&water, (170, 255));
    assert!(tile[2] > tile[0], "tile under water {tile:?}");
}

#[test]
fn the_surface_moves_with_time_and_repeats() {
    let Some(gpu) = gpu() else { return };
    let sim = pool(Some(the_water()));
    let a = draw(&gpu, &frame_of(&sim, 1, 1.0));
    let again = draw(&gpu, &frame_of(&sim, 1, 1.0));
    assert_eq!(a, again, "the same moment draws the same picture");
    let later = draw(&gpu, &frame_of(&sim, 1, 2.0));
    let moved = changed(&a, &later, (0, 100, SIZE.0, SIZE.1));
    assert!(moved > 2_000, "waves moved {moved} pixels in a second");
    let still = pool(Some(Water {
        waves: 0.0,
        ..the_water()
    }));
    let s1 = draw(&gpu, &frame_of(&still, 1, 1.0));
    let s2 = draw(&gpu, &frame_of(&still, 1, 2.0));
    // Only the foam's pattern moves on still water.
    let foam_only = changed(&s1, &s2, (0, 150, SIZE.0, SIZE.1));
    assert!(foam_only < moved / 4, "still water moved {foam_only} pixels");
}

#[test]
fn under_the_surface_the_fog_is_the_waters() {
    let Some(gpu) = gpu() else { return };
    let foggy = pool(Some(the_water()));
    let clear = pool(Some(Water {
        under_fog: 0.0,
        ..the_water()
    }));
    // From below (camera 2) the post and the floor fade into the water's colour.
    let below = draw(&gpu, &frame_of(&foggy, 2, 1.0));
    let below_clear = draw(&gpu, &frame_of(&clear, 2, 1.0));
    let n = changed(&below, &below_clear, (0, 0, SIZE.0, SIZE.1));
    assert!(n > 50_000, "under-water fog changed {n} pixels");
    // The sandy floor (red over blue) turns toward the water's blue green.
    let floor = rgb(&below, (240, 260));
    let floor_clear = rgb(&below_clear, (240, 260));
    assert!(
        floor[2] > floor[0] && floor[1] > floor[0],
        "floor under water {floor:?}"
    );
    assert!(
        floor_clear[0] > floor_clear[2],
        "floor without the fog {floor_clear:?}"
    );
    // From above (camera 1) the under-water fog does nothing.
    let above = draw(&gpu, &frame_of(&foggy, 1, 1.0));
    let above_clear = draw(&gpu, &frame_of(&clear, 1, 1.0));
    assert_eq!(above, above_clear);
}

/// What water costs on top of plain alpha at 1920x1080, per megapixel (printed; the cost on a
/// hardware GPU is checked by the owner, OWN-1).
#[test]
fn cost_per_megapixel() {
    let Some(gpu) = gpu() else { return };
    let size = (1920, 1080);
    let mp = f64::from(size.0 * size.1) / 1e6;
    for samples in [4, 1] {
        let mut ms = [0.0f64; 2];
        for (k, water) in [Some(the_water()), None].into_iter().enumerate() {
            let at = frame_of(&pool(water), 1, 1.0);
            let mut off = Offscreen::new(&gpu, size.0, size.1, samples, repo().join("examples"));
            let mut times = Vec::new();
            for _ in 0..7 {
                off.render(&gpu, &at.0, Some(at.1)).unwrap();
                times.push(off.last_timing.record_ms + off.last_timing.gpu_wait_ms);
            }
            times.sort_by(f64::total_cmp);
            ms[k] = times[times.len() / 2];
        }
        eprintln!(
            "water {samples}x on {}: {:.1} ms, plain alpha {:.1} ms, +{:.2} ms per megapixel",
            gpu.describe(),
            ms[0],
            ms[1],
            (ms[0] - ms[1]) / mp
        );
    }
}
