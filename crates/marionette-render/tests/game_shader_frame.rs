//! Frame values and light functions for game shaders (decision 0706): a game sets
//! `GameShaderFrame` once per frame and every game shader reads it in both stages; a shader
//! with its own lighting model reads the scene's lights through named functions. GPU tests
//! skip without an adapter unless MARIONETTE_REQUIRE_GPU=1.

use marionette_core::shader::{GameShaderFrame, GameShaders};
use marionette_core::{Sim, default_registry};
use marionette_render::{Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

const W: u32 = 160;
const H: u32 = 90;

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

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Top-down camera 12 m up, a sun leaning toward +x (or none), ambient 0.2, shadows, a 16 m
/// floor drawn with the shader `own`, and a 2 m cube at x = -2 raised 2 m that casts a shadow
/// toward +x.
fn stage(sun: bool) -> Sim {
    let sun = if sun {
        r#"{"id": 2, "name": "sun", "components": {
            "DirectionalLight": {"direction": {"x": 0.6, "y": -1, "z": 0}, "color": {"r": 1, "g": 1, "b": 1, "a": 1}, "illuminance": 1.0}}},"#
    } else {
        ""
    };
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1,
        "resources": {{ "AmbientLight": {{"color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "intensity": 0.2}},
          "Shadows": {{"resolution": 1024, "distance": 20.0, "softness": 1.0}} }},
        "entities": [
          {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}},
              "projection": {{"Perspective": {{"far": 100.0, "fov_y_degrees": 60.0, "near": 0.1}}}}}},
            "LookAt": {{"target": {{"x": 0, "y": 0, "z": 0}}, "up": {{"x": 0, "y": 0, "z": -1}}}},
            "Transform": {{"translation": {{"x": 0, "y": 12, "z": 0.01}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
          {sun}
          {{"id": 3, "name": "floor", "components": {{
            "Model": {{"asset": "primitive:plane"}}, "ShaderMaterial": {{"shader": "own", "params": [], "textures": []}},
            "Transform": {{"translation": {{"x": 0, "y": 0, "z": 0}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 16, "y": 1, "z": 16}}}}}}}},
          {{"id": 4, "name": "box", "components": {{
            "Model": {{"asset": "primitive:cube"}},
            "Transform": {{"translation": {{"x": -2, "y": 2, "z": 0}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 2, "y": 2, "z": 2}}}}}}}}
        ]}}"#
    );
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    sim.world
        .get_resource_or_insert_with(GameShaders::default)
        .set("own", OWN);
    sim
}

/// An unlit shader with its own lighting: Lambert from the light functions, times a colour
/// the vertex stage takes from frame value 1, times frame value 0 as a mask, plus the sky.
const OWN: &str = r#"
fn vertex(v: ptr<function, Vertex>) {
    (*v).color = game_frame.values[1];
}
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    let l = main_light_direction();
    let sun = main_light_color() * max(dot(i.normal, l), 0.0) * main_light_shadow(i.world_pos, i.normal);
    let lit = (sun + sky_light(i.normal) + local_light_diffuse(i.world_pos, i.normal, i.normal)) * i.color.rgb;
    (*s).base_color = vec4<f32>(lit * game_frame.values[0].xyz, 1.0);
    (*s).unlit = 1.0;
}
"#;

fn render(gpu: &Gpu, sim: &Sim) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, W, H, 4, repo().join("examples"));
    off.render(gpu, &extract(&sim.world), None).unwrap();
    off.read_pixels(gpu).unwrap()
}

fn rgb(px: &[u8], x: u32, y: u32) -> [i32; 3] {
    let i = ((y * W + x) * 4) as usize;
    [px[i] as i32, px[i + 1] as i32, px[i + 2] as i32]
}

/// Pixel column of world x (12 m up, 60 degree vertical view, 160x90).
fn col(x: f32) -> u32 {
    let half_h = 12.0 * 30f32.to_radians().tan();
    (80.0 + x / half_h * 45.0).round() as u32
}

/// Linear 0..1 to the 8-bit sRGB value the target stores.
fn srgb(c: f32) -> i32 {
    let s = if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as i32
}

fn set_frame(sim: &mut Sim, mask: [f32; 4], colour: [f32; 4]) {
    let mut values = GameShaderFrame::default();
    values.values[0] = mask;
    values.values[1] = colour;
    sim.world.insert_resource(values);
}

#[test]
fn frame_values_reach_both_stages_and_follow_updates() {
    let Some(gpu) = gpu() else { return };
    let mut sim = stage(true);
    // No GameShaderFrame: every value is zero, so the mask blacks the floor out.
    let px = render(&gpu, &sim);
    assert_eq!(rgb(&px, col(5.0), H / 2), [0, 0, 0], "values default to zero");
    // Mask green only, colour white from the vertex stage.
    set_frame(&mut sim, [0.0, 1.0, 0.0, 0.0], [1.0, 1.0, 1.0, 1.0]);
    let px = render(&gpu, &sim);
    let g = rgb(&px, col(5.0), H / 2);
    assert!(
        g[0] == 0 && g[2] == 0 && g[1] > 150,
        "green through the mask: {g:?}"
    );
    // The vertex stage's value changes the colour on the next frame.
    set_frame(&mut sim, [1.0, 1.0, 1.0, 0.0], [0.0, 0.0, 1.0, 1.0]);
    let px = render(&gpu, &sim);
    let b = rgb(&px, col(5.0), H / 2);
    assert!(
        b[0] == 0 && b[1] == 0 && b[2] > 150,
        "blue from the vertex stage: {b:?}"
    );
}

#[test]
fn light_functions_give_the_main_light_its_shadow_and_the_sky() {
    let Some(gpu) = gpu() else { return };
    let mut sim = stage(true);
    set_frame(&mut sim, [1.0; 4], [1.0; 4]);
    let px = render(&gpu, &sim);
    // In the open: the sun at its angle (n.l = 1 / |(0.6, 1)|) plus the ambient 0.2.
    let ndl = 1.0 / (0.36f32 + 1.0).sqrt();
    let open = rgb(&px, col(5.0), H / 2);
    let want = srgb((ndl + 0.2).min(1.0));
    assert!((open[0] - want).abs() <= 3, "lit floor {open:?}, want {want}");
    // In the box's shadow (toward +x): only the sky is left.
    let shade = rgb(&px, col(-2.0 + 2.0 * 0.6 + 1.3), H / 2);
    let sky = srgb(0.2);
    assert!(
        (shade[0] - sky).abs() <= 6,
        "shadowed floor {shade:?}, want about {sky}"
    );
    // No sun: the functions give no light, no shadow, and the sky alone.
    let mut dark = stage(false);
    set_frame(&mut dark, [1.0; 4], [1.0; 4]);
    let px = render(&gpu, &dark);
    let amb = rgb(&px, col(5.0), H / 2);
    assert!((amb[0] - sky).abs() <= 3, "sky only {amb:?}, want {sky}");
}
