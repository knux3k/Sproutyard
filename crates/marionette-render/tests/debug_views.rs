//! Debug views (decision 0420): each has a reference image of the showcase scene, draws the
//! same instances as the lit picture, and leaves the renderer drawing the lit picture again
//! once turned off. GPU tests: they skip without a GPU unless MARIONETTE_REQUIRE_GPU=1.
//! Set MARIONETTE_UPDATE_REFERENCES=1 to rewrite the reference images.

use marionette_core::{Sim, default_registry};
use marionette_render::assets::{decode_png, encode_png};
use marionette_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use marionette_render::{DebugView, Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

const REF_SIZE: (u32, u32) = (320, 180);

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn gpu() -> Option<Gpu> {
    match Gpu::headless() {
        Ok(g) => Some(g),
        Err(e) if std::env::var("MARIONETTE_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    }
}

fn showcase() -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/showcase.scene.json")).unwrap();
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    sim.run(60);
    sim
}

/// Draws the showcase with `view` (stripped as `observe_screenshot` does); `None` is lit.
fn draw(
    gpu: &Gpu,
    off: &mut Offscreen,
    sim: &Sim,
    view: Option<DebugView>,
) -> (Vec<u8>, marionette_render::RenderStats) {
    let mut frame = extract(&sim.world);
    if view.is_some() {
        DebugView::strip(&mut frame);
    }
    off.renderer.set_debug_view(view).unwrap();
    let stats = off.render(gpu, &frame, None).unwrap();
    off.renderer.set_debug_view(None).unwrap();
    (off.read_pixels(gpu).unwrap(), stats)
}

/// Share of pixels of `a` with no pixel of `b` within one pixel (its 3x3 neighbourhood)
/// closer than [`REFERENCE_THRESHOLD`] in every channel, the larger of both directions. A line
/// a driver draws one pixel over still matches; a line that is missing does not.
fn off_by_more_than_a_pixel(a: &[u8], b: &[u8]) -> f64 {
    let (w, h) = (REF_SIZE.0 as i64, REF_SIZE.1 as i64);
    let one_way = |a: &[u8], b: &[u8]| {
        let mut off = 0usize;
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let near = (-1..=1).any(|dy| {
                    (-1..=1).any(|dx| {
                        let (nx, ny) = ((x + dx).clamp(0, w - 1), (y + dy).clamp(0, h - 1));
                        let j = ((ny * w + nx) * 4) as usize;
                        (0..3).all(|c| a[i + c].abs_diff(b[j + c]) <= REFERENCE_THRESHOLD)
                    })
                });
                off += usize::from(!near);
            }
        }
        off as f64 / (w * h) as f64
    };
    one_way(a, b).max(one_way(b, a))
}

#[test]
fn every_debug_view_matches_its_reference_image() {
    let Some(gpu) = gpu() else { return };
    let update = std::env::var("MARIONETTE_UPDATE_REFERENCES").as_deref() == Ok("1");
    let sim = showcase();
    let mut off = Offscreen::new(&gpu, REF_SIZE.0, REF_SIZE.1, 4, repo().join("examples"));
    let can_wire = gpu.device.features().contains(wgpu::Features::POLYGON_MODE_LINE);
    for view in DebugView::ALL {
        if view == DebugView::Wireframe && !can_wire {
            assert!(off.renderer.set_debug_view(Some(view)).is_err());
            eprintln!("wireframe: this GPU cannot draw lines from triangles");
            continue;
        }
        let (pixels, _) = draw(&gpu, &mut off, &sim, Some(view));
        let path = repo().join(format!("examples/reference/debug-{}.png", view.name()));
        if update {
            std::fs::write(&path, encode_png(REF_SIZE.0, REF_SIZE.1, &pixels)).unwrap();
            continue;
        }
        let reference = decode_png(&std::fs::read(&path).expect("reference image exists")).unwrap();
        if view == DebugView::Wireframe {
            // Drivers place and shade one-pixel lines differently (WARP against lavapipe: 3% of
            // pixels over the threshold; 1.2% even within one pixel), so a wireframe pixel
            // matches anything within one pixel, and up to 4% may still differ. Missing lines
            // put more than half of the picture off, so they are still caught.
            let off = off_by_more_than_a_pixel(&pixels, &reference.rgba);
            eprintln!("wireframe on {}: {off} off by more than a pixel", gpu.describe());
            assert!(off <= 0.04, "wireframe: {off} of pixels off by more than a pixel");
            continue;
        }
        let d = diff(&pixels, &reference.rgba, REFERENCE_THRESHOLD);
        eprintln!("{} on {}: {d:?}", view.name(), gpu.describe());
        assert!(within_reference_tolerance(&d), "{}: {d:?}", view.name());
    }
}

#[test]
fn debug_views_count_what_the_lit_picture_counts_and_turn_off_cleanly() {
    let Some(gpu) = gpu() else { return };
    let sim = showcase();
    let mut off = Offscreen::new(&gpu, 160, 90, 4, repo().join("examples"));
    let (lit, lit_stats) = draw(&gpu, &mut off, &sim, None);
    let wire = gpu.device.features().contains(wgpu::Features::POLYGON_MODE_LINE);
    for view in DebugView::ALL
        .into_iter()
        .filter(|v| wire || *v != DebugView::Wireframe)
    {
        let (pixels, stats) = draw(&gpu, &mut off, &sim, Some(view));
        assert_ne!(pixels, lit, "{} differs from the lit picture", view.name());
        assert_eq!(stats.instances, lit_stats.instances, "{}", view.name());
        assert_eq!(stats.culled, lit_stats.culled, "{}", view.name());
        assert_eq!(stats.triangles, lit_stats.triangles, "{}", view.name());
        // Overdraw and wireframe draw every static group again in their own pass.
        let extra = match view {
            DebugView::Overdraw | DebugView::Wireframe => stats.draw_calls - lit_stats.draw_calls,
            _ => 0,
        };
        assert_eq!(stats.draw_calls, lit_stats.draw_calls + extra, "{}", view.name());
        assert!(
            extra <= lit_stats.draw_calls,
            "{}: {extra} extra draws",
            view.name()
        );
    }
    let (after, after_stats) = draw(&gpu, &mut off, &sim, None);
    assert_eq!(after, lit, "lit again, pixel for pixel");
    assert_eq!(after_stats, lit_stats);
}

/// The level of detail view colours each instance by the level it draws: a near sphere at
/// full detail (level 0, dark blue) and a far one at its first reduced level (1, blue).
#[test]
fn the_level_of_detail_view_shows_reduced_levels() {
    let Some(gpu) = gpu() else { return };
    let ball = |id: u32, x: f32, z: f32| {
        format!(
            r#"{{"id": {id}, "name": "b{id}", "components": {{
            "Model": {{"asset": "primitive:sphere"}},
            "Transform": {{"translation": {{"x": {x}, "y": 0, "z": {z}}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}}"#
        )
    };
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1, "entities": [
        {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}}, "projection": {{"Perspective": {{"far": 100, "fov_y_degrees": 50, "near": 0.1}}}}}},
            "Transform": {{"translation": {{"x": 0, "y": 0, "z": 4}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
        {}, {}],
        "resources": {{"LevelOfDetail": {{"medium_below": 0.3, "low_below": 0.0, "hide_below": 0.001}}}}}}"#,
        ball(2, -0.5, 2.0),
        ball(3, 6.0, -30.0)
    );
    let sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    let mut off = Offscreen::new(&gpu, 320, 180, 1, repo().join("examples"));
    let (pixels, _) = draw(&gpu, &mut off, &sim, Some(DebugView::LevelOfDetail));
    // Ramp colours in sRGB: level 0 (0, 0, 0.1 linear) and level 1 (0, 0, 1).
    let count = |want: [u8; 3]| {
        pixels
            .chunks(4)
            .filter(|p| p[0] < 8 && p[1] < 8 && p[2].abs_diff(want[2]) < 8)
            .count()
    };
    let (near, far) = (count([0, 0, 89]), count([0, 0, 255]));

    assert!(near > 1000, "near sphere at level 0: {near} pixels");
    assert!(far > 4, "far sphere at level 1: {far} pixels");
}
