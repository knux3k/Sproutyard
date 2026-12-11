//! Clouds, rain and snow (REN-14, decisions 0408 and 0409). GPU tests skip without a GPU
//! unless SPROUTYARD_REQUIRE_GPU=1. Set SPROUTYARD_UPDATE_REFERENCES=1 to rewrite the
//! reference images (`examples/reference/clouds-*.png`).
//!
//! `examples/clouds.scene.json` (built by `examples/clouds.ops.json`) is the village of
//! `sky-day` with broken cloud, steady rain in a light wind, and a shelter on four posts west
//! of the camera. Each test changes the resources in code to get the other weathers.

use engine_core::clouds::{Clouds, Precipitation, PrecipitationKind};
use engine_core::spatial::Transform;
use engine_core::{Sim, default_registry};
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

const REF_SIZE: (u32, u32) = (320, 180);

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

/// The example after one tick (the sun light turned by `TimeOfDay`).
fn scene() -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/clouds.scene.json")).unwrap();
    let mut s = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    s.run(1);
    s
}

fn set_cover(s: &mut Sim, cover: f32) {
    s.world.resource_mut::<Clouds>().cover = cover;
}

fn no_rain(s: &mut Sim) {
    s.world.remove_resource::<Precipitation>();
}

/// The camera (scene id 1) moved to `at`, looking at `target`.
fn place_camera(s: &mut Sim, at: [f32; 3], target: [f32; 3]) {
    let mut q = s.world.query::<(
        &engine_core::scene::SceneId,
        &mut Transform,
        &mut engine_core::spatial::LookAt,
    )>();
    for (id, mut t, mut look) in q.iter_mut(&mut s.world) {
        if id.0 == 1 {
            t.translation = engine_core::spatial::Vec3::new(at[0], at[1], at[2]);
            look.target = engine_core::spatial::Vec3::new(target[0], target[1], target[2]);
        }
    }
}

fn render(gpu: &Gpu, s: &Sim) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, REF_SIZE.0, REF_SIZE.1, 4, repo().join("examples"));
    off.render(gpu, &extract(&s.world), None).unwrap();
    off.read_pixels(gpu).unwrap()
}

fn check_reference(name: &str, pixels: &[u8], gpu: &Gpu) {
    let path = repo().join(format!("examples/reference/{name}.png"));
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&path, encode_png(REF_SIZE.0, REF_SIZE.1, pixels)).unwrap();
        return;
    }
    let reference = decode_png(&std::fs::read(&path).expect("reference image exists")).unwrap();
    assert_eq!((reference.width, reference.height), REF_SIZE);
    let d = diff(pixels, &reference.rgba, REFERENCE_THRESHOLD);
    eprintln!("{name} on {}: {d:?}", gpu.describe());
    assert!(
        within_reference_tolerance(&d),
        "{name}: {d:?} on {}",
        gpu.describe()
    );
}

/// Mean colour of rows `rows` of the image, 0 to 255.
fn mean(px: &[u8], rows: std::ops::Range<usize>) -> [f32; 3] {
    let w = REF_SIZE.0 as usize;
    let mut sum = [0.0f32; 3];
    let n = (rows.end - rows.start) * w;
    for p in px.as_chunks::<4>().0[rows.start * w..rows.end * w].iter() {
        for c in 0..3 {
            sum[c] += p[c] as f32;
        }
    }
    sum.map(|v| v / n as f32)
}

/// Pixels that differ between two images.
fn changed(a: &[u8], b: &[u8]) -> usize {
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(x, y)| x != y)
        .count()
}

#[test]
fn clear_broken_and_overcast_match_their_references() {
    let Some(gpu) = gpu() else { return };
    let without = {
        let mut s = scene();
        no_rain(&mut s);
        s.world.remove_resource::<Clouds>();
        render(&gpu, &s)
    };
    let mut shots = Vec::new();
    for (name, cover) in [
        ("clouds-clear", 0.0),
        ("clouds-broken", 0.45),
        ("clouds-overcast", 1.0),
    ] {
        let mut s = scene();
        no_rain(&mut s);
        set_cover(&mut s, cover);
        let px = render(&gpu, &s);
        check_reference(name, &px, &gpu);
        shots.push(px);
    }
    // No cover draws the sky and ground of a scene without `Clouds`, pixel for pixel.
    assert_eq!(
        changed(&shots[0], &without),
        0,
        "clear sky differs from no clouds"
    );
    // Overcast: a grey sky (less blue over red) and shaded ground.
    let sky = |px: &[u8]| mean(px, 0..30);
    let (clear, overcast) = (sky(&shots[0]), sky(&shots[2]));
    assert!(
        overcast[2] - overcast[0] < 0.5 * (clear[2] - clear[0]),
        "overcast sky {overcast:?} against clear {clear:?}"
    );
    let ground = |px: &[u8]| mean(px, 150..180);
    let (lit, shaded) = (ground(&shots[0]), ground(&shots[2]));
    assert!(
        shaded[1] < lit[1] * 0.9,
        "ground under overcast {shaded:?} against clear {lit:?}"
    );
    // Broken cloud: part of the sky changed, part not.
    let n = changed(&shots[1][..30 * 320 * 4], &shots[0][..30 * 320 * 4]);
    assert!(
        (500..9000).contains(&n),
        "broken cloud changed {n} of 9600 sky pixels"
    );
}

#[test]
fn rain_and_snow_match_their_references_and_repeat() {
    let Some(gpu) = gpu() else { return };
    let dry = {
        let mut s = scene();
        set_cover(&mut s, 1.0);
        no_rain(&mut s);
        render(&gpu, &s)
    };
    let mut rain = scene();
    set_cover(&mut rain, 1.0);
    let wet = render(&gpu, &rain);
    check_reference("clouds-rain", &wet, &gpu);
    assert_eq!(wet, render(&gpu, &rain), "the same frame draws the same rain");
    let n = changed(&wet, &dry);
    assert!(n > 500, "rain changed only {n} pixels");

    let mut snow = scene();
    set_cover(&mut snow, 1.0);
    *snow.world.resource_mut::<Precipitation>() = Precipitation {
        kind: PrecipitationKind::Snow,
        rate: 2.0,
    };
    let white = render(&gpu, &snow);
    check_reference("clouds-snow", &white, &gpu);
    // Flakes are white and many: the lower half of the picture gets lighter.
    let (a, b) = (mean(&white, 90..180), mean(&dry, 90..180));
    assert!(
        a.iter().sum::<f32>() > b.iter().sum::<f32>() + 3.0,
        "snow {a:?} against dry {b:?}"
    );
}

#[test]
fn the_shelter_keeps_rain_off_what_is_under_it() {
    let Some(gpu) = gpu() else { return };
    // Under the shelter's roof (3 m up, 5 m square round x -12, z -3), looking up and out
    // to the east: the roof's underside fills the top of the picture.
    let place = |s: &mut Sim| place_camera(s, [-13.5, 1.0, -4.5], [-8.0, 4.0, -2.0]);
    let mut rain = scene();
    set_cover(&mut rain, 1.0);
    place(&mut rain);
    rain.run(1);
    let wet = render(&gpu, &rain);
    check_reference("clouds-rain-shelter", &wet, &gpu);
    let mut dry = scene();
    set_cover(&mut dry, 1.0);
    no_rain(&mut dry);
    place(&mut dry);
    dry.run(1);
    let under = render(&gpu, &dry);
    // Rows 0 to 40, columns 60 to 300: the roof's underside, seen through 2 m of air under it.
    let w = REF_SIZE.0 as usize;
    let under_roof = |px: &[u8]| -> Vec<u8> {
        (0..40)
            .flat_map(|y| px[(y * w + 60) * 4..(y * w + 300) * 4].to_vec())
            .collect()
    };
    assert_eq!(
        changed(&under_roof(&wet), &under_roof(&under)),
        0,
        "rain fell between the eye and the roof"
    );
    let n = changed(&wet, &under);
    assert!(n > 100, "no rain outside the shelter ({n} pixels changed)");
}

#[test]
fn a_weather_field_sets_cover_and_rain_by_place() {
    use engine_core::weather::WeatherArea;
    let modules: engine_core::Modules = std::sync::Arc::new(vec![
        Box::new(engine_weather::WeatherModule) as Box<dyn engine_core::Module>
    ]);
    // A 64 km map of 1 km cells from the origin; the camera 2 km in from its west edge.
    let text = r#"{"format":"marionette.scene","version":1,"entities":[
        {"id":1,"name":"camera","components":{"Camera":{"clear_color":{"r":0,"g":0,"b":0,"a":1},
          "projection":{"Perspective":{"fov_y_degrees":60,"near":0.1,"far":100}}},
          "Transform":{"translation":{"x":2000.5,"y":2,"z":32000.5},"rotation":{"x":0,"y":0,"z":0,"w":1},
          "scale":{"x":1,"y":1,"z":1}}}}],
      "resources":{"FixedStep":{"dt":0.016666668},
        "Weather":{"cell_m":1000,"size":{"x":64,"z":64},"origin":{"x":0,"z":0},"recipe":"","seed":7,"period":16},
        "Sky":{"kind":"Gradient","zenith":{"r":0.2,"g":0.4,"b":0.8,"a":1},"horizon":{"r":0.7,"g":0.8,"b":0.9,"a":1},
          "ground":{"r":0.3,"g":0.3,"b":0.3,"a":1},"haze":0,"sun_size_degrees":1,"stars":0,"shader":"","intensity":1},
        "Clouds":{"cover":0.25,"height":1500,"thickness":600,"speed":10},
        "Precipitation":{"kind":"Rain","rate":1}}}"#;
    let mut s = Sim::with_modules(text, None, 1, modules, repo()).unwrap();
    let mut v = [None; 6];
    v[engine_weather::CLOUD] = Some(0);
    engine_weather::paint(&mut s.world, WeatherArea::All, &v).unwrap();
    v[engine_weather::CLOUD] = Some(900);
    let east = WeatherArea::Rect {
        x0: 8000.0,
        z0: 0.0,
        x1: 64_000.0,
        z1: 64_000.0,
    };
    engine_weather::paint(&mut s.world, east, &v).unwrap();
    // Snow at the camera: 2,778 nm/s of water is 10 mm/h; -5 C makes it snow.
    let mut here = [None; 6];
    here[engine_weather::RAIN] = Some(2778);
    here[engine_weather::TEMP] = Some(-500);
    let at = WeatherArea::Circle {
        x: 2000.5,
        z: 32000.5,
        radius: 0.0,
    };
    engine_weather::paint(&mut s.world, at, &here).unwrap();
    let frame = extract(&s.world);
    let c = frame.clouds.expect("clouds with a sky");
    let n = engine_render::clouds::CLOUD_CELLS;
    // The square starts 8 cells of 2 km west of the camera's cell (2 to 4 km): x from -14 km.
    // Cells whose centre is off the map keep `cover`; on the map they read the field.
    assert_eq!(c.corner.x, -14_000.0);
    let row = n / 2;
    let cover_at = |col: usize| c.cover[row * n + col];
    assert_eq!(cover_at(6), 0.25, "off the map, -2 to 0 km");
    assert_eq!(cover_at(7), 0.0, "clear field, 0 to 2 km");
    assert_eq!(cover_at(15), 0.9, "cloudy field, 16 to 18 km");
    let p = frame.precipitation.expect("snow at the camera");
    assert!(p.snow);
    assert!((p.rate - 10.0).abs() < 0.01, "rate {}", p.rate);
}

/// The example with `edit` applied to its JSON, after one tick.
fn scene_with(edit: impl Fn(&mut serde_json::Value)) -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/clouds.scene.json")).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    edit(&mut json);
    let mut s = Sim::from_text(&json.to_string(), None, default_registry(), 1).unwrap();
    s.run(1);
    s
}

#[test]
fn clouds_and_rain_draw_in_stereo_into_bloom_and_at_render_scale() {
    let Some(gpu) = gpu() else { return };
    // Both eyes: one pass with clouds alone (the sky's stereo pipeline), and the same pictures
    // drawn eye by eye; with rain the one-pass path steps aside, so both ways agree exactly.
    for rain in [false, true] {
        let s = scene_with(|j| {
            if !rain {
                j["resources"].as_object_mut().unwrap().remove("Precipitation");
            }
        });
        let frame = extract(&s.world);
        let mut pictures = Vec::new();
        for single in [false, true] {
            let mut off = Offscreen::new(&gpu, REF_SIZE.0 / 2, REF_SIZE.1, 4, repo().join("examples"));
            if !off.set_single_pass_stereo(&gpu, single) && single {
                eprintln!("skipping the multiview half: none on {}", gpu.describe());
                return;
            }
            off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
            pictures.push(off.read_pixels(&gpu).unwrap());
        }
        let d = diff(&pictures[0], &pictures[1], REFERENCE_THRESHOLD);
        assert!(d.max <= 2, "rain {rain}: single-pass stereo differs: {d:?}");
    }
    // Into the floating-point target of bloom, and at a scaled-down world image: the weather
    // still changes the picture.
    for (name, value) in [
        ("Bloom", serde_json::json!({"threshold": 1.0, "intensity": 0.1})),
        ("RenderScale", serde_json::json!({"scale": 0.5, "sharpness": 0.0})),
    ] {
        let wet = scene_with(|j| j["resources"][name] = value.clone());
        let dry = scene_with(|j| {
            j["resources"][name] = value.clone();
            let r = j["resources"].as_object_mut().unwrap();
            r.remove("Precipitation");
            r.remove("Clouds");
        });
        let n = changed(&render(&gpu, &wet), &render(&gpu, &dry));
        assert!(n > 2000, "{name}: clouds and rain changed only {n} pixels");
    }
}
