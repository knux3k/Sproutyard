//! Lights and shadows in 2D (decisions 0444 and 0445, package TWO-3), checked on pixels:
//! darkness and lights, a wall's shadow and its lit edge, plain layers above `top_layer`, a
//! normal map, and a scene without `Darkness2d` drawn exactly as before. GPU tests: they
//! skip without an adapter unless SPROUTYARD_REQUIRE_GPU=1.
//!
//! The stage: a 64 x 64 target, an orthographic camera 32 world units high, so one world unit
//! is two pixels and world (x, y) is pixel (32 + 2x, 32 - 2y). The floor is one white sprite
//! filling the view.

use engine_core::image::{GameImage, GameImages};
use engine_core::{Sim, default_registry};
use engine_render::{Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

const W: u32 = 64;
const H: u32 = 64;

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

fn transform(x: f32, y: f32) -> String {
    format!(
        r#""Transform": {{"translation": {{"x": {x}, "y": {y}, "z": 0}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}"#
    )
}

fn floor(id: u64, layer: i32, extra: &str) -> String {
    format!(
        r#"{{"id": {id}, "components": {{
            "Sprite": {{"image": "game:white", "size": {{"x": 32, "y": 32}}, "color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "layer": {layer}}},
            {}{extra}}}}}"#,
        transform(0.0, 0.0)
    )
}

fn light(id: u64, at: (f32, f32), radius: f32, shadows: bool) -> String {
    format!(
        r#"{{"id": {id}, "components": {{
            "Light2d": {{"color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "intensity": 1, "radius": {radius}, "falloff": 1, "shadows": {shadows}}},
            {}}}}}"#,
        transform(at.0, at.1)
    )
}

/// A wall from (x, -h) to (x, h).
fn wall(id: u64, x: f32, h: f32) -> String {
    format!(
        r#"{{"id": {id}, "components": {{
            "Occluder2d": {{"points": [{{"x": 0, "y": {}}}, {{"x": 0, "y": {h}}}], "closed": false}},
            {}}}}}"#,
        -h,
        transform(x, 0.0)
    )
}

const DARK: &str =
    r#""Darkness2d": {"ambient": {"r": 0.1, "g": 0.1, "b": 0.1, "a": 1}, "top_layer": 5, "edge_light": 0}"#;

fn stage(resources: &str, entities: &[String]) -> Sim {
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1, "resources": {{{resources}}},
        "entities": [
          {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}},
              "projection": {{"Orthographic": {{"height": 32.0, "near": 0.1, "far": 100.0}}}}}},
            "Transform": {{"translation": {{"x": 0, "y": 0, "z": 10}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
          {}
        ]}}"#,
        entities.join(",\n")
    );
    Sim::from_text(&text, None, default_registry(), 1).unwrap()
}

fn image(w: u32, h: u32, texel: impl Fn(u32, u32) -> [u8; 4]) -> GameImage {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            rgba.extend_from_slice(&texel(x, y));
        }
    }
    GameImage {
        width: w,
        height: h,
        rgba,
        nearest: true,
    }
}

fn draw(gpu: &Gpu, sim: &mut Sim, images: &[(&str, GameImage)]) -> Vec<u8> {
    let store = &mut sim.world.get_resource_or_insert_with(GameImages::default);
    store.set("white", image(2, 2, |_, _| [255; 4])).unwrap();
    for (name, img) in images {
        store.set(name, img.clone()).unwrap();
    }
    let mut off = Offscreen::new(gpu, W, H, 1, repo().join("examples"));
    off.render(gpu, &extract(&sim.world), None).unwrap();
    off.read_pixels(gpu).unwrap()
}

/// The red channel at world (x, y).
fn red(px: &[u8], x: f32, y: f32) -> u8 {
    let (cx, cy) = ((32.0 + 2.0 * x) as u32, (32.0 - 2.0 * y) as u32);
    px[((cy * W + cx) * 4) as usize]
}

#[test]
fn without_darkness_lights_and_occluders_change_no_pixel() {
    let Some(gpu) = gpu() else { return };
    let plain = draw(&gpu, &mut stage("", &[floor(2, 0, "")]), &[]);
    let with = draw(
        &gpu,
        &mut stage(
            "",
            &[
                floor(2, 0, r#", "SpriteNormal": {"image": "game:white"}"#),
                light(3, (0.0, 0.0), 8.0, true),
                wall(4, 2.0, 4.0),
            ],
        ),
        &[],
    );
    assert!(plain == with, "a scene without Darkness2d must draw as before");
    assert_eq!(red(&plain, 0.0, 0.0), 255);
}

#[test]
fn darkness_dims_and_a_light_brightens_toward_its_centre() {
    let Some(gpu) = gpu() else { return };
    let px = draw(
        &gpu,
        &mut stage(DARK, &[floor(2, 0, ""), light(3, (-6.0, 0.0), 8.0, false)]),
        &[],
    );
    let (far, near, centre) = (red(&px, 10.0, 10.0), red(&px, -1.0, 0.0), red(&px, -6.0, 0.0));
    // Ambient 0.1 (linear) is about 89 in sRGB; the centre adds the full light.
    assert!((80..=100).contains(&far), "far {far}");
    assert!(near > far && centre > near, "{far} {near} {centre}");
    assert_eq!(centre, 255);
}

#[test]
fn a_wall_shadows_what_is_behind_it_and_edge_light_lights_its_face() {
    let Some(gpu) = gpu() else { return };
    let scene = |edge: f32| {
        let res = DARK.replace(r#""edge_light": 0"#, &format!(r#""edge_light": {edge}"#));
        stage(
            &res,
            &[
                floor(2, 0, ""),
                light(3, (-6.0, 0.0), 14.0, true),
                wall(4, 0.0, 3.0),
            ],
        )
    };
    let px = draw(&gpu, &mut scene(0.0), &[]);
    let (front, behind, beside) = (red(&px, -1.0, 0.0), red(&px, 2.0, 0.0), red(&px, 2.0, 8.0));
    assert!(front > 150, "in front of the wall {front}");
    assert!(
        (80..=100).contains(&behind),
        "behind the wall: ambient only, {behind}"
    );
    assert!(beside > 120, "past the wall's end {beside}");
    // With edge light, a strip just behind the wall is lit, and far behind stays dark.
    let px = draw(&gpu, &mut scene(1.5), &[]);
    assert!(red(&px, 0.75, 0.0) > 150, "{}", red(&px, 0.75, 0.0));
    assert!((80..=100).contains(&red(&px, 4.0, 0.0)), "{}", red(&px, 4.0, 0.0));
}

#[test]
fn layers_above_top_layer_are_drawn_plain() {
    let Some(gpu) = gpu() else { return };
    let px = draw(&gpu, &mut stage(DARK, &[floor(2, 6, "")]), &[]);
    assert_eq!(red(&px, 10.0, 10.0), 255);
}

#[test]
fn a_normal_map_turns_away_from_the_light() {
    let Some(gpu) = gpu() else { return };
    // Left half faces left (-x), right half faces right (+x); the light is to the right.
    let normal = image(2, 1, |x, _| {
        if x == 0 {
            [0, 128, 128, 255]
        } else {
            [255, 128, 128, 255]
        }
    });
    let px = draw(
        &gpu,
        &mut stage(
            DARK,
            &[
                floor(2, 0, r#", "SpriteNormal": {"image": "game:normal"}"#),
                light(3, (20.0, 0.0), 40.0, false),
            ],
        ),
        &[("normal", normal)],
    );
    let (away, toward) = (red(&px, -2.0, 0.0), red(&px, 2.0, 0.0));
    assert!((80..=100).contains(&away), "facing away: ambient only, {away}");
    assert!(toward > 150, "facing the light {toward}");
}
