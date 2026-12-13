//! Accessibility checks and filters (decision 0688, roadmap A11Y-2):
//! - `a11y_check` passes a clean screen and raises exactly one code for each planted fault
//!   (`crates/engine-agent/tests/fixtures/a11y`): low contrast, small text, a small target, two
//!   fills told apart by colour alone, a flashing run (needs a GPU), a menu a pad cannot reach
//!   and a focus link that goes the wrong way;
//! - each colour filter matches its reference image, the GPU simulation agrees with the picture
//!   `a11y_view` writes, and a filter that is off draws the same pixels as none;
//! - no option changes the state hash, and a replay needs no settings.
//!
//! GPU tests are skipped without a GPU unless `SPROUTYARD_REQUIRE_GPU=1`.

use engine_agent::{Agent, engine};
use engine_core::access::{AccessOptions, ColorFilter, apply_filter};
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{Gpu, Offscreen, extract};
use engine_settings::HostSettings;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const W: u32 = 640;
const H: u32 = 360;
const FIXTURES: &str = "crates/engine-agent/tests/fixtures/a11y";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

fn check(agent: &mut Agent, fixture: &str, extra: Value) -> Value {
    let mut input = json!({ "scene": format!("{FIXTURES}/{fixture}.scene.json") });
    if let (Some(i), Some(e)) = (input.as_object_mut(), extra.as_object()) {
        i.extend(e.clone());
    }
    call(agent, "a11y_check", input)
}

/// The distinct codes of an answer, sorted.
fn codes(out: &Value) -> Vec<String> {
    let mut c: Vec<String> = out["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["code"].as_str().unwrap().to_string())
        .collect();
    c.sort();
    c.dedup();
    c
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

#[test]
fn a_clean_screen_and_a_pad_ready_menu_raise_nothing() {
    let mut agent = Agent::new(repo(), true);
    for fixture in ["clean", "pad-ok"] {
        let out = check(&mut agent, fixture, json!({}));
        assert_eq!(out["warning_count"], 0, "{fixture}: {out}");
    }
    // The answer stays small, planted faults and all.
    let out = check(&mut agent, "pad-nonav", json!({}));
    assert!(out.to_string().len() < 2048, "{} bytes", out.to_string().len());
}

#[test]
fn each_fixture_raises_exactly_its_code() {
    let mut agent = Agent::new(repo(), true);
    for (fixture, code) in [
        ("low-contrast", "a11y.low_contrast"),
        ("small-text", "a11y.text_small"),
        ("small-target", "a11y.target_small"),
        ("colour-only", "a11y.colour_only"),
        ("pad-nonav", "a11y.pad_unreachable"),
        ("pad-order", "a11y.pad_order"),
    ] {
        let out = check(&mut agent, fixture, json!({}));
        assert_eq!(codes(&out), [code], "{fixture}: {out}");
    }
}

#[test]
fn a_strobing_run_raises_the_flash_code_and_a_still_one_does_not() {
    if gpu().is_none() {
        return;
    }
    let mut agent = Agent::new(repo(), true);
    let out = check(&mut agent, "flash", json!({ "run_ticks": 60 }));
    assert_eq!(codes(&out), ["a11y.flash"], "{out}");
    assert!(out["flashes_per_second"].as_u64().unwrap() > 3, "{out}");
    let out = check(&mut agent, "clean", json!({ "run_ticks": 60 }));
    assert_eq!(out["warning_count"], 0, "{out}");
    assert_eq!(out["flashes_per_second"], 0, "{out}");
    assert_eq!(out["checked"]["frames"], 60);
}

#[test]
fn a_run_needs_a_scene_target_and_a_known_size() {
    let mut agent = Agent::new(repo(), true);
    assert!(
        agent
            .call("a11y_check", json!({ "session": "none", "run_ticks": 5 }))
            .is_err()
    );
    assert!(
        agent
            .call(
                "a11y_check",
                json!({ "scene": format!("{FIXTURES}/clean.scene.json"), "run_ticks": 5000 })
            )
            .is_err()
    );
    assert!(
        agent
            .call(
                "a11y_view",
                json!({ "scene": format!("{FIXTURES}/swatches.scene.json"), "filter": "sepia" })
            )
            .is_err()
    );
}

fn swatches() -> engine_core::Sim {
    let rel = format!("{FIXTURES}/swatches.scene.json");
    let mut sim = engine::load_file(&repo().join(&rel), &rel, 1).unwrap();
    sim.run(2);
    sim
}

fn draw(gpu: &Gpu, sim: &engine_core::Sim) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, W, H, 4, repo().join(FIXTURES));
    off.render(gpu, &extract(&sim.world), None).unwrap();
    off.read_pixels(gpu).unwrap()
}

fn with_filter(filter: ColorFilter, simulate: bool) -> engine_core::Sim {
    let mut sim = swatches();
    sim.world.insert_resource(AccessOptions {
        filter,
        simulate,
        ..AccessOptions::default()
    });
    sim
}

fn matches_reference(pixels: &[u8], name: &str) {
    let path = repo().join("examples/reference").join(name);
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&path, encode_png(W, H, pixels)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&path).unwrap()).unwrap();
    let d = diff(pixels, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "{name}: {d:?}");
}

#[test]
fn each_filter_matches_its_reference_image_and_off_changes_nothing() {
    let Some(gpu) = gpu() else { return };
    let plain = draw(&gpu, &swatches());
    matches_reference(&plain, "a11y-plain.png");
    // A default option set is the same as none: the frame takes the old path.
    let mut off = swatches();
    off.world.insert_resource(AccessOptions::default());
    assert_eq!(draw(&gpu, &off), plain);
    for filter in [
        ColorFilter::Protanopia,
        ColorFilter::Deuteranopia,
        ColorFilter::Tritanopia,
        ColorFilter::Greyscale,
    ] {
        let pixels = draw(&gpu, &with_filter(filter, false));
        let d = diff(&pixels, &plain, REFERENCE_THRESHOLD);
        assert!(d.over_threshold > 0.05, "{filter:?} changed too little: {d:?}");
        matches_reference(&pixels, &format!("a11y-{}.png", filter.name()));
    }
}

#[test]
fn the_gpu_simulation_agrees_with_the_picture_the_debug_view_makes() {
    let Some(gpu) = gpu() else { return };
    let plain = draw(&gpu, &swatches());
    for filter in [
        ColorFilter::Protanopia,
        ColorFilter::Deuteranopia,
        ColorFilter::Tritanopia,
    ] {
        let on_gpu = draw(&gpu, &with_filter(filter, true));
        let mut on_cpu = plain.clone();
        apply_filter(&mut on_cpu, &filter.matrix(true));
        // Flat areas agree to 3 levels; only the blended pixels on box edges differ (the GPU
        // resolves the edge in linear light, the picture in 8-bit sRGB).
        let off = on_gpu
            .iter()
            .zip(&on_cpu)
            .filter(|(a, b)| a.abs_diff(**b) > 3)
            .count();
        let share = off as f64 / on_gpu.len() as f64;
        assert!(
            share < 0.01,
            "{filter:?}: {:.2}% of the values differ by over 3 levels",
            share * 100.0
        );
    }
}

#[test]
fn the_debug_view_writes_the_simulated_picture_and_keeps_the_hash() {
    if gpu().is_none() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("sproutyard-a11y-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut agent = Agent::new(repo(), false);
    let scene = format!("{FIXTURES}/swatches.scene.json");
    let lit = call(
        &mut agent,
        "observe_screenshot",
        json!({ "scene": scene, "ticks": 2, "out": dir.join("lit.png").to_str().unwrap() }),
    );
    let seen = call(
        &mut agent,
        "a11y_view",
        json!({ "scene": scene, "ticks": 2, "filter": "deuteranopia",
                "out": dir.join("deutan.png").to_str().unwrap() }),
    );
    assert_eq!(seen["filter"], "deuteranopia");
    assert_eq!(seen["state_hash"], lit["state_hash"]);
    assert_ne!(seen["sha256"], lit["sha256"]);
    let lit_px = decode_png(&std::fs::read(dir.join("lit.png")).unwrap()).unwrap();
    let mut want = lit_px.rgba.clone();
    apply_filter(&mut want, &ColorFilter::Deuteranopia.matrix(true));
    let got = decode_png(&std::fs::read(dir.join("deutan.png")).unwrap()).unwrap();
    assert_eq!(got.rgba, want);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A host whose player picked every option, attached to a world of `rel`.
fn run_with_options(rel: &str, on: bool, ticks: u64) -> engine_core::Sim {
    let mut sim = engine::load_file(&repo().join(rel), rel, 1).unwrap();
    if on {
        let mut host = HostSettings::for_project(None, &repo());
        for (key, value) in [
            ("a11y.color_filter", json!("tritanopia")),
            ("a11y.high_contrast", json!(true)),
            ("a11y.shake", json!(0.0)),
            ("a11y.flashes", json!(0.0)),
            ("a11y.reduce_motion", json!(true)),
        ] {
            host.settings.set(key, &value).unwrap();
        }
        host.attach(&mut sim.world);
        assert!(sim.world.get_resource::<AccessOptions>().is_some());
    }
    sim.run(ticks);
    sim
}

#[test]
fn no_option_changes_the_state_hash_and_a_replay_needs_no_settings() {
    for rel in [
        "examples/ui-focus.scene.json".to_string(),
        format!("{FIXTURES}/flash.scene.json"),
        format!("{FIXTURES}/swatches.scene.json"),
    ] {
        let mut plain = run_with_options(&rel, false, 40);
        let mut again = run_with_options(&rel, false, 40);
        assert_eq!(plain.state_hash(), again.state_hash(), "{rel} is not repeatable");
        let mut chosen = run_with_options(&rel, true, 40);
        assert_eq!(plain.state_hash(), chosen.state_hash(), "{rel}");
        // The recording of the run with options replays to the same hash with none.
        let recorded = engine_input::recording(&chosen.world).events;
        if recorded.is_empty() {
            continue;
        }
        let mut replay = engine::load_file(&repo().join(&rel), &rel, 1).unwrap();
        engine_input::feed(&mut replay.world, &recorded).unwrap();
        replay.run(40);
        assert_eq!(replay.state_hash(), chosen.state_hash(), "{rel}");
    }
}

#[test]
fn the_settings_keys_take_the_filter_names_and_refuse_others() {
    let mut host = HostSettings::for_project(None, &repo());
    assert!(
        host.settings
            .set("a11y.color_filter", &json!("deuteranopia"))
            .is_ok()
    );
    assert!(host.settings.set("a11y.color_filter", &json!("sepia")).is_err());
    assert!(host.settings.set("a11y.shake", &json!(2.0)).is_err());
}
