//! Post effects (REN-5, decisions 0388 and 0389). GPU tests: they skip without a GPU unless
//! MARIONETTE_REQUIRE_GPU=1. MARIONETTE_UPDATE_REFERENCES=1 rewrites the reference images.
//!
//! `examples/post-effects.scene.json` is the looks scene with every effect. Each test takes
//! effects out of it (or puts other values in) before drawing.

use marionette_core::post::{
    AutoExposure, ChromaticAberration, ColorGrading, FilmGrain, PostShader, Sharpen, Vignette,
};
use marionette_core::{Sim, default_registry};
use marionette_render::assets::{decode_png, encode_png};
use marionette_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use marionette_render::{FrameData, Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

const SIZE: (u32, u32) = (320, 180);
const TICKS: u64 = 60;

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

/// Names of the effect resources, in the order the references are made.
const EFFECTS: [&str; 7] = [
    "ColorGrading",
    "Vignette",
    "FilmGrain",
    "ChromaticAberration",
    "Sharpen",
    "AutoExposure",
    "PostShader",
];

/// The scene with only the effects named in `keep`.
fn sim_keeping(keep: &[&str]) -> Sim {
    let path = repo().join("examples/post-effects.scene.json");
    let text = std::fs::read_to_string(path).unwrap();
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    sim.run(TICKS);
    let w = &mut sim.world;
    let gone = |name: &str| !keep.contains(&name);
    if gone("ColorGrading") {
        w.remove_resource::<ColorGrading>();
    }
    if gone("Vignette") {
        w.remove_resource::<Vignette>();
    }
    if gone("FilmGrain") {
        w.remove_resource::<FilmGrain>();
    }
    if gone("ChromaticAberration") {
        w.remove_resource::<ChromaticAberration>();
    }
    if gone("Sharpen") {
        w.remove_resource::<Sharpen>();
    }
    if gone("AutoExposure") {
        w.remove_resource::<AutoExposure>();
    }
    if gone("PostShader") {
        w.remove_resource::<PostShader>();
    }
    sim
}

fn draw(gpu: &Gpu, frame: &FrameData) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, SIZE.0, SIZE.1, 4, repo().join("examples"));
    off.render(gpu, frame, None).unwrap();
    off.read_pixels(gpu).unwrap()
}

fn check_reference(gpu: &Gpu, name: &str, pixels: &[u8]) {
    let path = repo().join(format!("examples/reference/{name}.png"));
    if std::env::var("MARIONETTE_UPDATE_REFERENCES").as_deref() == Ok("1") {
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

/// Mean of the red, green and blue values of an image.
fn mean(pixels: &[u8]) -> f64 {
    let sum: u64 = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2]))
        .sum();
    sum as f64 / (pixels.len() / 4 * 3) as f64
}

/// One reference image per effect, alone on the looks scene; the one with all of them is
/// `post-effects` in render.rs. Without any, the scene draws exactly the looks reference.
#[test]
fn each_effect_matches_its_reference() {
    let Some(gpu) = gpu() else { return };
    let plain = draw(&gpu, &extract(&sim_keeping(&[]).world));
    let looks = decode_png(&std::fs::read(repo().join("examples/reference/looks.png")).unwrap()).unwrap();
    let d = diff(&plain, &looks.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "without effects: {d:?}");
    for (effect, image) in EFFECTS.iter().zip([
        "post-grading",
        "post-vignette",
        "post-grain",
        "post-aberration",
        "post-sharpen",
        "post-auto-exposure",
        "post-shader",
    ]) {
        let pixels = draw(&gpu, &extract(&sim_keeping(&[effect]).world));
        assert!(pixels != plain, "{effect} changes nothing");
        check_reference(&gpu, image, &pixels);
    }
}

/// Each effect at its neutral value draws the same pixels as leaving it out, and nearly
/// neutral values (the effects pass running with almost nothing to do) differ by at most
/// one level in 255: the pass itself adds nothing.
#[test]
fn neutral_settings_draw_the_same_pixels() {
    let Some(gpu) = gpu() else { return };
    let base = sim_keeping(&[]);
    let plain = draw(&gpu, &extract(&base.world));
    let grading = |exposure: f32, lookup: &str| ColorGrading {
        exposure,
        contrast: 1.0,
        saturation: 1.0,
        temperature: 0.0,
        tint: 0.0,
        lookup: lookup.to_string(),
    };
    let auto = |stops: f32| AutoExposure {
        min: stops,
        max: stops,
        compensation: 0.0,
        speed_up: 2.0,
        speed_down: 1.0,
    };
    for near in [false, true] {
        let e = if near { 1e-4 } else { 0.0 };
        let mut s = sim_keeping(&[]);
        let w = &mut s.world;
        w.insert_resource(grading(e, ""));
        let check = |frame: FrameData, what: &str| {
            let pixels = draw(&gpu, &frame);
            let d = diff(&pixels, &plain, 0);
            eprintln!("{what} (near {near}): {d:?}");
            let limit = if near { 1 } else { 0 };
            assert!(d.max <= limit, "{what} (near {near}): {d:?}");
        };
        check(extract(&s.world), "ColorGrading");
        let mut s = sim_keeping(&[]);
        s.world.insert_resource(Vignette {
            intensity: e,
            smoothness: 0.5,
        });
        check(extract(&s.world), "Vignette");
        let mut s = sim_keeping(&[]);
        s.world.insert_resource(FilmGrain {
            intensity: e,
            size: 1.0,
        });
        check(extract(&s.world), "FilmGrain");
        let mut s = sim_keeping(&[]);
        s.world.insert_resource(ChromaticAberration { intensity: e });
        check(extract(&s.world), "ChromaticAberration");
        let mut s = sim_keeping(&[]);
        s.world.insert_resource(Sharpen { amount: e });
        check(extract(&s.world), "Sharpen");
        let mut s = sim_keeping(&[]);
        s.world.insert_resource(auto(e));
        check(extract(&s.world), "AutoExposure");
    }
    // An identity lookup strip and a post shader that returns the scene as it is.
    let mut s = sim_keeping(&[]);
    s.world.insert_resource(grading(0.0, "assets/lut-identity.png"));
    let pixels = draw(&gpu, &extract(&s.world));
    let d = diff(&pixels, &plain, 0);
    assert!(d.max <= 1, "identity lookup: {d:?}");
    let mut s = sim_keeping(&[]);
    marionette_core::shader::GameShaders::set_in(
        &mut s.world,
        "same",
        "fn post(i: PostIn) -> vec3<f32> { return i.color; }",
    );
    s.world.insert_resource(PostShader {
        shader: "same".into(),
        params: Vec::new(),
    });
    let pixels = draw(&gpu, &extract(&s.world));
    let d = diff(&pixels, &plain, 0);
    assert!(d.max <= 1, "identity post shader: {d:?}");
}

/// Auto exposure starts adapted, then follows a change of light at its speed limit: after
/// the light gets 16 times brighter (4 stops), the frame a tenth of a second later (3 stops
/// a second at most) is still much too bright, and two seconds later it has settled.
#[test]
fn auto_exposure_adapts_at_its_speed() {
    let Some(gpu) = gpu() else { return };
    let mut s = sim_keeping(&["AutoExposure"]);
    let mut off = Offscreen::new(&gpu, SIZE.0, SIZE.1, 4, repo().join("examples"));
    let mut frame_at = |s: &Sim, t: f64| {
        let mut f = extract(&s.world);
        f.time_f64 = t;
        f.time = t as f32;
        off.render(&gpu, &f, None).unwrap();
        mean(&off.read_pixels(&gpu).unwrap())
    };
    let settled = frame_at(&s, 1.0);
    // The same light a moment later: nothing moves.
    let again = frame_at(&s, 1.1);
    assert!((again - settled).abs() < 0.5, "{settled} then {again}");
    // Every light 16 times brighter.
    let mut q = s.world.query::<&mut marionette_core::spatial::DirectionalLight>();
    for mut l in q.iter_mut(&mut s.world) {
        l.illuminance *= 16.0;
    }
    if let Some(mut a) = s
        .world
        .get_resource_mut::<marionette_core::spatial::AmbientLight>()
    {
        a.intensity *= 16.0;
    }
    let first = frame_at(&s, 1.2);
    let later = frame_at(&s, 3.2);
    let much_later = frame_at(&s, 5.2);
    eprintln!("settled {settled}, after 0.1 s {first}, after 2.1 s {later}, after 4.1 s {much_later}");
    assert!(
        first > later + 5.0,
        "the bright frame is first too bright, then adapts: {first} vs {later}"
    );
    assert!(
        (later - much_later).abs() < 1.0,
        "settled within two seconds: {later} vs {much_later}"
    );
    // A fresh renderer (no history) draws the adapted picture at once.
    let mut fresh = Offscreen::new(&gpu, SIZE.0, SIZE.1, 4, repo().join("examples"));
    let mut f = extract(&s.world);
    f.time_f64 = 5.3;
    fresh.render(&gpu, &f, None).unwrap();
    let at_once = mean(&fresh.read_pixels(&gpu).unwrap());
    assert!((at_once - much_later).abs() < 1.0, "{at_once} vs {much_later}");
}

/// Grain moves with game time (24 patterns a second) and stands still in a paused game.
#[test]
fn grain_follows_game_time() {
    let Some(gpu) = gpu() else { return };
    let s = sim_keeping(&["FilmGrain"]);
    let at = |t: f64| {
        let mut f = extract(&s.world);
        f.time_f64 = t;
        draw(&gpu, &f)
    };
    assert_eq!(at(1.0), at(1.01), "same grain frame");
    assert!(at(1.0) != at(1.1), "grain moves");
}

/// A broken post shader and a lookup image of the wrong shape are diagnostics.
#[test]
fn problems_are_diagnostics() {
    let Some(gpu) = gpu() else { return };
    let mut s = sim_keeping(&[]);
    marionette_core::shader::GameShaders::set_in(
        &mut s.world,
        "broken",
        "fn post(i: PostIn) -> vec3<f32> { oops }",
    );
    s.world.insert_resource(PostShader {
        shader: "broken".into(),
        params: Vec::new(),
    });
    let mut off = Offscreen::new(&gpu, 64, 64, 4, repo().join("examples"));
    let errors = off.render(&gpu, &extract(&s.world), None).unwrap_err();
    let text = format!("{errors:?}");
    assert!(
        text.contains("render.shader") && text.contains("PostShader"),
        "{text}"
    );
    let mut s = sim_keeping(&[]);
    s.world.insert_resource(ColorGrading {
        exposure: 0.0,
        contrast: 1.0,
        saturation: 1.0,
        temperature: 0.0,
        tint: 0.0,
        lookup: "assets/panel.png".into(),
    });
    let errors = off.render(&gpu, &extract(&s.world), None).unwrap_err();
    let text = format!("{errors:?}");
    assert!(
        text.contains("render.asset") && text.contains("ColorGrading"),
        "{text}"
    );
}

/// Two eyes (each its own pass, as with bloom) and render scale draw every effect.
#[test]
fn effects_work_in_stereo_and_with_render_scale() {
    let Some(gpu) = gpu() else { return };
    let s = sim_keeping(&EFFECTS);
    let frame = extract(&s.world);
    let mut off = Offscreen::new(&gpu, SIZE.0, SIZE.1, 4, repo().join("examples"));
    let stats = off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
    assert_eq!(stats.views, 2);
    let eye = off.read_pixels(&gpu).unwrap();
    let one = draw(&gpu, &frame);
    assert!(
        diff(&eye, &one, REFERENCE_THRESHOLD).max > 0,
        "the second eye sits elsewhere"
    );
    let mut scaled = frame.clone();
    scaled.scale = Some(marionette_render::scale::ScaleSettings {
        scale: 0.75,
        sharpness: 0.0,
        foveation: 0.0,
    });
    let small = draw(&gpu, &scaled);
    let d = diff(&small, &one, REFERENCE_THRESHOLD);
    eprintln!("render scale 0.75 vs native: {d:?}");
    assert!(
        mean(&small) > 10.0 && (mean(&small) - mean(&one)).abs() < 6.0,
        "{d:?}"
    );
}
