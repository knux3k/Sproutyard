//! GPU tests of clustered point and spot lights (decisions 0380, 0381): every one of 256
//! lights reaches the ground under it, the clustered path draws what the uniform path draws,
//! and render scale and both eyes see the same lights. They skip (pass with a note) when no
//! GPU adapter exists, unless MARIONETTE_REQUIRE_GPU=1.

use marionette_core::{Sim, default_registry};
use marionette_render::compare::{REFERENCE_THRESHOLD, diff};
use marionette_render::{Gpu, Offscreen, RenderStats, extract};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const W: u32 = 640;
const H: u32 = 360;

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

fn scene(name: &str) -> Value {
    let text = std::fs::read_to_string(repo().join("examples").join(name)).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn sim(json: &Value) -> Sim {
    Sim::from_text(&json.to_string(), None, default_registry(), 1).unwrap()
}

fn render(gpu: &Gpu, sim: &Sim, (w, h): (u32, u32)) -> (Vec<u8>, RenderStats) {
    let mut off = Offscreen::new(gpu, w, h, 4, repo().join("examples"));
    let stats = off.render(gpu, &extract(&sim.world), None).unwrap();
    (off.read_pixels(gpu).unwrap(), stats)
}

/// Pixel (x, y) of world point `p` seen by the scene's camera, if it is on screen.
fn project(sim: &Sim, p: glam::Vec3, (w, h): (u32, u32)) -> Option<(u32, u32)> {
    let frame = extract(&sim.world);
    let view = frame.cameras[0].view(w as f32 / h as f32);
    let clip = view.proj * view.view * p.extend(1.0);
    let ndc = clip.truncate() / clip.w;
    let x = (ndc.x * 0.5 + 0.5) * w as f32;
    let y = (0.5 - ndc.y * 0.5) * h as f32;
    (x >= 0.0 && y >= 0.0 && x < w as f32 && y < h as f32).then_some((x as u32, y as u32))
}

fn rgb(pixels: &[u8], w: u32, (x, y): (u32, u32)) -> [u8; 3] {
    let i = ((y * w + x) * 4) as usize;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

/// The lamps of the many-lights scene: (ground point under it, color, casts shadows).
fn lamps(json: &Value) -> Vec<(glam::Vec3, [f64; 3], bool)> {
    json["entities"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| {
            let c = &e["components"];
            let light = c.get("PointLight")?;
            let t = &c["Transform"]["translation"];
            let p = glam::Vec3::new(t["x"].as_f64()? as f32, 0.0, t["z"].as_f64()? as f32);
            let col = &light["color"];
            let color = [col["r"].as_f64()?, col["g"].as_f64()?, col["b"].as_f64()?];
            Some((p, color, c.get("CastShadows").is_some()))
        })
        .collect()
}

/// Checks that every colored lamp lights the ground under it in its own color: bright, and
/// the pixel's weakest channel is a weak channel of the lamp's color (a neighbor's light, or
/// none, would not give that). The warm shadow-casting lamps tint the ground near them, so
/// color is judged away from them.
fn check_lamps(pixels: &[u8], s: &Sim, json: &Value) {
    let all = lamps(json);
    let shadow_lamps: Vec<glam::Vec3> = all.iter().filter(|l| l.2).map(|l| l.0).collect();
    let mut colored = 0;
    for (p, color, _) in all.iter().filter(|l| !l.2) {
        colored += 1;
        let at = project(s, *p, (W, H)).unwrap_or_else(|| panic!("lamp at {p} is off screen"));
        let px = rgb(pixels, W, at);
        let lum = px.iter().map(|&c| c as u32).sum::<u32>();
        assert!(lum > 150, "lamp at {p} does not light the ground: {px:?}");
        if shadow_lamps.iter().all(|s| s.distance(*p) > 5.5) {
            let weakest = (0..3).min_by_key(|&c| px[c]).unwrap_or(0);
            let min = color.iter().copied().fold(f64::MAX, f64::min);
            assert!(
                color[weakest] <= min + 0.05,
                "lamp at {p} with color {color:?} drew {px:?}"
            );
        }
    }
    assert_eq!(colored, 256);
}

/// Every one of the 256 colored lamps lights the ground under it in its own color, and none
/// is dropped.
#[test]
fn every_one_of_256_lights_reaches_the_ground_in_its_color() {
    let Some(gpu) = gpu() else { return };
    let json = scene("many-lights.scene.json");
    let s = sim(&json);
    let (pixels, stats) = render(&gpu, &s, (W, H));
    assert_eq!(stats.local_lights as usize, lamps(&json).len(), "{stats:?}");
    assert_eq!(stats.light_overflow, 0, "{stats:?}");
    check_lamps(&pixels, &s, &json);
}

/// The lighting example (two point lights and a spot light, two of them casting shadows) drawn
/// through the clustered path, made to switch on by 14 lamps far outside the view, gives the
/// picture of the uniform path.
#[test]
fn the_clustered_path_draws_what_the_uniform_path_draws() {
    let Some(gpu) = gpu() else { return };
    let plain = scene("lighting.scene.json");
    let mut many = plain.clone();
    let entities = many["entities"].as_array_mut().unwrap();
    for i in 0..14 {
        entities.push(json!({
            "id": 1000 + i,
            "name": "far lamp",
            "components": {
                "PointLight": {"color": {"r": 1, "g": 1, "b": 1, "a": 1}, "intensity": 5.0, "range": 1.0},
                "Transform": {"translation": {"x": 0, "y": 1, "z": 300 + 4 * i},
                    "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 1, "y": 1, "z": 1}}
            }
        }));
    }
    let (a, a_stats) = render(&gpu, &sim(&plain), (W, H));
    let (b, b_stats) = render(&gpu, &sim(&many), (W, H));
    let d = diff(&a, &b, REFERENCE_THRESHOLD);
    eprintln!("uniform {a_stats:?} / clustered {b_stats:?}: {d:?}");
    assert_eq!(
        b_stats.local_lights, a_stats.local_lights,
        "far lamps must be culled"
    );
    assert!(
        d.max <= 2,
        "clustered lighting differs from the uniform path: {d:?}"
    );
}

/// Half render scale and both eyes in one pass still find every lamp's list.
#[test]
fn render_scale_and_both_eyes_see_the_same_lights() {
    let Some(gpu) = gpu() else { return };
    let json = scene("many-lights.scene.json");
    let mut half = json.clone();
    half["resources"]["RenderScale"] = json!({"scale": 0.5, "sharpness": 0.0});
    let s = sim(&half);
    let (scaled, _) = render(&gpu, &s, (W, H));
    check_lamps(&scaled, &s, &json);
    // Both eyes: one multiview pass against one pass per eye.
    let s = sim(&json);
    let frame = extract(&s.world);
    let mut pictures = Vec::new();
    for single in [false, true] {
        let mut off = Offscreen::new(&gpu, W / 2, H, 4, repo().join("examples"));
        if !off.set_single_pass_stereo(&gpu, single) && single {
            eprintln!("skipping the multiview half: none on {}", gpu.describe());
            return;
        }
        let stats = off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
        assert_eq!(stats.light_overflow, 0, "{stats:?}");
        pictures.push(off.read_pixels(&gpu).unwrap());
    }
    let d = diff(&pictures[0], &pictures[1], REFERENCE_THRESHOLD);
    assert!(d.max <= 2, "single-pass stereo lights differ: {d:?}");
}
