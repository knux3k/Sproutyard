//! The gaps a game that draws with its own shaders meets (REN-15, decisions 0596 and 0597):
//! shadows cut by a shader, images of numbers and layers, blended game-shaded draws sorted
//! with the rest, smaller levels of game images, and a choice of tone curve.
//!
//! GPU tests skip without an adapter unless SPROUTYARD_REQUIRE_GPU=1. Set
//! SPROUTYARD_UPDATE_REFERENCES=1 to rewrite the reference images
//! (`examples/reference/game-shader-*.png`, `examples/reference/tone-*.png`). Every scene is
//! built here; no example scene changes.

use engine_core::image::{GameImage, GameImages, ImageFormat, ImageLayout};
use engine_core::shader::GameShaders;
use engine_core::{Sim, default_registry};
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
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

const ID: &str = r#""rotation": {"x": 0, "y": 0, "z": 0, "w": 1}"#;

/// A camera at `eye` looking at `target` (up +y unless looking straight down, then -z), the
/// sun leaning toward +x, `resources` (JSON members, each with a leading comma) and
/// `entities` (JSON objects, ids from 10).
fn scene(eye: [f32; 3], target: [f32; 3], resources: &str, entities: &[String]) -> Sim {
    let up = if eye[0] == target[0] && (eye[2] - target[2]).abs() < 0.1 {
        "{\"x\": 0, \"y\": 0, \"z\": -1}"
    } else {
        "{\"x\": 0, \"y\": 1, \"z\": 0}"
    };
    let v = |p: [f32; 3]| format!(r#"{{"x": {}, "y": {}, "z": {}}}"#, p[0], p[1], p[2]);
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1,
        "resources": {{ "AmbientLight": {{"color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "intensity": 0.25}} {resources} }},
        "entities": [
          {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0.1, "g": 0.12, "b": 0.2, "a": 1}},
              "projection": {{"Perspective": {{"far": 100.0, "fov_y_degrees": 60.0, "near": 0.1}}}}}},
            "LookAt": {{"target": {}, "up": {up}}},
            "Transform": {{"translation": {}, {ID}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
          {{"id": 2, "name": "sun", "components": {{
            "DirectionalLight": {{"direction": {{"x": 0.6, "y": -1, "z": 0.2}}, "color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "illuminance": 1.0}}}}}}
          {}
        ]}}"#,
        v(target),
        v(eye),
        entities.iter().map(|e| format!(",{e}")).collect::<String>()
    );
    Sim::from_text(&text, None, default_registry(), 1).unwrap()
}

/// A model entity: `asset` at `at` scaled by `scale`, with optional extra components.
fn model(id: u32, asset: &str, at: [f32; 3], scale: [f32; 3], extra: &str) -> String {
    format!(
        r#"{{"id": {id}, "components": {{ "Model": {{"asset": "{asset}"}} {extra},
            "Transform": {{"translation": {{"x": {}, "y": {}, "z": {}}}, {ID}, "scale": {{"x": {}, "y": {}, "z": {}}}}}}}}}"#,
        at[0], at[1], at[2], scale[0], scale[1], scale[2]
    )
}

fn grey(v: f32) -> String {
    format!(
        r#", "Material": {{"base_color": {{"r": {v}, "g": {v}, "b": {v}, "a": 1}}, "metallic": 0.0, "roughness": 0.9}}"#
    )
}

fn shader_on(name: &str, params: &str, textures: &str) -> String {
    format!(r#", "ShaderMaterial": {{"shader": "{name}", "params": [{params}], "textures": [{textures}]}}"#)
}

fn with_shader(sim: &mut Sim, name: &str, source: &str) {
    sim.world
        .get_resource_or_insert_with(GameShaders::default)
        .set(name, source);
}

fn images(sim: &mut Sim) -> bevy_ecs::world::Mut<'_, GameImages> {
    sim.world.get_resource_or_insert_with(GameImages::default)
}

fn render(gpu: &Gpu, sim: &Sim) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, W, H, 4, repo().join("examples"));
    off.render(gpu, &extract(&sim.world), None).unwrap();
    let px = off.read_pixels(gpu).unwrap();
    if let Ok(dir) = std::env::var("GAPS_DUMP") {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = std::thread::current().name().unwrap_or("x").replace("::", "-");
        std::fs::write(format!("{dir}/{name}-{n}.png"), encode_png(W, H, &px)).unwrap();
    }
    px
}

fn rgb(px: &[u8], x: u32, y: u32) -> [i32; 3] {
    let i = ((y * W + x) * 4) as usize;
    [px[i] as i32, px[i + 1] as i32, px[i + 2] as i32]
}

fn luma(p: [i32; 3]) -> f32 {
    0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32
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

/// Straight down from 12 m: pixel of world (x, z) at 320x180 with a 60 degree view.
fn top_down_pixel(x: f32, z: f32) -> (u32, u32) {
    let half = 12.0 * 30f32.to_radians().tan();
    (
        (160.0 + x / half * 90.0).round() as u32,
        (90.0 + z / half * 90.0).round() as u32,
    )
}

const TOP: [f32; 3] = [0.0, 12.0, 0.01];
const SHADOWS: &str = r#", "Shadows": {"resolution": 2048, "distance": 12.0, "softness": 0.0}"#;

/// Leaves: round holes cut by the surface function, so the light falls through.
const LEAVES: &str = r#"
// @double_sided
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    let c = fract(i.world_pos.xz * 1.5) - vec2<f32>(0.5);
    if (length(c) > 0.32) {
        discard;
    }
    (*s).base_color = vec4<f32>(0.2, 0.55, 0.15, 1.0);
}
"#;

fn tree(cut: bool) -> Sim {
    tree_with(cut, "", &[])
}

fn tree_with(cut: bool, resources: &str, more: &[String]) -> Sim {
    // A trunk and a flat crown of leaves 4 m up at x = -4; the sun throws the crown's
    // shadow 2.4 m toward +x, clear of the crown as seen from above.
    let mut entities = vec![
        model(
            10,
            "primitive:plane",
            [0.0, 0.0, 0.0],
            [16.0, 1.0, 16.0],
            &grey(0.45),
        ),
        model(
            11,
            "primitive:cube",
            [-4.0, 2.0, 0.0],
            [0.3, 4.0, 0.3],
            &grey(0.3),
        ),
        model(
            12,
            "primitive:plane",
            [-4.0, 4.0, 0.0],
            [3.0, 1.0, 3.0],
            &shader_on("leaves", "", ""),
        ),
    ];
    entities.extend_from_slice(more);
    let mut sim = scene(TOP, [0.0, 0.0, 0.0], &format!("{SHADOWS}{resources}"), &entities);
    let source = if cut {
        format!("// @cut_shadows{LEAVES}")
    } else {
        LEAVES.to_string()
    };
    with_shader(&mut sim, "leaves", &source);
    sim
}

/// Lit share of the floor under the crown's shadow: the sun moves it 0.6 m toward +x and
/// 0.2 m toward +z per metre down, so the crown 4 m up shades x -3.1 to -0.1, z -0.7 to 2.3.
fn lit_share(px: &[u8]) -> f32 {
    let open = luma(rgb(px, top_down_pixel(4.0, 4.0).0, top_down_pixel(4.0, 4.0).1));
    let mut lit = 0;
    let mut all = 0;
    for k in 0..24 {
        for j in 0..24 {
            let (x, z) = (-2.8 + k as f32 * 0.1, -0.4 + j as f32 * 0.1);
            let (c, r) = top_down_pixel(x, z);
            all += 1;
            if luma(rgb(px, c, r)) > 0.8 * open {
                lit += 1;
            }
        }
    }
    lit as f32 / all as f32
}

#[test]
fn a_cut_out_crown_casts_a_leaf_shaped_shadow() {
    let Some(gpu) = gpu() else { return };
    let solid = render(&gpu, &tree(false));
    let cut = render(&gpu, &tree(true));
    let (solid_lit, cut_lit) = (lit_share(&solid), lit_share(&cut));
    eprintln!("lit under the crown: solid {solid_lit}, cut {cut_lit}");
    assert!(
        solid_lit < 0.15,
        "without the option the crown's shadow is solid: {solid_lit}"
    );
    assert!(
        cut_lit > 0.35,
        "with `// @cut_shadows` light falls through the holes: {cut_lit}"
    );
    check_reference("game-shader-cut-shadow", &cut, &gpu);
}

/// Heights near 1,000 m in 0.25 m steps: 8-bit colour and halves cannot hold them, 32-bit
/// floats can.
fn height(i: usize, j: usize) -> [f32; 2] {
    [1000.0 + i as f32 * 0.25, -500.0 + j as f32 * 0.125]
}

/// Paints the floor from a 16 x 16 two-channel 32-bit height image, one texel per metre,
/// read with `textureLoad` (a `data` slot).
const SLOPE: &str = r#"
// @texture tex0 data
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    let t = clamp(vec2<i32>(floor(i.world_pos.xz + vec2<f32>(8.0))), vec2<i32>(0), vec2<i32>(15));
    let h = textureLoad(tex0, t, 0).rg;
    (*s).base_color = vec4<f32>((h.x - 1000.0) / 4.0, (h.y + 500.0) / 2.0, 0.1, 1.0);
    (*s).unlit = 1.0;
}
"#;

fn srgb8(linear: f32) -> i32 {
    let c = linear.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as i32
}

#[test]
fn a_slope_is_painted_from_a_32_bit_height_image() {
    let Some(gpu) = gpu() else { return };
    let mut sim = scene(
        TOP,
        [0.0, 0.0, 0.0],
        "",
        &[model(
            10,
            "primitive:plane",
            [0.0, 0.0, 0.0],
            [16.0, 1.0, 16.0],
            &shader_on("slope", "", "\"game:heights\""),
        )],
    );
    with_shader(&mut sim, "slope", SLOPE);
    let values: Vec<f32> = (0..16)
        .flat_map(|j| (0..16).flat_map(move |i| height(i, j)))
        .collect();
    let img = GameImage::from_f32(16, 16, ImageFormat::Rg32Float, &values);
    images(&mut sim)
        .set_layout("heights", img, ImageLayout::data(ImageFormat::Rg32Float))
        .unwrap();
    let px = render(&gpu, &sim);
    // Texel (i, j) covers world x in [i - 8, i - 7], z in [j - 8, j - 7]; its centre is drawn.
    for j in 3..13 {
        for i in 2..14 {
            let (c, r) = top_down_pixel(i as f32 - 7.5, j as f32 - 7.5);
            let [hx, hy] = height(i, j);
            let want = [srgb8((hx - 1000.0) / 4.0), srgb8((hy + 500.0) / 2.0)];
            let got = rgb(&px, c, r);
            assert!(
                (got[0] - want[0]).abs() <= 2 && (got[1] - want[1]).abs() <= 2,
                "texel {i},{j}: drawn {got:?}, worked out {want:?}"
            );
        }
    }
    check_reference("game-shader-height", &px, &gpu);
}

/// Three layers of halves, read as one `texture_2d_array` (layer by band of x).
#[test]
fn layers_and_halves_bind_to_declared_slots_and_misuse_is_an_error() {
    let Some(gpu) = gpu() else { return };
    let bands = r#"
// @texture tex0 data layers
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    let layer = clamp(i32(floor((i.world_pos.x + 6.0) / 4.0)), 0, 2);
    let v = textureLoad(tex0, vec2<i32>(0, 0), layer, 0).r;
    (*s).base_color = vec4<f32>(v, 0.0, 1.0 - v, 1.0);
    (*s).unlit = 1.0;
}
"#;
    let mut sim = scene(
        TOP,
        [0.0, 0.0, 0.0],
        "",
        &[model(
            10,
            "primitive:plane",
            [0.0, 0.0, 0.0],
            [12.0, 1.0, 12.0],
            &shader_on("bands", "", "\"game:stack\""),
        )],
    );
    with_shader(&mut sim, "bands", bands);
    with_shader(
        &mut sim,
        "plain",
        "fn surface(s: ptr<function, Surface>, i: SurfaceIn) {}\n",
    );
    let stack = GameImage::from_f32(1, 1, ImageFormat::R16Float, &[0.0, 0.5, 1.0]);
    let layout = ImageLayout {
        layers: 3,
        ..ImageLayout::data(ImageFormat::R16Float)
    };
    images(&mut sim).set_layout("stack", stack, layout).unwrap();
    let exact = GameImage::from_f32(1, 1, ImageFormat::R32Float, &[2.0]);
    images(&mut sim)
        .set_layout("exact", exact, ImageLayout::data(ImageFormat::R32Float))
        .unwrap();
    let mut off = Offscreen::new(&gpu, W, H, 4, repo().join("examples"));
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    let px = off.read_pixels(&gpu).unwrap();
    for (x, v) in [(-4.0, 0.0), (0.0, 0.5), (4.0, 1.0)] {
        let (c, r) = top_down_pixel(x, 0.0);
        let [red, _, blue] = rgb(&px, c, r);
        let (want_red, want_blue) = (srgb8(v), srgb8(1.0 - v));
        assert!(
            (red - want_red).abs() <= 2 && (blue - want_blue).abs() <= 2,
            "layer at x {x}: {red} {blue}, want {want_red} {want_blue}"
        );
    }
    // A layered image in a plain slot, or 32-bit numbers in a filtered one, are refused
    // as diagnostics (the model then draws with the standard shader).
    for (image, word) in [("game:stack", "layers"), ("game:exact", "data")] {
        let mut frame = extract(&sim.world);
        frame.shader_materials[0].shader = "plain".into();
        frame.shader_materials[0].textures = vec![image.into()];
        let errors = off.render(&gpu, &frame, None).unwrap_err();
        assert!(format!("{errors:?}").contains(word), "{image}: {errors:?}");
    }
}

/// See-through panes: the colour and alpha from the params, lit by nothing.
const PANE: &str = r#"
// @blend alpha
// @sorted
// @double_sided
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    (*s).base_color = game.params[0];
    (*s).unlit = 1.0;
}
"#;

/// A red pane at z = -1 and a blue one at z = +1 that overlap on screen, seen from `side`
/// (+1: from +z, -1: from -z). The blue pane's material comes first in group order.
fn panes(side: f32, sorted: bool, extra: &str) -> Sim {
    let mut sim = scene(
        [0.0, 1.0, 7.0 * side],
        [0.0, 1.0, 0.0],
        extra,
        &[
            model(
                10,
                "primitive:cube",
                [0.4, 1.0, 1.0],
                [2.0, 2.0, 0.05],
                &shader_on("pane", "0, 0, 1, 0.6", ""),
            ),
            model(
                11,
                "primitive:cube",
                [-0.4, 1.0, -1.0],
                [2.0, 2.0, 0.05],
                &shader_on("pane", "1, 0, 0, 0.6", ""),
            ),
        ],
    );
    let source = if sorted {
        PANE.to_string()
    } else {
        PANE.replace("// @sorted\n", "")
    };
    with_shader(&mut sim, "pane", &source);
    sim
}

/// Red minus blue where the panes overlap (the middle of the picture).
fn front_red(px: &[u8]) -> i32 {
    let [r, _, b] = rgb(px, W / 2, H / 2);
    r - b
}

#[test]
fn crossing_blended_game_shaders_are_sorted_from_both_sides() {
    let Some(gpu) = gpu() else { return };
    let near_blue = render(&gpu, &panes(1.0, true, ""));
    let near_red = render(&gpu, &panes(-1.0, true, ""));
    assert!(
        front_red(&near_blue) < -40,
        "from +z the blue pane is in front: {}",
        front_red(&near_blue)
    );
    assert!(
        front_red(&near_red) > 40,
        "from -z the red pane is in front: {}",
        front_red(&near_red)
    );
    // In group order one of the two sides is wrong.
    let a = front_red(&render(&gpu, &panes(1.0, false, "")));
    let b = front_red(&render(&gpu, &panes(-1.0, false, "")));
    assert!(
        a.signum() == b.signum(),
        "group order is the same from both sides: {a} {b}"
    );
    check_reference("game-shader-sorted-front", &near_blue, &gpu);
    check_reference("game-shader-sorted-back", &near_red, &gpu);
    // At half resolution the order holds.
    let half = r#", "RenderScale": {"scale": 0.5, "sharpness": 0.0}"#;
    assert!(front_red(&render(&gpu, &panes(-1.0, true, half))) > 40);
}

/// Black and white stripes one texel wide, sampled with the shared filtering sampler.
const STRIPES: &str = r#"
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    (*s).base_color = textureSample(tex0, game_samp, i.world_pos.xz * 0.5);
    (*s).unlit = 1.0;
}
"#;

fn stripes(levels: bool) -> Sim {
    let mut sim = scene(
        [0.0, 0.6, 8.0],
        [0.0, 0.0, -30.0],
        "",
        &[model(
            10,
            "primitive:plane",
            [0.0, 0.0, -30.0],
            [60.0, 1.0, 80.0],
            &shader_on("stripes", "", "\"game:stripes\""),
        )],
    );
    with_shader(&mut sim, "stripes", STRIPES);
    let (w, h) = (64u32, 64u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for _y in 0..h {
        for x in 0..w {
            let v = if x % 2 == 0 { 255 } else { 0 };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let layout = ImageLayout {
        levels,
        ..ImageLayout::default()
    };
    let img = GameImage {
        width: w,
        height: h,
        rgba,
        nearest: false,
    };
    images(&mut sim).set_layout("stripes", img, layout).unwrap();
    sim
}

/// How much the far rows (above the middle of the picture, below the horizon) flicker:
/// the mean difference between neighbouring pixels.
fn shimmer(px: &[u8]) -> f32 {
    let mut sum = 0.0;
    let mut n = 0;
    for y in 92..110 {
        for x in 40..280 {
            sum += (luma(rgb(px, x, y)) - luma(rgb(px, x + 1, y))).abs();
            n += 1;
        }
    }
    sum / n as f32
}

#[test]
fn smaller_levels_keep_a_far_striped_image_from_shimmering() {
    let Some(gpu) = gpu() else { return };
    let plain = render(&gpu, &stripes(false));
    let levelled = render(&gpu, &stripes(true));
    let (a, b) = (shimmer(&plain), shimmer(&levelled));
    eprintln!("shimmer without levels {a}, with {b}");
    assert!(b < a * 0.5, "levels calm the far stripes: {a} -> {b}");
    // Updating the image makes its levels again (here: all white, so no stripes at all).
    let mut sim = stripes(true);
    images(&mut sim).update("stripes", |px| px.fill(255)).unwrap();
    let mut off = Offscreen::new(&gpu, W, H, 4, repo().join("examples"));
    off.render(&gpu, &extract(&stripes(true).world), None).unwrap();
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    let white = off.read_pixels(&gpu).unwrap();
    assert!(shimmer(&white) < 1.0, "updated levels: {}", shimmer(&white));
    check_reference("game-shader-levels-off", &plain, &gpu);
    check_reference("game-shader-levels-on", &levelled, &gpu);
}

/// Saturated and bright cubes under a strong sun, tone mapped with `curve` (none: no
/// `ToneCurve`, the filmic default).
fn tone_scene(curve: Option<&str>) -> Sim {
    let curve = curve.map_or(String::new(), |c| format!(r#", "ToneCurve": {{"kind": "{c}"}}"#));
    let colour = |r: f32, g: f32, b: f32| {
        format!(
            r#", "Material": {{"base_color": {{"r": {r}, "g": {g}, "b": {b}, "a": 1}}, "metallic": 0.0, "roughness": 0.8}}"#
        )
    };
    let mut sim = scene(
        [0.0, 3.0, 5.5],
        [0.0, 0.6, 0.0],
        &format!(r#", "ToneMapping": {{"exposure": 1.5}} {curve} {SHADOWS}"#),
        &[
            model(
                10,
                "primitive:plane",
                [0.0, 0.0, 0.0],
                [16.0, 1.0, 16.0],
                &grey(0.2),
            ),
            model(
                11,
                "primitive:cube",
                [-2.2, 0.75, 0.0],
                [1.5, 1.5, 1.5],
                &colour(0.9, 0.25, 0.05),
            ),
            model(
                12,
                "primitive:cube",
                [0.0, 0.75, 0.0],
                [1.5, 1.5, 1.5],
                &colour(0.1, 0.6, 0.9),
            ),
            model(
                13,
                "primitive:cube",
                [2.2, 0.75, 0.0],
                [1.5, 1.5, 1.5],
                &colour(0.95, 0.9, 0.2),
            ),
        ],
    );
    sim.run(1);
    sim
}

#[test]
fn each_tone_curve_draws_its_own_picture_and_filmic_is_the_default() {
    let Some(gpu) = gpu() else { return };
    let default = render(&gpu, &tone_scene(None));
    let filmic = render(&gpu, &tone_scene(Some("Filmic")));
    assert_eq!(
        default, filmic,
        "`ToneCurve` filmic is what tone mapping did before"
    );
    let neutral = render(&gpu, &tone_scene(Some("Neutral")));
    let off = render(&gpu, &tone_scene(Some("Off")));
    assert_ne!(filmic, neutral);
    assert_ne!(neutral, off);
    // The lit ground in front, a mid tone: filmic lifts it, neutral keeps it near what no
    // curve gives (less a small offset that deepens blacks).
    let (x, y) = (W / 2, H - 8);
    let (f, n, o) = (
        luma(rgb(&filmic, x, y)),
        luma(rgb(&neutral, x, y)),
        luma(rgb(&off, x, y)),
    );
    eprintln!("ground: filmic {f}, neutral {n}, none {o}");
    assert!(f > o + 10.0, "filmic lifts mid tones: {f} {o}");
    assert!(
        n <= o && o - n < 16.0,
        "below its shoulder neutral is near no curve: {n} {o}"
    );
    check_reference("tone-filmic", &filmic, &gpu);
    check_reference("tone-neutral", &neutral, &gpu);
    check_reference("tone-none", &off, &gpu);
}

/// Every part at once, both eyes: one pass draws what one pass per eye draws.
#[test]
fn every_part_draws_the_same_in_single_pass_stereo() {
    let Some(gpu) = gpu() else { return };
    let pane = model(
        20,
        "primitive:cube",
        [2.0, 1.0, 0.0],
        [2.0, 2.0, 0.05],
        &shader_on("pane", "1, 0, 0, 0.6", ""),
    );
    let tone = r#", "ToneMapping": {"exposure": 1.0}, "ToneCurve": {"kind": "Neutral"}"#;
    let mut sim = tree_with(true, tone, &[pane]);
    with_shader(&mut sim, "pane", PANE);
    let eyes = |single: bool| -> Option<Vec<u8>> {
        let mut off = Offscreen::new(&gpu, W, H, 4, repo().join("examples"));
        if !off.set_single_pass_stereo(&gpu, single) && single {
            return None;
        }
        let frame = extract(&sim.world);
        off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
        off.finish_loading();
        off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
        Some(off.read_pixels(&gpu).unwrap())
    };
    let two = eyes(false).unwrap();
    let Some(one) = eyes(true) else {
        eprintln!("skipping: no multiview on {}", gpu.describe());
        return;
    };
    let d = diff(&two, &one, REFERENCE_THRESHOLD);
    eprintln!("stereo: {d:?}");
    assert!(d.max <= 2, "single-pass stereo draws a different picture: {d:?}");
}

/// Costs for the package's record (run by hand: `--ignored --nocapture`): a shadow pass of
/// 1,024 cut-out casters against the same casters cast solid, and making the smaller levels
/// of a 1,024 x 1,024 colour image (one megapixel), per frame on this machine at 1920x1080.
#[test]
#[ignore = "a measurement, run by hand"]
fn cost_of_cut_shadows_and_levels() {
    let Some(gpu) = gpu() else { return };
    let grove = |cut: bool| {
        let mut crowns = Vec::new();
        for k in 0..1024u32 {
            let (x, z) = ((k % 32) as f32 * 0.45 - 7.0, (k / 32) as f32 * 0.45 - 7.0);
            crowns.push(model(
                100 + k,
                "primitive:plane",
                [x, 4.0, z],
                [0.4, 1.0, 0.4],
                &shader_on("leaves", "", ""),
            ));
        }
        crowns.push(model(
            10,
            "primitive:plane",
            [0.0, 0.0, 0.0],
            [16.0, 1.0, 16.0],
            &grey(0.45),
        ));
        let mut sim = scene(TOP, [0.0, 0.0, 0.0], SHADOWS, &crowns);
        let source = if cut {
            format!("// @cut_shadows{LEAVES}")
        } else {
            LEAVES.to_string()
        };
        with_shader(&mut sim, "leaves", &source);
        sim
    };
    let time = |sim: &Sim| {
        let mut off = Offscreen::new(&gpu, 1920, 1080, 4, repo().join("examples"));
        let frame = extract(&sim.world);
        for _ in 0..3 {
            off.render(&gpu, &frame, None).unwrap();
            off.read_pixels(&gpu).unwrap();
        }
        let start = std::time::Instant::now();
        for _ in 0..10 {
            off.render(&gpu, &frame, None).unwrap();
            off.read_pixels(&gpu).unwrap();
        }
        start.elapsed().as_secs_f64() * 100.0
    };
    let (solid, cut) = (time(&grove(false)), time(&grove(true)));
    eprintln!(
        "1,024 casters: solid {solid:.1} ms, cut {cut:.1} ms a frame ({:+.1} ms)",
        cut - solid
    );
    let picture = |levels: bool| {
        let mut sim = stripes(levels);
        let img = GameImage {
            width: 1024,
            height: 1024,
            rgba: vec![128; 1024 * 1024 * 4],
            nearest: false,
        };
        let layout = ImageLayout {
            levels,
            ..ImageLayout::default()
        };
        images(&mut sim).set_layout("stripes", img, layout).unwrap();
        sim
    };
    // Each frame writes the image again, so each frame makes its levels again.
    let rewrite = |levels: bool| {
        let mut sim = picture(levels);
        let mut off = Offscreen::new(&gpu, 1920, 1080, 4, repo().join("examples"));
        off.render(&gpu, &extract(&sim.world), None).unwrap();
        let start = std::time::Instant::now();
        for k in 0..10u8 {
            images(&mut sim).update("stripes", |px| px.fill(k)).unwrap();
            off.render(&gpu, &extract(&sim.world), None).unwrap();
            off.read_pixels(&gpu).unwrap();
        }
        start.elapsed().as_secs_f64() * 100.0
    };
    let (plain, levelled) = (rewrite(false), rewrite(true));
    eprintln!(
        "1 MP image written each frame: {plain:.1} ms, with levels {levelled:.1} ms ({:+.1} ms)",
        levelled - plain
    );
}

/// Paints every value itself, by the way the surface faces.
const PAINTED: &str = r#"
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    (*s).base_color = vec4<f32>(i.normal * 0.5 + 0.5, 1.0);
    (*s).metallic = 0.0;
    (*s).roughness = 0.7;
    (*s).normal = i.normal;
    (*s).emissive = vec3<f32>(0.0);
    (*s).unlit = game.params[0].x;
}
"#;

/// Changes nothing: the picture is what `Surface` starts as.
const STARTED: &str = "fn surface(s: ptr<function, Surface>, i: SurfaceIn) {}\n";

/// `asset` drawn with `source`, seen from the front.
fn front(gpu: &Gpu, asset: &str, source: &str, params: &str, resources: &str) -> Vec<u8> {
    let ball = model(10, asset, [0.0; 3], [2.0; 3], &shader_on("own", params, ""));
    let mut sim = scene([0.0, 0.5, 5.0], [0.0; 3], resources, &[ball]);
    with_shader(&mut sim, "own", source);
    render(gpu, &sim)
}

/// `// @own_material` (decision 0994): a shader that sets every value draws the same picture
/// with and without it, lit or not, on a model whose material has images.
#[test]
fn a_shader_that_paints_everything_draws_the_same_with_its_own_material() {
    let Some(gpu) = gpu() else { return };
    for unlit in ["0", "1"] {
        let ball = "assets/material-ball.glb";
        let plain = front(&gpu, ball, PAINTED, unlit, "");
        let own = front(&gpu, ball, &format!("// @own_material{PAINTED}"), unlit, "");
        assert!(plain == own, "the option changed the picture (unlit {unlit})");
        assert_ne!(rgb(&own, W / 2, H / 2), rgb(&own, 2, 2), "the model is drawn");
    }
}

/// `// @own_material`: `Surface` starts from the instance's numbers, so the material's images
/// do not show, and its alpha cutoff cuts nothing, with coverage or without.
#[test]
fn an_own_material_shows_no_images_and_is_not_cut_out() {
    let Some(gpu) = gpu() else { return };
    let own = format!("// @own_material\n{STARTED}");
    let ball = "assets/material-ball.glb";
    assert!(
        front(&gpu, ball, STARTED, "", "") != front(&gpu, ball, &own, "", ""),
        "the ball's images show without the option"
    );
    // The fence is a flat panel with slits: how much of the view it covers.
    let covered = |source: &str, resources: &str| {
        let px = front(&gpu, "assets/fence.glb", source, "", resources);
        let sky = rgb(&px, 2, 2);
        (0..W * H).filter(|i| rgb(&px, i % W, i / W) != sky).count()
    };
    let cutouts = r#", "AntiAliasing": {"post": false, "specular": 0.0, "cutouts": true}"#;
    let (cut, whole) = (covered(STARTED, ""), covered(&own, ""));
    assert!(whole > cut + cut / 10, "cut {cut} pixels, whole {whole}");
    assert_eq!(whole, covered(&own, cutouts), "coverage does not cut it either");
}

/// `// @own_material`: the shader's own `discard` cuts as before, in the picture and, with
/// `// @cut_shadows`, in the shadow.
#[test]
fn an_own_material_shader_still_discards() {
    let Some(gpu) = gpu() else { return };
    for cut in [false, true] {
        let shot = |own: bool| {
            let mut sim = tree(cut);
            let lines = [("// @own_material\n", own), ("// @cut_shadows\n", cut)];
            let options: String = lines.iter().filter(|l| l.1).map(|l| l.0).collect();
            with_shader(&mut sim, "leaves", &format!("{options}{LEAVES}"));
            render(&gpu, &sim)
        };
        let own = shot(true);
        assert!(
            own == shot(false),
            "the option changed the leaves (cut shadows {cut})"
        );
        // Round leaves of 0.21 m stand every 2/3 m; between them the floor shows.
        let green = |x: f32, z: f32| {
            let half = 8.0 * 30f32.to_radians().tan(); // the crown is 8 m under the camera
            let at = |v: f32, mid: f32| (mid + v / half * 90.0).round() as u32;
            let p = rgb(&own, at(x, 160.0), at(z, 90.0));
            p[1] > p[0] + 30
        };
        assert!(!green(-4.0, 0.0), "the hole is cut");
        assert!(green(-4.0 + 1.0 / 3.0, 1.0 / 3.0), "the leaf is there");
    }
}

/// Costs for decision 0994's record (run by hand: `--ignored --nocapture`): 24 screen-filling
/// planes, farthest first and nearest first, painted by a shader that reads a material with
/// images, with and without `// @own_material`, per frame on this machine.
#[test]
#[ignore = "a measurement, run by hand"]
fn cost_of_an_own_material() {
    let Some(gpu) = gpu() else { return };
    for nearest_first in [false, true] {
        let sheets: Vec<String> = (0..24u32)
            .map(|k| {
                let depth = if nearest_first { k } else { 23 - k };
                // Models draw in the order of their ids.
                let at = [0.0, 6.0 - depth as f32 * 0.2, 0.0];
                model(
                    10 + k,
                    "primitive:plane",
                    at,
                    [40.0, 1.0, 40.0],
                    &shader_on("own", "1", ""),
                )
            })
            .collect();
        let mut sim = scene(TOP, [0.0; 3], "", &sheets);
        let mut time = |source: &str| {
            with_shader(&mut sim, "own", source);
            let mut off = Offscreen::new(&gpu, 1920, 1080, 4, repo().join("examples"));
            let frame = extract(&sim.world);
            for _ in 0..2 {
                off.render(&gpu, &frame, None).unwrap();
                off.read_pixels(&gpu).unwrap();
            }
            let start = std::time::Instant::now();
            for _ in 0..5 {
                off.render(&gpu, &frame, None).unwrap();
                off.read_pixels(&gpu).unwrap();
            }
            start.elapsed().as_secs_f64() * 200.0
        };
        let (plain, own) = (time(PAINTED), time(&format!("// @own_material{PAINTED}")));
        eprintln!("nearest first {nearest_first}: {plain:.1} ms, own material {own:.1} ms a frame");
    }
}
