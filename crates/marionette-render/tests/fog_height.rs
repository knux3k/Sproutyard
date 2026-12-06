//! Fog with height (REN-10, decision 0397). GPU tests: they skip without a GPU unless
//! MARIONETTE_REQUIRE_GPU=1. The valley reference image is `fog-valley` in render.rs.
//!
//! Each test draws a small stage: a camera looking down -z at a flat wall (or at particles
//! only), with the camera and wall raised to a given height, so the fog along the middle
//! ray depends only on the height and the resources.

use marionette_core::spatial::FogHeight;
use marionette_core::{Sim, default_registry};
use marionette_render::{Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

const SIZE: (u32, u32) = (64, 36);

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

const FOG_BLUE: &str = r#""Fog": {"color": {"r": 0, "g": 0, "b": 1, "a": 1}, "density": 0.03}"#;

fn fog_height(base: f32, falloff: f32) -> String {
    format!(
        r#""FogHeight": {{"base": {base}, "falloff": {falloff},
            "sun_tint": {{"r": 1, "g": 0, "b": 0, "a": 1}}}}"#
    )
}

fn transform(x: f32, y: f32, z: f32, s: f32) -> String {
    format!(
        r#""Transform": {{"translation": {{"x": {x}, "y": {y}, "z": {z}}},
            "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": {s}, "y": {s}, "z": {s}}}}}"#
    )
}

/// The stage at `height`: camera at (0, height, 0) looking down -z; a white cube wall of
/// side 400 whose near face is `distance` meters away (none when 0); a sun whose light
/// travels along +z * `sun_z`; plus `extra` entities and `resources` (comma separated).
fn stage(height: f32, distance: f32, sun_z: f32, extra: &str, resources: &[&str]) -> Sim {
    let wall = if distance > 0.0 {
        format!(
            r#", {{"id": 3, "name": "wall", "components": {{
                "Model": {{"asset": "primitive:cube"}},
                "Material": {{"base_color": {{"r": 0.5, "g": 0.5, "b": 0.5, "a": 1}}, "metallic": 0, "roughness": 1}},
                {}}}}}"#,
            transform(0.0, height, -distance - 200.0, 400.0)
        )
    } else {
        String::new()
    };
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1,
        "resources": {{ "AmbientLight": {{"color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "intensity": 1}}
            {more} }},
        "entities": [
          {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}},
              "projection": {{"Perspective": {{"far": 1000.0, "fov_y_degrees": 40.0, "near": 0.1}}}}}},
            {cam}}}}},
          {{"id": 2, "name": "sun", "components": {{
            "DirectionalLight": {{"color": {{"r": 1, "g": 1, "b": 1, "a": 1}},
              "direction": {{"x": 0, "y": 0, "z": {sun_z}}}, "illuminance": 0.0}}}}}}
          {wall}
          {extra}
        ]}}"#,
        more = resources.iter().map(|r| format!(", {r}")).collect::<String>(),
        cam = transform(0.0, height, 0.0, 1.0),
    );
    Sim::from_text(&text, None, default_registry(), 1).unwrap()
}

fn draw(gpu: &Gpu, sim: &Sim) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, SIZE.0, SIZE.1, 1, repo().join("examples"));
    off.render(gpu, &extract(&sim.world), None).unwrap();
    off.read_pixels(gpu).unwrap()
}

/// The middle pixel's red, green and blue.
fn middle(pixels: &[u8]) -> [u8; 3] {
    let i = ((SIZE.1 / 2 * SIZE.0 + SIZE.0 / 2) * 4) as usize;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

#[test]
fn fog_height_is_read_only_beside_fog() {
    let alone = stage(1.0, 20.0, 1.0, "", &[&fog_height(1.0, 0.3)]);
    assert!(extract(&alone.world).fog_height.is_none());
    let fog = stage(1.0, 20.0, 1.0, "", &[FOG_BLUE]);
    assert!(extract(&fog.world).fog_height.is_none());
    let both = stage(1.0, 20.0, 1.0, "", &[FOG_BLUE, &fog_height(1.0, 0.3)]);
    let h = extract(&both.world).fog_height.unwrap();
    assert_eq!((h.base, h.falloff), (1.0, 0.3));
}

#[test]
fn fog_height_refuses_a_falloff_of_zero() {
    let mut value = FogHeight {
        base: 0.0,
        falloff: 0.0,
        sun_tint: marionette_core::spatial::Color {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        },
    };
    let err = marionette_core::spatial::check_fog_height(&mut value).unwrap_err();
    assert!(err.contains("falloff"), "{err}");
    value.falloff = 0.1;
    assert!(marionette_core::spatial::check_fog_height(&mut value).is_ok());
}

#[test]
fn without_fog_fog_height_draws_nothing() {
    let Some(gpu) = gpu() else { return };
    let plain = draw(&gpu, &stage(1.0, 20.0, 1.0, "", &[]));
    let alone = draw(&gpu, &stage(1.0, 20.0, 1.0, "", &[&fog_height(1.0, 0.3)]));
    assert!(plain == alone, "FogHeight without Fog changed the image");
}

#[test]
fn fog_thins_above_its_base() {
    let Some(gpu) = gpu() else { return };
    let fh = fog_height(1.0, 0.3);
    // Plain fog: the same at any height.
    let low = middle(&draw(&gpu, &stage(0.5, 40.0, 1.0, "", &[FOG_BLUE])));
    let high = middle(&draw(&gpu, &stage(30.0, 40.0, 1.0, "", &[FOG_BLUE])));
    assert_eq!(low, high, "plain fog depends on height");
    // Below the base, height fog is the plain fog (full density along a level ray).
    let low_h = middle(&draw(&gpu, &stage(0.5, 40.0, -1.0, "", &[FOG_BLUE, &fh])));
    assert!(
        low_h.iter().zip(low).all(|(a, b)| a.abs_diff(b) <= 2),
        "below the base: {low_h:?} vs plain {low:?}"
    );
    // 29 m above the base it has thinned to almost nothing: the wall shows its own grey.
    let high_h = middle(&draw(&gpu, &stage(30.0, 40.0, -1.0, "", &[FOG_BLUE, &fh])));
    assert!(
        high_h[2] < low_h[2] && high_h[0].abs_diff(high_h[2]) <= 3,
        "above the base: {high_h:?}, below: {low_h:?}"
    );
}

#[test]
fn fog_warms_toward_the_sun() {
    let Some(gpu) = gpu() else { return };
    let thick = r#""Fog": {"color": {"r": 0, "g": 0, "b": 1, "a": 1}, "density": 0.5}"#;
    let fh = fog_height(10.0, 0.1);
    // Light travelling +z comes from -z, where the camera looks: the fog is the tint.
    let toward = middle(&draw(&gpu, &stage(0.5, 60.0, 1.0, "", &[thick, &fh])));
    assert!(toward[0] > 250 && toward[2] < 5, "toward the sun: {toward:?}");
    // The sun behind the camera: the plain fog color.
    let away = middle(&draw(&gpu, &stage(0.5, 60.0, -1.0, "", &[thick, &fh])));
    assert!(away[0] < 5 && away[2] > 250, "away from the sun: {away:?}");
    // Into the bloom target the tint is mapped like the fog color, so it comes out the same.
    let bloom = r#""Bloom": {"threshold": 1.0, "intensity": 0.0}"#;
    let tone = r#""ToneMapping": {"exposure": 1.0}"#;
    let hdr = middle(&draw(
        &gpu,
        &stage(0.5, 60.0, 1.0, "", &[thick, &fh, bloom, tone]),
    ));
    let ldr = middle(&draw(&gpu, &stage(0.5, 60.0, 1.0, "", &[thick, &fh, tone])));
    assert!(
        hdr.iter().zip(ldr).all(|(a, b)| a.abs_diff(b) <= 3),
        "bloom target: {hdr:?}, final target: {ldr:?}"
    );
}

#[test]
fn particles_are_fogged_only_with_fog_height() {
    let Some(gpu) = gpu() else { return };
    let smoke = format!(
        r#", {{"id": 4, "name": "smoke", "components": {{
            {},
            "ParticleEmitter": {{"rate": 50.0, "lifetime": 10.0, "speed": 0.0, "spread_degrees": 0.0,
              "radius": 0.0, "gravity": 0.0, "start_size": 12.0, "end_size": 12.0,
              "start_color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "end_color": {{"r": 1, "g": 1, "b": 1, "a": 1}},
              "image": "builtin:white", "blend": "Alpha", "seed": 1}}}}}}"#,
        transform(0.0, 0.5, -40.0, 1.0)
    );
    let run = |resources: &[&str]| {
        let mut sim = stage(0.5, 0.0, -1.0, &smoke, resources);
        sim.run(30);
        middle(&draw(&gpu, &sim))
    };
    let clear = run(&[]);
    assert!(clear.iter().all(|c| *c > 250), "particles drawn: {clear:?}");
    // Plain fog never fogged particles, and still does not.
    assert_eq!(run(&[FOG_BLUE]), clear);
    // With height fog they turn toward the fog color like models at that distance.
    let fogged = run(&[FOG_BLUE, &fog_height(1.0, 0.3)]);
    assert!(
        fogged[0] < 200 && fogged[2] > fogged[0],
        "fogged particles: {fogged:?}"
    );
}
