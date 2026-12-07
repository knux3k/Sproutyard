//! Edge quality (REN-2, decisions 0383 and 0384). GPU tests: they skip without a GPU unless
//! MARIONETTE_REQUIRE_GPU=1. MARIONETTE_UPDATE_REFERENCES=1 rewrites the reference images.
//!
//! `examples/edges.scene.json` is a foliage scene (crossed leaf cards, a fence, a dark block
//! against the sky, small chrome balls) with every option of `AntiAliasing` on; each test
//! puts other values in before drawing. The edge-step and shimmer tests draw small test
//! patterns built here and print the numbers the roadmap record quotes.

use marionette_core::post::AntiAliasing;
use marionette_core::spatial::{Camera, Transform};
use marionette_core::{Sim, default_registry};
use marionette_render::assets::{decode_png, encode_png};
use marionette_render::compare::{REFERENCE_THRESHOLD, diff, soften, within_reference_tolerance};
use marionette_render::{FrameData, Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

const SIZE: (u32, u32) = (320, 180);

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

const OFF: AntiAliasing = AntiAliasing {
    post: false,
    cutouts: false,
    specular: 0.0,
};

/// The foliage scene with `aa` in place of its own setting (`None` removes it).
fn scene(aa: Option<AntiAliasing>) -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/edges.scene.json")).unwrap();
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    sim.run(2);
    match aa {
        Some(a) => sim.world.insert_resource(a),
        None => {
            sim.world.remove_resource::<AntiAliasing>();
        }
    }
    sim
}

fn draw_sized(gpu: &Gpu, frame: &FrameData, size: (u32, u32), samples: u32) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, size.0, size.1, samples, repo().join("examples"));
    off.render(gpu, frame, None).unwrap();
    off.read_pixels(gpu).unwrap()
}

fn draw(gpu: &Gpu, frame: &FrameData, samples: u32) -> Vec<u8> {
    draw_sized(gpu, frame, SIZE, samples)
}

/// Images drawn with alpha to coverage are compared softened (`compare::soften`): the
/// sample-mask dither is the GPU's own and differs between drivers.
fn check_reference(gpu: &Gpu, name: &str, pixels: &[u8]) {
    let soft = name == "edges-cutouts";
    let path = repo().join(format!("examples/reference/{name}.png"));
    if std::env::var("MARIONETTE_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&path, encode_png(SIZE.0, SIZE.1, pixels)).unwrap();
        return;
    }
    let reference = decode_png(&std::fs::read(&path).expect("reference image exists")).unwrap();
    let d = if soft {
        diff(
            &soften(pixels, SIZE.0),
            &soften(&reference.rgba, SIZE.0),
            REFERENCE_THRESHOLD,
        )
    } else {
        diff(pixels, &reference.rgba, REFERENCE_THRESHOLD)
    };
    eprintln!("{name} on {}: {d:?}", gpu.describe());
    assert!(
        within_reference_tolerance(&d),
        "{name}: {d:?} on {}",
        gpu.describe()
    );
}

/// One reference per option where it works (cut-outs and specular under 4x multisampling,
/// the post pass at 1x), and the scene without any at 4x and 1x. All options together at 4x
/// is `edges` in render.rs.
#[test]
fn each_option_matches_its_reference() {
    let Some(gpu) = gpu() else { return };
    let plain = draw(&gpu, &extract(&scene(None).world), 4);
    check_reference(&gpu, "edges-plain", &plain);
    let plain_1x = draw(&gpu, &extract(&scene(None).world), 1);
    check_reference(&gpu, "edges-1x", &plain_1x);
    for (aa, samples, image, base) in [
        (AntiAliasing { cutouts: true, ..OFF }, 4, "edges-cutouts", &plain),
        (AntiAliasing { specular: 1.0, ..OFF }, 4, "edges-specular", &plain),
        (AntiAliasing { post: true, ..OFF }, 1, "edges-post", &plain_1x),
    ] {
        let pixels = draw(&gpu, &extract(&scene(Some(aa)).world), samples);
        assert!(pixels != *base, "{image} changes nothing");
        check_reference(&gpu, image, &pixels);
    }
}

/// The neutral setting draws the same pixels as no resource, and an option where it cannot
/// help (the post pass under multisampling, coverage at 1x) changes nothing.
#[test]
fn neutral_and_idle_options_draw_the_same_pixels() {
    let Some(gpu) = gpu() else { return };
    for samples in [4, 1] {
        let none = draw(&gpu, &extract(&scene(None).world), samples);
        let neutral = draw(&gpu, &extract(&scene(Some(OFF)).world), samples);
        assert!(none == neutral, "neutral AntiAliasing at {samples}x");
        let idle = if samples == 4 {
            AntiAliasing { post: true, ..OFF }
        } else {
            AntiAliasing { cutouts: true, ..OFF }
        };
        let pixels = draw(&gpu, &extract(&scene(Some(idle)).world), samples);
        assert!(none == pixels, "{idle:?} at {samples}x");
    }
}

/// Linear luminance (0 to 1) of every pixel of an sRGB image.
fn luminance(pixels: &[u8]) -> Vec<f32> {
    let lin = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| 0.2126 * lin(p[0]) + 0.7152 * lin(p[1]) + 0.0722 * lin(p[2]))
        .collect()
}

/// Hard edge steps: neighbouring pixels (across or down) whose luminance differs by more
/// than three quarters of black to white, so no pixel between them softens the edge. On a
/// black-and-white pattern every crossing of an aliased edge is one; a smoothed edge crosses
/// in two or more smaller steps.
fn hard_steps(pixels: &[u8], width: u32) -> usize {
    let l = luminance(pixels);
    let w = width as usize;
    let h = l.len() / w;
    let mut n = 0;
    for y in 0..h {
        for x in 0..w {
            let v = l[y * w + x];
            if x + 1 < w && (v - l[y * w + x + 1]).abs() > 0.75 {
                n += 1;
            }
            if y + 1 < h && (v - l[(y + 1) * w + x]).abs() > 0.75 {
                n += 1;
            }
        }
    }
    n
}

/// A test pattern: a plain background of grey level `clear` (0 black to 1 white) behind
/// `entities`, seen by a camera at 4 m. With no light in the scene, surfaces are black.
fn pattern(entities: &str, clear: f32, aa: AntiAliasing) -> Sim {
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1, "resources": {{}}, "entities": [
        {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": {clear}, "g": {clear}, "b": {clear}, "a": 1.0}},
                       "projection": {{"Perspective": {{"far": 100.0, "fov_y_degrees": 40.0, "near": 0.1}}}}}},
            "Transform": {{"translation": {{"x": 0.0, "y": 0.0, "z": 4.0}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}},
                          "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
        {entities}]}}"#
    );
    // Model paths resolve against the drawing's folder, `examples/`.
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    sim.run(1);
    sim.world.insert_resource(aa);
    sim
}

/// A black cube turned a little (no edge on a pixel row or column).
const BLOCK: &str = r#"
    {"id": 2, "name": "block", "components": {
        "Material": {"base_color": {"r": 0, "g": 0, "b": 0, "a": 1}, "metallic": 0.0, "roughness": 1.0},
        "Model": {"asset": "primitive:cube"},
        "Transform": {"translation": {"x": 0.0, "y": 0.0, "z": 0.0}, "rotation": {"x": 0.0, "y": 0.0, "z": 0.1305, "w": 0.9914},
                      "scale": {"x": 1.4, "y": 1.4, "z": 0.2}}}}"#;

/// The committed fence card turned a little: a cut-out with its own material (a `Material`
/// override has no cut-out), dark with no light.
const FENCE: &str = r#"
    {"id": 3, "name": "fence", "components": {
        "Model": {"asset": "assets/fence.glb"},
        "Transform": {"translation": {"x": 0.0, "y": 0.0, "z": 0.0}, "rotation": {"x": 0.0, "y": 0.0, "z": 0.0998, "w": 0.995},
                      "scale": {"x": 1.6, "y": 1.6, "z": 1.6}}}}"#;

/// Edge steps on the test patterns fall by a stated factor: the post pass at 1x (geometry
/// and cut-out edges), coverage on the fence under 4x (cut-out edges, which multisampling
/// alone leaves as hard as at 1x).
#[test]
fn edge_steps_fall_on_a_test_pattern() {
    let Some(gpu) = gpu() else { return };
    let steps = |shape: &str, aa: AntiAliasing, samples: u32| {
        let pixels = draw(&gpu, &extract(&pattern(shape, 1.0, aa).world), samples);
        hard_steps(&pixels, SIZE.0)
    };
    let post = AntiAliasing { post: true, ..OFF };
    let cutouts = AntiAliasing { cutouts: true, ..OFF };
    let (block_1x, block_post, block_4x) =
        (steps(BLOCK, OFF, 1), steps(BLOCK, post, 1), steps(BLOCK, OFF, 4));
    let (fence_1x, fence_post, fence_4x, fence_cov) = (
        steps(FENCE, OFF, 1),
        steps(FENCE, post, 1),
        steps(FENCE, OFF, 4),
        steps(FENCE, cutouts, 4),
    );
    let f = |a: usize, b: usize| a as f64 / b.max(1) as f64;
    eprintln!(
        "hard edge steps, block: 1x {block_1x}, 1x post {block_post} ({:.1}x fewer), 4x {block_4x} ({:.1}x fewer)",
        f(block_1x, block_post),
        f(block_1x, block_4x),
    );
    eprintln!(
        "hard edge steps, fence: 1x {fence_1x}, 1x post {fence_post} ({:.1}x fewer), 4x {fence_4x}, 4x cutouts {fence_cov} ({:.1}x fewer than 4x)",
        f(fence_1x, fence_post),
        f(fence_4x, fence_cov),
    );
    assert!(block_1x > 100 && fence_1x > 300, "the patterns have edges");
    assert!(
        block_post * 2 <= block_1x,
        "post pass, block: {block_1x} -> {block_post}"
    );
    assert!(
        fence_post * 2 <= fence_1x,
        "post pass, fence: {fence_1x} -> {fence_post}"
    );
    assert!(
        fence_cov * 3 <= fence_4x * 2,
        "coverage: {fence_4x} -> {fence_cov}"
    );
}

/// Small shiny balls whose highlights sparkle as the camera creeps sideways by a fraction of
/// a pixel per frame. Over the pixels the balls cover, shimmer = the mean of the brightest
/// minus the darkest luminance across the frames, relative to their mean luminance (the
/// clamp spreads the light of a highlight, so the balls get brighter as a whole while they
/// stop flickering). `specular` must calm it.
#[test]
fn specular_shimmer_falls() {
    let Some(gpu) = gpu() else { return };
    let mut balls = String::new();
    for i in 0..9 {
        let x = -2.0 + 0.5 * i as f32;
        balls.push_str(&format!(
            r#",{{"id": {}, "name": "ball", "components": {{
                "Material": {{"base_color": {{"r": 0.95, "g": 0.93, "b": 0.88, "a": 1}}, "metallic": 1.0, "roughness": 0.05}},
                "Model": {{"asset": "primitive:sphere"}},
                "Transform": {{"translation": {{"x": {x}, "y": 0.0, "z": -1.0}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}},
                              "scale": {{"x": 0.3, "y": 0.3, "z": 0.3}}}}}}}}"#,
            10 + i
        ));
    }
    // Dim lights, so no highlight clips at white and hides its own flicker.
    let lights = r#"{"id": 2, "name": "sun", "components": {"DirectionalLight": {"color": {"r": 1, "g": 1, "b": 1, "a": 1},
        "direction": {"x": -0.3, "y": -0.5, "z": -1.0}, "illuminance": 0.05}}},
        {"id": 3, "name": "lamp", "components": {"DirectionalLight": {"color": {"r": 1, "g": 0.9, "b": 0.8, "a": 1},
        "direction": {"x": 0.4, "y": -0.2, "z": -1.0}, "illuminance": 0.03}}}"#;
    // Per pixel: darkest, brightest and summed luminance over the frames.
    let frames = 8;
    let run = |aa: AntiAliasing| {
        let mut sim = pattern(&format!("{lights}{balls}"), 0.0, aa);
        let n = (SIZE.0 * SIZE.1) as usize;
        let (mut low, mut high, mut sum) = (vec![f32::MAX; n], vec![f32::MIN; n], vec![0.0f32; n]);
        for k in 0..frames {
            let mut q = sim.world.query::<(&Camera, &mut Transform)>();
            for (_, mut t) in q.iter_mut(&mut sim.world) {
                t.translation.x = 0.0007 * k as f32;
            }
            let l = luminance(&draw(&gpu, &extract(&sim.world), 4));
            for (i, v) in l.into_iter().enumerate() {
                low[i] = low[i].min(v);
                high[i] = high[i].max(v);
                sum[i] += v;
            }
        }
        (low, high, sum)
    };
    let plain = run(OFF);
    let calm = run(AntiAliasing { specular: 1.0, ..OFF });
    // The balls' pixels: lit in any frame of either run.
    let covered: Vec<usize> = (0..plain.1.len())
        .filter(|&i| plain.1[i] > 0.002 || calm.1[i] > 0.002)
        .collect();
    let shimmer = |(low, high, sum): &(Vec<f32>, Vec<f32>, Vec<f32>)| {
        let flicker: f64 = covered.iter().map(|&i| f64::from(high[i] - low[i])).sum();
        let light: f64 = covered
            .iter()
            .map(|&i| f64::from(sum[i]) / f64::from(frames))
            .sum();
        (flicker / light.max(1e-9), light / covered.len().max(1) as f64)
    };
    let ((before, light_before), (after, light_after)) = (shimmer(&plain), shimmer(&calm));
    eprintln!(
        "specular shimmer over {} ball pixels: {before:.3} -> {after:.3} of the mean light ({:.1}x less); mean luminance {light_before:.4} -> {light_after:.4}",
        covered.len(),
        before / after.max(1e-9)
    );
    assert!(covered.len() > 500, "the balls are drawn: {}", covered.len());
    assert!(after * 2.0 <= before, "specular: {before} -> {after}");
}

/// Two eyes (each its own pass while the post pass runs) and render scale draw with the
/// options on, and cut-outs and specular work in the one-pass stereo frame.
#[test]
fn options_work_in_stereo_and_with_render_scale() {
    let Some(gpu) = gpu() else { return };
    for (aa, samples) in [
        (AntiAliasing { post: true, ..OFF }, 1),
        (
            AntiAliasing {
                cutouts: true,
                specular: 1.0,
                ..OFF
            },
            4,
        ),
    ] {
        let frame = extract(&scene(Some(aa)).world);
        let mut off = Offscreen::new(&gpu, SIZE.0, SIZE.1, samples, repo().join("examples"));
        let stats = off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
        assert!(stats.views >= 1, "{aa:?}: {stats:?}");
        let eye = off.read_pixels(&gpu).unwrap();
        let one = draw(&gpu, &frame, samples);
        let d = diff(&eye, &one, REFERENCE_THRESHOLD);
        assert!(
            d.max > 0 && d.max < 255,
            "{aa:?}: the second eye sits elsewhere: {d:?}"
        );
        let mut scaled = frame.clone();
        scaled.scale = Some(marionette_render::scale::ScaleSettings {
            scale: 0.75,
            sharpness: 0.0,
            foveation: 0.0,
        });
        let small = draw(&gpu, &scaled, samples);
        let d = diff(&small, &one, REFERENCE_THRESHOLD);
        eprintln!("{aa:?} render scale 0.75 vs native: {d:?}");
        assert!(d.mean < 12.0, "{aa:?}: {d:?}");
    }
}
