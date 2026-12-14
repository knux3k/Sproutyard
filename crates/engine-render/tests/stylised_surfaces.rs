//! Stylised surfaces from the snippet library (REN-19, decision 0752): toonish but detailed
//! light, rim and hit flash, inverted-hull outline, dissolve, matcap and gradient maps, each
//! named with `// @include` (decision 0751) in a few lines of game shader.
//!
//! GPU tests skip without an adapter unless SPROUTYARD_REQUIRE_GPU=1. Set
//! SPROUTYARD_UPDATE_REFERENCES=1 to rewrite the reference images
//! (`examples/reference/stylised-*.png`). Every scene is built here; no example scene changes.

use engine_core::image::{GameImage, GameImages};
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

/// Toon light: three bands, slightly soft edges, the ball's normal map kept in full.
const TOON: &str = "// @include toon
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    toon_surface(s, i, 3.0, 0.08, 1.0);
}
";

/// The same bands with the bumps left out: flat cel (to show what `detail` keeps).
const FLAT: &str = "// @include toon
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    toon_surface(s, i, 3.0, 0.08, 0.0);
}
";

/// Toon light with a cool rim.
const TOON_RIM: &str = "// @include toon
// @include rim
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    toon_surface(s, i, 3.0, 0.08, 1.0);
    rim_light(s, i, vec3<f32>(0.35, 0.5, 0.9), 0.3, 0.15);
}
";

/// The hull drawn round a toon model: its back faces pushed out 2 cm, near black.
const HULL: &str = "// @include outline
// @cull front
// @no_shadows
fn vertex(v: ptr<function, Vertex>) {
    outline_push(v, 0.02);
}
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    outline_color(s, vec3<f32>(0.02, 0.015, 0.03));
}
";

/// A hit flash at k = params[0].
const FLASH: &str = "// @include toon
// @include rim
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    toon_surface(s, i, 3.0, 0.08, 1.0);
    rim_flash(s, i, vec3<f32>(2.0, 0.35, 0.1), game.params[0].x);
}
";

/// Half burned away with an orange edge; its shadow burns away too.
const DISSOLVE: &str = "// @include dissolve
// @cut_shadows
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    let n = dissolve_noise(i.world_pos * 6.0);
    dissolve_cut(s, n, game.params[0].x, 0.08, vec3<f32>(4.0, 1.4, 0.3));
}
";

/// Lit by a matcap image in slot tex1 instead of the lights.
const MATCAP: &str = "// @include matcap
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    matcap_surface(s, i, tex1, game_samp, 1.0);
}
";

/// How lit the surface is, through a three-colour ramp, times the texture's detail.
const GRADIENT: &str = "// @include gradient
// @include color
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    let x = gradient_light(s, i) * 0.85;
    let ramp = gradient_3(x, vec3<f32>(0.08, 0.05, 0.25), vec3<f32>(0.75, 0.3, 0.35), vec3<f32>(1.0, 0.9, 0.6));
    let detail = color_luma((*s).base_color.rgb) / 0.6;
    (*s).base_color = vec4<f32>(ramp * clamp(detail, 0.6, 1.2), 1.0);
    (*s).unlit = 1.0;
}
";

/// One material ball (normal-mapped and textured, `assets/material-ball.glb`) per look, side
/// by side at `xs`, on a grey floor, a sun from the left and a warm lamp on
/// the right. `balls`: (shader name, params, textures, outlined).
fn scene(balls: &[(&str, &str, &str, bool)], xs: &[f32], wide: bool) -> Sim {
    let mut entities = String::new();
    let mut id = 10;
    for (k, (shader, params, textures, outlined)) in balls.iter().enumerate() {
        let x = xs[k];
        let ball = |shader: &str, params: &str, textures: &str| {
            format!(
                r#",{{"id": {{ID}}, "components": {{"Model": {{"asset": "assets/material-ball.glb"}},
                "ShaderMaterial": {{"shader": "{shader}", "params": [{params}], "textures": [{textures}]}},
                "Transform": {{"translation": {{"x": {x}, "y": 0.4, "z": 0}}, {ID}, "scale": {{"x": 1.2, "y": 1.2, "z": 1.2}}}}}}}}"#
            )
        };
        entities.push_str(&ball(shader, params, textures).replace("{ID}", &id.to_string()));
        id += 1;
        if *outlined {
            entities.push_str(&ball("hull", "", "").replace("{ID}", &id.to_string()));
            id += 1;
        }
    }
    let (eye, fov) = if wide {
        ("0, 1.4, 5.2", 50)
    } else {
        ("0, 0.9, 2.4", 45)
    };
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1,
        "resources": {{ "AmbientLight": {{"color": {{"r": 0.6, "g": 0.7, "b": 1, "a": 1}}, "intensity": 0.25}},
            "Shadows": {{"resolution": 2048, "distance": 12.0, "softness": 0.5}} }},
        "entities": [
          {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0.16, "g": 0.18, "b": 0.24, "a": 1}},
              "projection": {{"Perspective": {{"far": 60.0, "fov_y_degrees": {fov}.0, "near": 0.1}}}}}},
            "LookAt": {{"target": {{"x": 0, "y": 0.35, "z": 0}}, "up": {{"x": 0, "y": 1, "z": 0}}}},
            "Transform": {{"translation": {{"x": {}, "y": {}, "z": {}}}, {ID}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
          {{"id": 2, "name": "sun", "components": {{
            "DirectionalLight": {{"direction": {{"x": 0.9, "y": -0.7, "z": -0.1}}, "color": {{"r": 1, "g": 0.96, "b": 0.88, "a": 1}}, "illuminance": 1.0}}}}}},
          {{"id": 3, "name": "lamp", "components": {{
            "PointLight": {{"color": {{"r": 1, "g": 0.55, "b": 0.25, "a": 1}}, "intensity": 3.0, "range": 4.0}},
            "Transform": {{"translation": {{"x": 1.6, "y": 0.9, "z": 1.0}}, {ID}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
          {{"id": 4, "name": "floor", "components": {{"Model": {{"asset": "primitive:plane"}},
            "Material": {{"base_color": {{"r": 0.42, "g": 0.42, "b": 0.45, "a": 1}}, "metallic": 0.0, "roughness": 0.9}},
            "Transform": {{"translation": {{"x": 0, "y": -0.2, "z": 0}}, {ID}, "scale": {{"x": 20, "y": 1, "z": 20}}}}}}}}
          {entities}
        ]}}"#,
        eye.split(", ").next().unwrap_or("0"),
        eye.split(", ").nth(1).unwrap_or("0"),
        eye.split(", ").nth(2).unwrap_or("0"),
    );
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    let mut shaders = GameShaders::default();
    for (name, src) in [
        ("toon", TOON),
        ("flat", FLAT),
        ("toon_rim", TOON_RIM),
        ("hull", HULL),
        ("flash", FLASH),
        ("dissolve", DISSOLVE),
        ("matcap", MATCAP),
        ("gradient", GRADIENT),
    ] {
        shaders.set(name, src);
    }
    sim.world.insert_resource(shaders);
    let mut images = GameImages::default();
    images.set("clay", clay_matcap()).unwrap();
    sim.world.insert_resource(images);
    sim
}

/// A 64 x 64 clay matcap made in code: a lit sphere, warm light from the upper left, cool
/// bounce from below, a soft highlight. Values in 0 to 255, about 128 for "as bright as the
/// texture" (the snippet doubles it).
fn clay_matcap() -> GameImage {
    let n = 64u32;
    let mut rgba = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let u = (x as f32 + 0.5) / n as f32 * 2.0 - 1.0;
            let v = 1.0 - (y as f32 + 0.5) / n as f32 * 2.0;
            let r2 = (u * u + v * v).min(1.0);
            let z = (1.0 - r2).sqrt();
            let l = [-0.5f32, 0.6, 0.62];
            let d = (u * l[0] + v * l[1] + z * l[2]).max(0.0);
            let bounce = (-v).max(0.0) * 0.25;
            let spec = d.powf(24.0) * 0.5;
            let c = [
                0.18 + 0.75 * d + 0.05 * bounce + spec,
                0.16 + 0.68 * d + 0.1 * bounce + spec,
                0.17 + 0.55 * d + 0.3 * bounce + spec,
            ];
            for ch in c {
                rgba.push((ch * 0.65 * 255.0).clamp(0.0, 255.0) as u8);
            }
            rgba.push(255);
        }
    }
    GameImage {
        width: n,
        height: n,
        rgba,
        nearest: false,
    }
}

fn render_at(gpu: &Gpu, sim: &Sim, w: u32, h: u32) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, w, h, 4, repo().join("examples"));
    off.render(gpu, &extract(&sim.world), None).unwrap();
    off.read_pixels(gpu).unwrap()
}

fn render(gpu: &Gpu, sim: &Sim) -> Vec<u8> {
    let px = render_at(gpu, sim, W, H);
    if let Ok(dir) = std::env::var("STYLISED_DUMP") {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = std::thread::current().name().unwrap_or("x").replace("::", "-");
        std::fs::write(format!("{dir}/{name}-{n}.png"), encode_png(W, H, &px)).unwrap();
    }
    px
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

/// Mean brightness step between horizontal neighbours in a box: small fine detail (bumps)
/// raises it, flat bands keep it low.
fn fine_detail(px: &[u8], x0: u32, x1: u32, y0: u32, y1: u32) -> f32 {
    let grey = |x: u32, y: u32| {
        let i = ((y * W + x) * 4) as usize;
        (i32::from(px[i]) * 2 + i32::from(px[i + 1]) * 5 + i32::from(px[i + 2])) / 8
    };
    let mut sum = 0i64;
    for y in y0..y1 {
        for x in x0..x1 {
            sum += i64::from((grey(x + 1, y) - grey(x, y)).abs());
        }
    }
    sum as f32 / ((x1 - x0) * (y1 - y0)) as f32
}

fn one(shader: &str, params: &str, textures: &str, outlined: bool) -> Sim {
    scene(&[(shader, params, textures, outlined)], &[0.0], false)
}

#[test]
fn toon_light_falls_in_bands_and_keeps_the_detail() {
    let Some(gpu) = gpu() else { return };
    let toon = render(&gpu, &one("toon", "", "", false));
    let flat = render(&gpu, &one("flat", "", "", false));
    check_reference("stylised-toon", &toon, &gpu);
    check_reference("stylised-toon-flat", &flat, &gpu);
    // The ball's middle: flat cel loses the normal map's bumps, detail keeps them.
    let (x0, x1, y0, y1) = (W / 2 - 30, W / 2 + 30, H / 2 - 30, H / 2 + 20);
    let (df, dt) = (
        fine_detail(&flat, x0, x1, y0, y1),
        fine_detail(&toon, x0, x1, y0, y1),
    );
    eprintln!("fine detail: flat {df:.2}, detailed {dt:.2}");
    assert!(
        dt > df * 1.2,
        "the bumps show inside the bands: {dt:.2} vs {df:.2}"
    );
    assert!(toon != flat);
}

#[test]
fn rim_outline_and_flash() {
    let Some(gpu) = gpu() else { return };
    let rim = render(&gpu, &one("toon_rim", "", "", true));
    check_reference("stylised-rim-outline", &rim, &gpu);
    let plain = render(&gpu, &one("toon", "", "", false));
    assert!(rim != plain, "rim and outline change the picture");
    let off = render(&gpu, &one("flash", "0", "", false));
    let on = render(&gpu, &one("flash", "1", "", false));
    check_reference("stylised-flash", &on, &gpu);
    assert!(off == plain, "a flash of 0 is the plain toon look");
    // Mean red minus blue over the ball's middle.
    let red = |px: &[u8]| {
        let mut sum = 0i64;
        for y in H / 2 - 20..H / 2 + 20 {
            for x in W / 2 - 20..W / 2 + 20 {
                let i = ((y * W + x) * 4) as usize;
                sum += i64::from(px[i]) - i64::from(px[i + 2]);
            }
        }
        sum / 1600
    };
    eprintln!("red minus blue: off {}, on {}", red(&off), red(&on));
    assert!(red(&on) > red(&off) + 30, "the flash glows red");
}

#[test]
fn dissolve_burns_away_with_a_glowing_edge() {
    let Some(gpu) = gpu() else { return };
    let whole = render(&gpu, &one("dissolve", "0", "", false));
    let half = render(&gpu, &one("dissolve", "0.5", "", false));
    let gone = render(&gpu, &one("dissolve", "1", "", false));
    check_reference("stylised-dissolve", &half, &gpu);
    let empty = render(&gpu, &scene(&[], &[], false));
    assert!(gone == empty, "amount 1 leaves nothing, its shadow included");
    assert!(whole != half && half != gone);
}

#[test]
fn matcap_and_gradient_maps() {
    let Some(gpu) = gpu() else { return };
    let matcap = render(&gpu, &one("matcap", "", r#""builtin:white", "game:clay""#, false));
    check_reference("stylised-matcap", &matcap, &gpu);
    let gradient = render(&gpu, &one("gradient", "", "", false));
    check_reference("stylised-gradient", &gradient, &gpu);
}

#[test]
fn all_looks_side_by_side() {
    let Some(gpu) = gpu() else { return };
    let balls = [
        ("toon", "", "", false),
        ("toon_rim", "", "", true),
        ("dissolve", "0.45", "", false),
        ("matcap", "", r#""builtin:white", "game:clay""#, false),
        ("gradient", "", "", false),
    ];
    let px = render(&gpu, &scene(&balls, &[-2.6, -1.3, 0.0, 1.3, 2.6], true));
    check_reference("stylised-all", &px, &gpu);
}

/// Costs for the package's record (run by hand: `--ignored --nocapture`): one ball filling
/// most of a 1920x1080 frame with the standard material, then each look, per frame on this
/// machine.
#[test]
#[ignore = "a measurement, run by hand"]
fn cost_of_each_look() {
    let Some(gpu) = gpu() else { return };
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
    // The standard material: the same ball with a shader that changes nothing.
    let mut base = one("toon", "", "", false);
    base.world
        .resource_mut::<GameShaders>()
        .set("toon", "fn surface(s: ptr<function, Surface>, i: SurfaceIn) {}");
    let standard = time(&base);
    eprintln!("standard material: {standard:.1} ms a frame");
    for (name, params, textures, outlined) in [
        ("toon", "", "", false),
        ("toon_rim", "", "", false),
        ("toon_rim", "", "", true),
        ("flash", "1", "", false),
        ("dissolve", "0.5", "", false),
        ("matcap", "", r#""builtin:white", "game:clay""#, false),
        ("gradient", "", "", false),
    ] {
        let t = time(&one(name, params, textures, outlined));
        eprintln!(
            "{name}{}: {t:.1} ms ({:+.1} ms)",
            if outlined { " + outline" } else { "" },
            t - standard
        );
    }
}
