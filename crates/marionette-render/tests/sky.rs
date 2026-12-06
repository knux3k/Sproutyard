//! Sky, atmosphere and time of day (REN-8, decisions 0393 and 0394). GPU tests: they skip
//! without a GPU unless MARIONETTE_REQUIRE_GPU=1. Set MARIONETTE_UPDATE_REFERENCES=1 to
//! rewrite the reference images (`examples/reference/sky-*.png`).

use marionette_core::sky::TimeOfDay;
use marionette_core::{Sim, default_registry};
use marionette_render::assets::{decode_png, encode_png};
use marionette_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use marionette_render::{Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

const REF_SIZE: (u32, u32) = (320, 180);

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

fn sim(scene: &str) -> Sim {
    let text = std::fs::read_to_string(repo().join("examples").join(scene)).unwrap();
    Sim::from_text(&text, None, default_registry(), 1).unwrap()
}

/// The day scene at `hours`, after one tick so the sun light has turned.
fn day_at(hours: f32) -> Sim {
    let mut s = sim("sky-day.scene.json");
    s.world.resource_mut::<TimeOfDay>().hours = hours;
    s.run(1);
    s
}

fn check_reference(name: &str, pixels: &[u8], gpu: &Gpu) {
    let path = repo().join(format!("examples/reference/{name}.png"));
    if std::env::var("MARIONETTE_UPDATE_REFERENCES").as_deref() == Ok("1") {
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

fn render(gpu: &Gpu, s: &Sim) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, REF_SIZE.0, REF_SIZE.1, 4, repo().join("examples"));
    off.render(gpu, &extract(&s.world), None).unwrap();
    off.read_pixels(gpu).unwrap()
}

/// Mean colour of the top tenth of the image (the sky), 0 to 255.
fn sky_mean(px: &[u8]) -> [f32; 3] {
    let rows = REF_SIZE.1 as usize / 10;
    let n = rows * REF_SIZE.0 as usize;
    let mut sum = [0.0f32; 3];
    for p in px.as_chunks::<4>().0.iter().take(n) {
        for c in 0..3 {
            sum[c] += p[c] as f32;
        }
    }
    sum.map(|v| v / n as f32)
}

#[test]
fn dawn_noon_dusk_and_night_match_their_references() {
    let Some(gpu) = gpu() else { return };
    let mut means = Vec::new();
    for (name, hours) in [("dawn", 6.4), ("noon", 12.0), ("dusk", 17.6), ("night", 23.0)] {
        let pixels = render(&gpu, &day_at(hours));
        means.push(sky_mean(&pixels));
        check_reference(&format!("sky-{name}"), &pixels, &gpu);
    }
    let [dawn, noon, dusk, night] = [means[0], means[1], means[2], means[3]];
    // Noon is a blue sky, night is dark, dawn and dusk lie between.
    assert!(noon[2] > noon[0] && noon[2] > 120.0, "noon {noon:?}");
    assert!(night.iter().all(|c| *c < 30.0), "night {night:?}");
    for t in [dawn, dusk] {
        assert!(t[2] < noon[2] && t[2] > night[2], "{t:?}");
    }
}

#[test]
fn game_sky_shader_matches_its_reference() {
    let Some(gpu) = gpu() else { return };
    let s = sim("sky-shader.scene.json");
    let pixels = render(&gpu, &s);
    check_reference("sky-shader", &pixels, &gpu);
}

#[test]
fn a_broken_game_sky_is_a_diagnostic_and_draws_no_sky() {
    let Some(gpu) = gpu() else { return };
    let mut s = sim("sky-shader.scene.json");
    marionette_core::shader::GameShaders::set_in(
        &mut s.world,
        "broken",
        "fn sky(i: SkyIn) -> vec3<f32> { return nope; }",
    );
    s.world.resource_mut::<marionette_core::sky::Sky>().shader = "broken".to_string();
    let mut off = Offscreen::new(&gpu, 64, 36, 1, repo().join("examples"));
    let err = off.render(&gpu, &extract(&s.world), None).unwrap_err();
    let text = format!("{err:?}");
    assert!(
        text.contains("render.shader") && text.contains("game source starts at line"),
        "{text}"
    );
}

#[test]
fn the_environment_refilters_within_its_cap_through_a_day() {
    let Some(gpu) = gpu() else { return };
    let mut s = sim("sky-day.scene.json");
    // A day in 24 seconds: the sun moves 0.25 degrees a tick, past the 2 degree threshold
    // every 8 ticks.
    s.world.resource_mut::<TimeOfDay>().day_length_seconds = 24.0;
    let mut off = Offscreen::new(&gpu, 32, 18, 1, repo().join("examples"));
    let (mut most, mut total) = (0, 0);
    for _ in 0..240 {
        s.run(1);
        let stats = off.render(&gpu, &extract(&s.world), None).unwrap();
        most = most.max(stats.sky_steps);
        total += stats.sky_steps;
    }
    assert!(most <= 3, "a frame ran {most} steps");
    // 60 degrees of sun in 240 frames: many re-filters of 10 steps each.
    assert!(total >= 10 * 20, "only {total} steps");
    // Without time passing nothing is re-filtered.
    s.world.resource_mut::<TimeOfDay>().day_length_seconds = 0.0;
    for _ in 0..8 {
        s.run(1);
        off.render(&gpu, &extract(&s.world), None).unwrap();
    }
    s.run(1);
    assert_eq!(off.render(&gpu, &extract(&s.world), None).unwrap().sky_steps, 0);
}

#[test]
fn both_eyes_draw_the_sky_like_one() {
    let Some(gpu) = gpu() else { return };
    let s = day_at(12.0);
    let mut off = Offscreen::new(&gpu, 64, 36, 1, repo().join("examples"));
    off.render_eyes(&gpu, &extract(&s.world), None, 2, 0.0).unwrap();
    let eyes = off.read_pixels(&gpu).unwrap();
    let mut one = Offscreen::new(&gpu, 64, 36, 1, repo().join("examples"));
    one.render(&gpu, &extract(&s.world), None).unwrap();
    let mono = one.read_pixels(&gpu).unwrap();
    // With no eye distance, an eye (the last one is read back) is the mono picture.
    let d = diff(&eyes, &mono, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "{d:?}");
}

#[test]
fn a_scene_without_sky_draws_as_before() {
    let Some(gpu) = gpu() else { return };
    // Same scene with the two resources taken out: the clear colour shows, no sky pass runs.
    let mut s = sim("sky-day.scene.json");
    s.world.remove_resource::<marionette_core::sky::Sky>();
    s.world.remove_resource::<TimeOfDay>();
    let mut off = Offscreen::new(&gpu, 32, 18, 1, repo().join("examples"));
    let with_none = off.render(&gpu, &extract(&s.world), None).unwrap();
    let px = off.read_pixels(&gpu).unwrap();
    // The camera's clear colour is black; the top row is uncovered sky.
    assert!(
        px[..32 * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[..3] == [0, 0, 0])
    );
    let s2 = day_at(12.0);
    let with_sky = off.render(&gpu, &extract(&s2.world), None).unwrap();
    assert_eq!(with_sky.draw_calls, with_none.draw_calls + 1);
}
