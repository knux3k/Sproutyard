//! Game shaders that read the scene's depth (`// @scene_depth`): a blended surface fades
//! where it meets what is behind it, multisampled or not, into the floating-point target of
//! bloom, at a scaled world image and for each eye of a headset; a frame without such a
//! shader draws no depth copy. GPU tests skip without an adapter unless
//! SPROUTYARD_REQUIRE_GPU=1.

use engine_core::shader::GameShaders;
use engine_core::{Sim, default_registry};
use engine_render::{Gpu, Offscreen, RenderStats, extract};
use std::path::{Path, PathBuf};

const W: u32 = 96;
const H: u32 = 96;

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

/// White, unlit, 0.8 alpha, faded by the gap to the scene over `game.params[0].x` meters.
const FADE: &str = r#"
// @blend alpha
// @double_sided
// @scene_depth
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    let fade = clamp(scene_gap(i.world_pos) / game.params[0].x, 0.0, 1.0);
    (*s).base_color = vec4<f32>(1.0, 1.0, 1.0, 0.8 * fade);
    (*s).unlit = 1.0;
}
"#;

/// The same surface without reading the scene: always whole.
const PLAIN: &str = r#"
// @blend alpha
// @double_sided
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    (*s).base_color = vec4<f32>(1.0, 1.0, 1.0, 0.8);
    (*s).unlit = 1.0;
}
"#;

/// A camera at (0, 0, 4) facing -Z, a 3 m square of `source` (fade length `fade` m) at
/// z = 0.1 facing it and, with `wall`, a black wall whose face is at z = 0.
fn scene(source: &str, fade: f32, wall: bool, resources: &str) -> Sim {
    let wall = if wall {
        r#", {"id": 3, "name": "wall", "components": {
            "Material": {"base_color": {"r": 0, "g": 0, "b": 0, "a": 1}, "metallic": 0.0, "roughness": 1.0},
            "Model": {"asset": "primitive:cube"},
            "Transform": {"translation": {"x": 0, "y": 0, "z": -0.5}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 6, "y": 6, "z": 1}}}}"#
    } else {
        ""
    };
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1, "resources": {resources},
        "entities": [
          {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}},
              "projection": {{"Perspective": {{"far": 100.0, "fov_y_degrees": 60.0, "near": 0.1}}}}}},
            "Transform": {{"translation": {{"x": 0, "y": 0, "z": 4}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
          {{"id": 2, "name": "sheet", "components": {{
            "Model": {{"asset": "primitive:plane"}},
            "ShaderMaterial": {{"shader": "sheet", "params": [{fade}], "textures": []}},
            "Transform": {{"translation": {{"x": 0, "y": 0, "z": 0.1}}, "rotation": {{"x": 0.70710677, "y": 0, "z": 0, "w": 0.70710677}}, "scale": {{"x": 3, "y": 1, "z": 3}}}}}}}}{wall}
        ]}}"#
    );
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    sim.world
        .get_resource_or_insert_with(GameShaders::default)
        .set("sheet", source);
    sim
}

/// The picture and stats of `sim` drawn with `samples`; the second frame (models stream in
/// on the first).
fn draw(gpu: &Gpu, sim: &Sim, samples: u32) -> (Vec<u8>, RenderStats) {
    let mut off = Offscreen::new(gpu, W, H, samples, repo().join("examples"));
    let frame = extract(&sim.world);
    off.render(gpu, &frame, None).unwrap();
    off.finish_loading();
    let stats = off.render(gpu, &frame, None).unwrap();
    (off.read_pixels(gpu).unwrap(), stats)
}

/// Summed red of the middle third of the picture.
fn mid(px: &[u8]) -> u64 {
    let mut sum = 0;
    for y in H / 3..2 * H / 3 {
        for x in W / 3..2 * W / 3 {
            sum += px[((y * W + x) * 4) as usize] as u64;
        }
    }
    sum
}

/// A sheet 0.1 m in front of a wall fades more the longer its fade, multisampled or not, and
/// is whole when the wall is beyond the fade; with nothing behind it (sky) it draws exactly
/// as one that does not read the scene; the same frame draws the same picture.
#[test]
fn a_surface_fades_where_it_meets_the_scene_behind_it() {
    let Some(gpu) = gpu() else { return };
    for samples in [4, 1] {
        let (plain, _) = draw(&gpu, &scene(PLAIN, 1.0, true, "{}"), samples);
        let whole = mid(&plain);
        assert!(
            whole > 100_000,
            "{samples}x: the sheet shows over the wall ({whole})"
        );
        // 0.1 m in front of a 0.05 m fade: whole.
        let (short, _) = draw(&gpu, &scene(FADE, 0.05, true, "{}"), samples);
        assert_eq!(
            mid(&short),
            whole,
            "{samples}x: beyond its fade the sheet is whole"
        );
        let mut last = whole;
        for d in [0.2, 1.0, 10.0] {
            let (faded, _) = draw(&gpu, &scene(FADE, d, true, "{}"), samples);
            let m = mid(&faded);
            assert!(
                m < last && m > 0,
                "{samples}x, {d} m: fades more ({m} after {last})"
            );
            let (again, _) = draw(&gpu, &scene(FADE, d, true, "{}"), samples);
            assert!(faded == again, "{samples}x: same picture");
            last = m;
        }
        let (open_plain, _) = draw(&gpu, &scene(PLAIN, 1.0, false, "{}"), samples);
        let (open_fade, _) = draw(&gpu, &scene(FADE, 1.0, false, "{}"), samples);
        assert!(
            open_plain == open_fade,
            "{samples}x: nothing behind, nothing changes"
        );
    }
    // Into the floating-point target of bloom, and at a scaled-down world image.
    for resources in [
        r#"{"Bloom": {"threshold": 1.0, "intensity": 0.1}}"#,
        r#"{"RenderScale": {"scale": 0.5, "sharpness": 0.0}}"#,
    ] {
        let whole = mid(&draw(&gpu, &scene(PLAIN, 1.0, true, resources), 4).0);
        let faded = mid(&draw(&gpu, &scene(FADE, 1.0, true, resources), 4).0);
        assert!(
            faded * 10 < whole * 8 && faded > 0,
            "{resources}: fades ({faded} vs {whole})"
        );
    }
}

/// The depth copy is drawn only on frames with a shader that reads it: the same sheet
/// without `// @scene_depth` draws fewer calls (no copy of the wall's depth).
#[test]
fn only_frames_that_read_the_scene_draw_its_depth() {
    let Some(gpu) = gpu() else { return };
    let (_, plain) = draw(&gpu, &scene(PLAIN, 1.0, true, "{}"), 4);
    let (_, fade) = draw(&gpu, &scene(FADE, 1.0, true, "{}"), 4);
    assert!(
        plain.draw_calls < fade.draw_calls,
        "the copy is drawn only when read: {} vs {}",
        plain.draw_calls,
        fade.draw_calls
    );
}

/// In a headset each eye reads its own depth: drawn a pass per eye, each reads its view's
/// copy; drawn in one pass, both read one two-layer copy by eye. The eye's sheet fades.
#[test]
fn each_eye_reads_its_own_depth() {
    let Some(gpu) = gpu() else { return };
    for samples in [4, 1] {
        let eyes = |source: &str, single: bool| {
            let sim = scene(source, 1.0, true, "{}");
            let mut off = Offscreen::new(&gpu, W, H, samples, repo().join("examples"));
            let one_pass = off.set_single_pass_stereo(&gpu, single);
            let frame = extract(&sim.world);
            off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
            off.finish_loading();
            let stats = off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
            (off.read_pixels(&gpu).unwrap(), stats, one_pass)
        };
        let (plain, _, _) = eyes(PLAIN, false);
        let (faded, stats, _) = eyes(FADE, false);
        assert_eq!(stats.views, 2);
        assert!(
            mid(&faded) * 10 < mid(&plain) * 8 && mid(&faded) > 0,
            "the eye's sheet fades ({} vs {})",
            mid(&faded),
            mid(&plain)
        );
        // Where the device draws both eyes in one pass, it still does, through both eyes' copy
        // (decision 0872), and the eye is the same picture.
        let (single, stats, one_pass) = eyes(FADE, true);
        if one_pass {
            assert_eq!(stats.views, 1, "one pass for both eyes");
        }
        let most = single
            .iter()
            .zip(&faded)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        assert!(most <= 2, "{samples}x: the same eye either way (off by {most})");
        // And multisampled or not, the one pass fades as the passes per eye do.
        let (plain_single, _, _) = eyes(PLAIN, true);
        assert!(mid(&single) * 10 < mid(&plain_single) * 8, "{samples}x");
    }
}
