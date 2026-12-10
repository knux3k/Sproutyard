//! Depth of field (REN-6, decision 0390). GPU tests: they skip without a GPU unless
//! SPROUTYARD_REQUIRE_GPU=1. SPROUTYARD_UPDATE_REFERENCES=1 rewrites the reference image.
//!
//! `examples/depth-of-field.scene.json` is a subject in focus at 6 m between posts 1.5 to 2 m
//! from the camera and a wall of coloured blocks 20 m out. The bleeding tests draw small test
//! patterns built here and print the numbers the roadmap record quotes.

use engine_core::depth_of_field::DepthOfField;
use engine_core::{Sim, default_registry};
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{FrameData, Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

/// Larger than the usual 320 by 180: blur is set in pixels of a 1080-row image, so a
/// thumbnail shows little of it.
const SIZE: (u32, u32) = (640, 360);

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

/// The example scene with `dof` in place of its own setting (`None` removes it).
fn scene(dof: Option<DepthOfField>) -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/depth-of-field.scene.json")).unwrap();
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    sim.run(2);
    match dof {
        Some(d) => sim.world.insert_resource(d),
        None => {
            sim.world.remove_resource::<DepthOfField>();
        }
    }
    sim
}

fn scene_dof() -> DepthOfField {
    let text = std::fs::read_to_string(repo().join("examples/depth-of-field.scene.json")).unwrap();
    let sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    *sim.world.get_resource::<DepthOfField>().unwrap()
}

fn draw_sized(gpu: &Gpu, frame: &FrameData, size: (u32, u32), samples: u32) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, size.0, size.1, samples, repo().join("examples"));
    off.render(gpu, frame, None).unwrap();
    off.read_pixels(gpu).unwrap()
}

fn draw(gpu: &Gpu, frame: &FrameData) -> Vec<u8> {
    draw_sized(gpu, frame, SIZE, 4)
}

fn check_reference(gpu: &Gpu, name: &str, pixels: &[u8]) {
    let path = repo().join(format!("examples/reference/{name}.png"));
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&path, encode_png(SIZE.0, SIZE.1, pixels)).unwrap();
        return;
    }
    let reference = decode_png(&std::fs::read(&path).expect("reference image exists")).unwrap();
    let d = diff(pixels, &reference.rgba, REFERENCE_THRESHOLD);
    eprintln!("{name} on {}: {d:?}", gpu.describe());
    assert!(
        within_reference_tolerance(&d),
        "{name}: {d:?} on {}",
        gpu.describe()
    );
}

fn rgb(pixels: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * SIZE.0 + x) * 4) as usize;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

/// Sum of squared differences between horizontal neighbours in a rectangle: how much sharp
/// detail it holds (a blur spreads each edge over several pixels and lowers it).
fn detail(pixels: &[u8], (x0, y0, x1, y1): (u32, u32, u32, u32)) -> u64 {
    let mut sum = 0u64;
    for y in y0..y1 {
        for x in x0..x1 - 1 {
            let (a, b) = (rgb(pixels, x, y), rgb(pixels, x + 1, y));
            sum += (0..3).map(|c| u64::from(a[c].abs_diff(b[c])).pow(2)).sum::<u64>();
        }
    }
    sum
}

/// The image's top band (the far wall), the posts at its left and right edges, and the
/// subject in the middle.
const FAR_BAND: (u32, u32, u32, u32) = (80, 40, 560, 120);
const SUBJECT: (u32, u32, u32, u32) = (280, 160, 360, 260);

/// A subject in focus between blurred planes, with a reference image: the far wall loses its
/// detail, the subject keeps it.
#[test]
fn focused_subject_between_blurred_planes_matches_its_reference() {
    let Some(gpu) = gpu() else { return };
    let on = draw(&gpu, &extract(&scene(Some(scene_dof())).world));
    let off = draw(&gpu, &extract(&scene(None).world));
    let (far_on, far_off) = (detail(&on, FAR_BAND), detail(&off, FAR_BAND));
    let (subject_on, subject_off) = (detail(&on, SUBJECT), detail(&off, SUBJECT));
    eprintln!("detail: far wall {far_off} -> {far_on}, subject {subject_off} -> {subject_on}");
    assert!(far_on * 2 < far_off, "the far wall is not blurred");
    let lost = subject_off.abs_diff(subject_on) as f64 / subject_off.max(1) as f64;
    assert!(lost < 0.15, "the subject in focus changed by {lost:.2}");
    check_reference(&gpu, "depth-of-field", &on);
}

/// Without the resource, with `aperture` 0 and with `max_blur` 0 the pixels are the same, at
/// 1x and 4x.
#[test]
fn off_and_neutral_draw_the_same_pixels() {
    let Some(gpu) = gpu() else { return };
    let d = DepthOfField::default();
    for samples in [1, 4] {
        let off = draw_sized(&gpu, &extract(&scene(None).world), SIZE, samples);
        for neutral in [
            DepthOfField { aperture: 0.0, ..d },
            DepthOfField { max_blur: 0.0, ..d },
        ] {
            let same = draw_sized(&gpu, &extract(&scene(Some(neutral)).world), SIZE, samples);
            assert!(off == same, "{samples}x: {neutral:?} changes pixels");
        }
    }
}

/// A test pattern under flat ambient light (every surface its own flat colour): a white
/// block 4 m from the camera in front of a dark wall 16 m from it, and a floor.
fn pattern(dof: Option<DepthOfField>, block_z: f32) -> Sim {
    let surface = |id: u32, name: &str, rgb: [f32; 3], at: [f32; 3], size: [f32; 3]| {
        format!(
            r#"{{"id": {id}, "name": "{name}", "components": {{
            "Material": {{"base_color": {{"r": {}, "g": {}, "b": {}, "a": 1}}, "metallic": 0.0, "roughness": 1.0}},
            "Model": {{"asset": "primitive:cube"}},
            "Transform": {{"translation": {{"x": {}, "y": {}, "z": {}}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}},
                          "scale": {{"x": {}, "y": {}, "z": {}}}}}}}}}"#,
            rgb[0], rgb[1], rgb[2], at[0], at[1], at[2], size[0], size[1], size[2]
        )
    };
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1,
        "resources": {{"AmbientLight": {{"color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "intensity": 1.0}}}},
        "entities": [
        {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0.1, "g": 0.1, "b": 0.1, "a": 1.0}},
                       "projection": {{"Perspective": {{"far": 100.0, "fov_y_degrees": 40.0, "near": 0.1}}}}}},
            "LookAt": {{"target": {{"x": 0, "y": 1.0, "z": 0}}, "up": {{"x": 0, "y": 1, "z": 0}}}},
            "Transform": {{"translation": {{"x": 0.0, "y": 1.0, "z": 4.0}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}},
                          "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
        {}, {}]}}"#,
        surface(
            2,
            "block",
            [0.95, 0.95, 0.95],
            [0.0, 1.0, block_z],
            [0.8, 0.8, 0.8]
        ),
        surface(3, "wall", [0.1, 0.12, 0.3], [0.0, 1.0, -12.0], [40.0, 20.0, 0.1]),
    );
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    sim.run(2);
    if let Some(d) = dof {
        sim.world.insert_resource(d);
    }
    sim
}

/// The largest change of any pixel that is exactly `color` in `off`, and how many there are.
fn worst_change(off: &[u8], on: &[u8], color: [u8; 3]) -> (u8, usize) {
    let (mut worst, mut n) = (0u8, 0usize);
    for (a, b) in off.as_chunks::<4>().0.iter().zip(on.as_chunks::<4>().0) {
        if a[..3] == color {
            n += 1;
            for c in 0..3 {
                worst = worst.max(a[c].abs_diff(b[c]));
            }
        }
    }
    (worst, n)
}

/// Focus on the block's front face: the wall behind it blurs, but no white reaches the wall around the
/// block's outline (every wall pixel keeps its colour, a flat colour blurred is the same
/// colour), and the block keeps its own pixels.
#[test]
fn a_sharp_subject_does_not_bleed_into_the_blurred_background() {
    let Some(gpu) = gpu() else { return };
    let off = draw(&gpu, &extract(&pattern(None, 0.0).world));
    let wall = rgb(&off, 8, 8);
    let block = rgb(&off, SIZE.0 / 2, SIZE.1 / 2);
    assert!(wall != block, "the pattern shows block and wall");
    for samples in [1, 4] {
        // The block's front face is 3.6 m from the camera.
        let focus = DepthOfField {
            focus_distance: 3.6,
            aperture: 16.0,
            max_blur: 24.0,
        };
        let off = draw_sized(&gpu, &extract(&pattern(None, 0.0).world), SIZE, samples);
        let on = draw_sized(&gpu, &extract(&pattern(Some(focus), 0.0).world), SIZE, samples);
        let (w, wall_pixels) = worst_change(&off, &on, wall);
        let (b, block_pixels) = worst_change(&off, &on, block);
        eprintln!(
            "{samples}x focus on the block: wall pixels {wall_pixels}, largest change {w}; block pixels {block_pixels}, largest change {b}"
        );
        assert!(wall_pixels > 20_000 && block_pixels > 2_000, "the pattern shows");
        assert!(w <= 2, "{samples}x: the block bleeds into the wall (change {w})");
        assert!(b <= 2, "{samples}x: the block in focus changed (change {b})");
    }
}

/// Focus on the wall with the block 2 m from the camera: the blurred block spreads over the
/// sharp wall around its outline (as a lens does), and the wall away from it keeps its colour.
#[test]
fn a_blurred_foreground_spreads_over_a_sharp_background() {
    let Some(gpu) = gpu() else { return };
    let focus = DepthOfField {
        focus_distance: 16.0,
        aperture: 2.0,
        max_blur: 12.0,
    };
    let off = draw(&gpu, &extract(&pattern(None, 2.0).world));
    let on = draw(&gpu, &extract(&pattern(Some(focus), 2.0).world));
    let wall = rgb(&off, 8, 8);
    // Wall pixels next to the block's outline get lighter; the image's corner does not.
    let row = SIZE.1 / 2;
    let edge = (0..SIZE.0 / 2)
        .rev()
        .find(|&x| rgb(&off, x, row) == wall)
        .unwrap();
    let lift = |px: &[u8], x: u32| -> i32 { rgb(px, x, row).iter().map(|&v| i32::from(v)).sum() };
    let spread = lift(&on, edge - 2) - lift(&off, edge - 2);
    let (corner, _) = worst_change(&off, &on, wall);
    eprintln!("near blur: wall beside the block lifted {spread} levels (sum of rgb)");
    assert!(
        spread > 30,
        "the blurred block does not spread over the wall ({spread})"
    );
    assert_eq!(
        rgb(&on, 4, 4),
        rgb(&off, 4, 4),
        "the wall far from the block changed"
    );
    assert!(corner > 30, "the wall near the block did not change");
}

/// Two eyes (each its own pass while it is on), render scale, a post shader and bloom all
/// draw with depth of field.
#[test]
fn works_in_stereo_with_render_scale_post_shader_and_bloom() {
    let Some(gpu) = gpu() else { return };
    let dof = scene_dof();
    let frame = extract(&scene(Some(dof)).world);
    let plain = extract(&scene(None).world);
    for samples in [1, 4] {
        let mut off = Offscreen::new(&gpu, SIZE.0, SIZE.1, samples, repo().join("examples"));
        // One-pass stereo where the device has it: depth of field makes it step aside.
        off.set_single_pass_stereo(&gpu, true);
        let stats = off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
        assert_eq!(stats.views, 2, "{samples}x: each eye in its own pass");
        let eye = off.read_pixels(&gpu).unwrap();
        off.render_eyes(&gpu, &plain, None, 2, 0.064).unwrap();
        let eye_plain = off.read_pixels(&gpu).unwrap();
        let (far_on, far_off) = (detail(&eye, FAR_BAND), detail(&eye_plain, FAR_BAND));
        assert!(
            far_on * 2 < far_off,
            "{samples}x: the eye's far wall is not blurred"
        );

        let one = draw_sized(&gpu, &frame, SIZE, samples);
        let mut scaled = frame.clone();
        scaled.scale = Some(engine_render::scale::ScaleSettings {
            scale: 0.75,
            sharpness: 0.0,
            foveation: 0.0,
        });
        let small = draw_sized(&gpu, &scaled, SIZE, samples);
        let d = diff(&small, &one, REFERENCE_THRESHOLD);
        eprintln!("{samples}x render scale 0.75 vs native: {d:?}");
        assert!(d.mean < 12.0, "{samples}x: {d:?}");

        // A post shader that passes the scene through: the same image as without it.
        let mut shaded = scene(Some(dof));
        shaded.world.insert_resource(engine_core::post::PostShader {
            shader: "pass".to_string(),
            params: Vec::new(),
        });
        let mut games = engine_core::shader::GameShaders::default();
        games.set("pass", "fn post(i: PostIn) -> vec3<f32> { return i.color; }");
        shaded.world.insert_resource(games);
        let through = draw_sized(&gpu, &extract(&shaded.world), SIZE, samples);
        let d = diff(&through, &one, REFERENCE_THRESHOLD);
        eprintln!("{samples}x pass-through post shader vs none: {d:?}");
        assert!(d.mean < 1.0, "{samples}x: {d:?}");

        let mut glowing = scene(Some(dof));
        glowing.world.insert_resource(engine_core::spatial::Bloom {
            threshold: 1.0,
            intensity: 0.3,
        });
        let bloom = draw_sized(&gpu, &extract(&glowing.world), SIZE, samples);
        assert!(
            detail(&bloom, FAR_BAND) * 2 < far_off,
            "{samples}x: bloom drops the blur"
        );
    }
}
