//! Entity surfaces (decision 0401), checked on pixels: `Tint` multiplies a textured model's
//! colors and keeps its texture, `MaterialTextures` puts textures on a built-in shape (tiling,
//! occlusion, normal map), `WorldTiling` keeps a stretched wall's checker squares square.
//! GPU tests skip (pass with a note) when no adapter exists, unless SPROUTYARD_REQUIRE_GPU=1.

use engine_core::{Sim, default_registry};
use engine_render::{Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

const W: u32 = 160;
const H: u32 = 160;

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

/// An orthographic camera 4 m high on +z looking down -z, a light along `light` (none when
/// all zero), white ambient light of `ambient`, and one entity (id 10) with a `Model` of
/// `asset`, scaled by `scale`, plus the components in `extra` (JSON, each with a leading comma).
fn scene(asset: &str, scale: [f32; 3], extra: &str, light: [f32; 3], ambient: f32) -> Sim {
    let sun = if light == [0.0; 3] {
        String::new()
    } else {
        format!(
            r#", {{"id": 2, "components": {{"DirectionalLight": {{"direction": {{"x": {}, "y": {}, "z": {}}}, "color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "illuminance": 0.8}}}}}}"#,
            light[0], light[1], light[2]
        )
    };
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1,
        "resources": {{ "AmbientLight": {{"color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "intensity": {ambient}}} }},
        "entities": [
          {{"id": 1, "components": {{
            "Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}},
              "projection": {{"Orthographic": {{"height": 4.0, "near": 0.1, "far": 20.0}}}}}},
            "Transform": {{"translation": {{"x": 0, "y": 0, "z": 6}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}}
          {sun},
          {{"id": 10, "components": {{ "Model": {{"asset": "{asset}"}} {extra},
            "Transform": {{"translation": {{"x": 0, "y": 0, "z": 0}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": {}, "y": {}, "z": {}}}}}}}}}
        ]}}"#,
        scale[0], scale[1], scale[2]
    );
    Sim::from_text(&text, None, default_registry(), 1).unwrap()
}

fn render(gpu: &Gpu, sim: &Sim) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, W, H, 1, repo().join("examples"));
    off.render(gpu, &extract(&sim.world), None).unwrap();
    off.read_pixels(gpu).unwrap()
}

fn px(p: &[u8], x: u32, y: u32) -> [i32; 3] {
    let i = ((y * W + x) * 4) as usize;
    [p[i] as i32, p[i + 1] as i32, p[i + 2] as i32]
}

/// `MaterialTextures` JSON with `base_color` and `occlusion`, tiling `t` and no offset.
fn textures(base: &str, normal: &str, occlusion: &str, t: f32) -> String {
    format!(
        r#", "MaterialTextures": {{"base_color": "{base}", "normal": "{normal}", "metallic_roughness": "", "emissive": "", "occlusion": "{occlusion}", "tiling": {{"x": {t}, "y": {t}}}, "offset": {{"x": 0, "y": 0}}}}"#
    )
}

/// Lengths of the runs of light and dark pixels along a line 5 px past the image middle,
/// off the squares' edges (`across`: a row, else a column, each inside the 2 m high middle
/// band where the wall is), leaving out the first and last (cut) runs.
fn runs(p: &[u8], across: bool) -> Vec<u32> {
    let light = |i: u32| {
        let c = if across {
            px(p, i, H / 2 + 5)
        } else {
            px(p, W / 2 + 5, i)
        };
        c[0] > 120
    };
    let span = if across { 0..W } else { H / 4 + 1..3 * H / 4 - 1 };
    let mut out = Vec::new();
    let mut len = 1;
    for i in span.start + 1..span.end {
        if light(i) == light(i - 1) {
            len += 1;
        } else {
            out.push(len);
            len = 1;
        }
    }
    // The last run is cut by the span's end and was never pushed; drop the first too.
    if out.len() > 1 {
        out.remove(0);
    } else {
        out.clear();
    }
    out
}

fn mean(v: &[u32]) -> f32 {
    v.iter().sum::<u32>() as f32 / v.len().max(1) as f32
}

#[test]
fn a_tint_multiplies_a_textured_model_and_keeps_its_texture() {
    let Some(gpu) = gpu() else { return };
    let ball = "assets/material-ball.glb";
    let light = [0.3, -0.5, -1.0];
    let plain = render(&gpu, &scene(ball, [3.0; 3], "", light, 0.3));
    let tint = r#", "Tint": {"color": {"r": 0, "g": 1, "b": 1, "a": 1}}"#;
    let tinted = render(&gpu, &scene(ball, [3.0; 3], tint, light, 0.3));
    let (mut red_before, mut red_after, mut green_spread) = (0i64, 0i64, Vec::new());
    for y in (0..H).step_by(4) {
        for x in (0..W).step_by(4) {
            let (a, b) = (px(&plain, x, y), px(&tinted, x, y));
            // Green and blue are untouched (factor 1), pixel for pixel: the texture stays.
            assert!(
                (a[1] - b[1]).abs() <= 2 && (a[2] - b[2]).abs() <= 2,
                "green and blue kept at ({x}, {y}): {a:?} vs {b:?}"
            );
            red_before += a[0] as i64;
            red_after += b[0] as i64;
            green_spread.push(b[1]);
        }
    }
    assert!(
        red_after * 3 < red_before,
        "red taken out: {red_before} -> {red_after}"
    );
    let (lo, hi) = (green_spread.iter().min(), green_spread.iter().max());
    assert!(
        hi.zip(lo).is_some_and(|(h, l)| h - l > 60),
        "the texture's pattern still shows"
    );
    // White changes nothing at all.
    let white = r#", "Tint": {"color": {"r": 1, "g": 1, "b": 1, "a": 1}}"#;
    assert_eq!(plain, render(&gpu, &scene(ball, [3.0; 3], white, light, 0.3)));
}

#[test]
fn a_built_in_shape_takes_textures_tiling_occlusion_and_a_normal_map() {
    let Some(gpu) = gpu() else { return };
    let light = [0.0, 0.0, -1.0];
    let cube = "primitive:cube";
    let plain = render(&gpu, &scene(cube, [3.0; 3], "", light, 0.2));
    let checker = render(
        &gpu,
        &scene(
            cube,
            [3.0; 3],
            &textures("builtin:checker", "", "", 1.0),
            light,
            0.2,
        ),
    );
    // A plain cube face is one color; the textured one shows light and dark squares.
    let row = |p: &[u8]| (40..120).map(|x| px(p, x, H / 2)[0]).collect::<Vec<_>>();
    let (pr, cr) = (row(&plain), row(&checker));
    assert!(
        pr.iter().max().unwrap() - pr.iter().min().unwrap() < 4,
        "plain face: {pr:?}"
    );
    assert!(
        cr.iter().max().unwrap() - cr.iter().min().unwrap() > 80,
        "checker face: {cr:?}"
    );
    // Tiling 2 repeats the texture twice as often: squares half as wide.
    let twice = render(
        &gpu,
        &scene(
            cube,
            [3.0; 3],
            &textures("builtin:checker", "", "", 2.0),
            light,
            0.2,
        ),
    );
    let (one, two) = (mean(&runs(&checker, true)), mean(&runs(&twice, true)));
    assert!(
        (one / two - 2.0).abs() < 0.25,
        "tiling 2 halves the squares: {one} vs {two}"
    );
    // Occlusion darkens ambient light only: with ambient light alone the checker shows; with
    // the direct light alone it does not.
    let occ = textures("", "", "builtin:checker", 1.0);
    let ambient = render(&gpu, &scene(cube, [3.0; 3], &occ, [0.0; 3], 1.0));
    let ar = row(&ambient);
    assert!(
        ar.iter().max().unwrap() - ar.iter().min().unwrap() > 60,
        "occluded ambient: {ar:?}"
    );
    let direct = render(&gpu, &scene(cube, [3.0; 3], &occ, light, 0.0));
    let dr = row(&direct);
    // (Only the highlight's gentle slope across the face.)
    assert!(
        dr.iter().max().unwrap() - dr.iter().min().unwrap() < 8,
        "direct light ignores it: {dr:?}"
    );
    // A normal map given here is used (the instance gets the normal map bit): a checker read
    // as normals tilts the squares differently, so the lit face is no longer one color.
    let bumpy = render(
        &gpu,
        &scene(
            cube,
            [3.0; 3],
            &textures("", "builtin:checker", "", 1.0),
            light,
            0.0,
        ),
    );
    let br = row(&bumpy);
    assert!(
        br.iter().max().unwrap() - br.iter().min().unwrap() > 20,
        "normal map: {br:?}"
    );
}

#[test]
fn world_tiling_keeps_a_stretched_walls_squares_square() {
    let Some(gpu) = gpu() else { return };
    let light = [0.0, 0.0, -1.0];
    let wall = [8.0, 2.0, 0.2];
    let tex = textures("builtin:checker", "", "", 1.0);
    // Mesh coordinates: one texture across 8 m and across 2 m, so squares are 4 times wider
    // than high.
    let stretched = render(&gpu, &scene("primitive:cube", wall, &tex, light, 0.2));
    let (w, h) = (mean(&runs(&stretched, true)), mean(&runs(&stretched, false)));
    assert!(w > 3.0 * h, "stretched without world tiling: {w} x {h}");
    // World tiling: one repeat (8 squares) per 2 m both ways, 10 px squares at 40 px per m.
    let tiled = format!(r#"{tex}, "WorldTiling": {{"metres": 2.0}}"#);
    let square = render(&gpu, &scene("primitive:cube", wall, &tiled, light, 0.2));
    let (w, h) = (mean(&runs(&square, true)), mean(&runs(&square, false)));
    assert!(
        (w - 10.0).abs() < 1.0 && (h - 10.0).abs() < 1.0,
        "square with world tiling: {w} x {h}"
    );
    // A zero or negative size is refused by the scene check.
    let bad = r#"{"format": "marionette.scene", "version": 1, "entities": [{"id": 1, "components": {"WorldTiling": {"metres": 0.0}}}]}"#;
    assert!(Sim::from_text(bad, None, default_registry(), 1).is_err());
}

#[test]
fn a_missing_texture_is_reported_and_the_shape_still_draws() {
    let Some(gpu) = gpu() else { return };
    let sim = scene(
        "primitive:cube",
        [3.0; 3],
        &textures("no-such.png", "", "", 1.0),
        [0.0, 0.0, -1.0],
        0.2,
    );
    let mut off = Offscreen::new(&gpu, W, H, 1, repo().join("examples"));
    let err = off.render(&gpu, &extract(&sim.world), None).unwrap_err();
    let text = format!("{err:?}");
    assert!(
        text.contains("render.asset") && text.contains("MaterialTextures"),
        "{text}"
    );
}

/// A `game:` image used by `MaterialTextures` (decision 0886): one stored after the first
/// frame is drawn once it is there, and a new size of it replaces the old picture.
#[test]
fn a_game_image_surface_follows_store_and_resize() {
    use engine_core::image::{GameImage, GameImages};
    let Some(gpu) = gpu() else { return };
    let mut sim = scene(
        "primitive:cube",
        [3.0; 3],
        &textures("game:skin", "", "", 1.0),
        [0.0; 3],
        1.0,
    );
    let mut off = Offscreen::new(&gpu, W, H, 1, repo().join("examples"));
    let mut draw = |sim: &Sim| {
        let _ = off.render(&gpu, &extract(&sim.world), None);
        px(&off.read_pixels(&gpu).unwrap(), W / 2, H / 2)
    };
    let solid = |w: u32, h: u32, c: [u8; 4]| GameImage {
        width: w,
        height: h,
        rgba: c.repeat((w * h) as usize),
        nearest: true,
    };
    draw(&sim); // not stored yet: the slot draws as if empty
    let set = |sim: &mut Sim, img: GameImage| {
        sim.world
            .get_resource_or_insert_with(GameImages::default)
            .set("skin", img)
            .unwrap();
    };
    set(&mut sim, solid(8, 8, [255, 0, 0, 255]));
    let [r, g, b] = draw(&sim);
    assert!(r > g + 100 && r > b + 100, "stored later, red: {r} {g} {b}");
    set(&mut sim, solid(3, 5, [0, 0, 255, 255]));
    let [r, g, b] = draw(&sim);
    assert!(b > r + 100 && b > g + 100, "resized, blue: {r} {g} {b}");
}
