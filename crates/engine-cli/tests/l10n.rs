//! String tables and translation (decisions 0680 and 0681, roadmap L10N-1), end to end on the
//! sample game `examples/l10n` (a menu in English, French and Russian):
//! - each language draws its own text, plural forms and all, with one state hash, and matches
//!   its reference image (skipped without a GPU unless `SPROUTYARD_REQUIRE_GPU=1`);
//! - a language button switches the text at the next frame, without a restart, and the run's
//!   recording replays to the same hash with no settings at all;
//! - the pseudo language finds no text typed in directly and cuts nothing off;
//! - `l10n_check` passes the sample and flags each planted fault of
//!   `crates/engine-agent/tests/fixtures/l10n-faults`: a missing key, a wrong placeholder, a
//!   text too long for its node, a character no font has;
//! - `l10n_extract` lists the keys a game uses and does not have, and `l10n_translate` refuses
//!   a reply it cannot read without writing anything.

use engine_agent::{Agent, engine};
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::extract::UiLook;
use engine_render::{Gpu, Offscreen, extract};
use engine_settings::HostSettings;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCENE: &str = "scenes/menu.scene.json";
const W: u32 = 640;
const H: u32 = 360;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game() -> PathBuf {
    repo().join("examples/l10n")
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-l10n-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A copy of a game folder, so operations that write tables leave the repository alone.
fn copy_game(from: &Path, tag: &str) -> PathBuf {
    let to = tmp(tag);
    copy_dir(from, &to);
    to
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

/// The resolved text of every screen text node, by entity id.
fn texts(world: &bevy_ecs::world::World) -> Vec<(u64, String)> {
    let mut out: Vec<(u64, String)> = extract(world)
        .ui
        .iter()
        .filter_map(|u| match &u.look {
            UiLook::FontText { text, .. } | UiLook::Text { text, .. } => Some((u.entity, text.clone())),
            _ => None,
        })
        .collect();
    out.sort();
    out
}

fn text_of(world: &bevy_ecs::world::World, needle: &str) -> bool {
    texts(world).iter().any(|(_, t)| t == needle)
}

/// The menu after 10 ticks with a host whose player picked `language` (None: no host).
fn menu(language: Option<&str>) -> engine_core::Sim {
    let mut sim = engine::load_file(&game().join(SCENE), SCENE, 1).unwrap();
    if let Some(l) = language {
        let mut host = HostSettings::for_project(None, &game());
        assert!(host.problems.is_empty(), "{:?}", host.problems);
        host.settings.set("language", &json!(l)).unwrap();
        host.attach(&mut sim.world);
    }
    sim.run(10);
    sim
}

#[test]
fn each_language_draws_its_own_text_with_one_hash() {
    let mut plain = menu(None);
    // A game run without the host draws the keys as written.
    assert!(text_of(&plain.world, "{t:menu.start}"));
    let mut hashes = vec![plain.state_hash()];
    for (lang, start, coins, lives) in [
        ("en", "Start", "22 coins", "5 lives left"),
        ("fr", "Commencer", "22 pièces", "5 vies restantes"),
        ("ru", "Начать", "22 монеты", "Осталось 5 жизней"),
        // A language the game has no table for draws the base language.
        ("de", "Start", "22 coins", "5 lives left"),
    ] {
        let mut sim = menu(Some(lang));
        for want in [start, coins, lives] {
            assert!(
                text_of(&sim.world, want),
                "{lang}: no `{want}` in {:?}",
                texts(&sim.world)
            );
        }
        hashes.push(sim.state_hash());
    }
    assert!(hashes.iter().all(|h| *h == hashes[0]), "{hashes:?}");
}

#[test]
fn a_language_button_switches_text_at_once_and_the_run_replays_without_settings() {
    let dir = tmp("switch");
    let file = dir.join("settings.json");
    let mut sim = engine::load_file(&game().join(SCENE), SCENE, 1).unwrap();
    let mut host = HostSettings::for_project(Some(file.clone()), &game());
    host.attach(&mut sim.world);
    // Clicks as the window sends them: the button's action for one tick.
    let mut clicks = Vec::new();
    for (t, a) in [(3, "language_fr"), (12, "language_ru")] {
        for (tick, value) in [(t, 1.0), (t + 1, 0.0)] {
            clicks.push(engine_input::InputEvent {
                tick,
                action: Some(a.into()),
                value,
                ..engine_input::InputEvent::default()
            });
        }
    }
    engine_input::feed(&mut sim.world, &clicks).unwrap();
    let mut seen = Vec::new();
    for _ in 0..20 {
        let tick = sim.tick();
        let queued = host.poll(&mut sim.world, tick);
        if !queued.is_empty() {
            engine_input::feed(&mut sim.world, &queued).unwrap();
        }
        sim.step();
        seen.push(
            texts(&sim.world)
                .into_iter()
                .find(|(_, t)| t.contains("22"))
                .unwrap()
                .1,
        );
    }
    assert_eq!(seen[2], "22 coins");
    // Pressed on tick 3, the request is answered on the next poll: the very next frame.
    assert_eq!(seen[5], "22 pièces");
    assert_eq!(seen[19], "22 монеты");
    // The player's file keeps the choice for the next start.
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(saved["values"]["language"], "ru");

    // The recording (clicks and answers) replays to the same hash with no settings.
    let recorded = engine_input::recording(&sim.world).events;
    let mut replay = engine::load_file(&game().join(SCENE), SCENE, 1).unwrap();
    engine_input::feed(&mut replay.world, &recorded).unwrap();
    replay.run(20);
    assert_eq!(replay.state_hash(), sim.state_hash());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_sample_passes_the_check_and_the_pseudo_language_cuts_nothing_off() {
    let dir = copy_game(&game(), "pseudo");
    let mut a = Agent::new(dir.clone(), false);
    let check = call(&mut a, "l10n_check", json!({}));
    assert_eq!(check["languages"], json!(["en", "fr", "ru"]), "{check}");
    assert_eq!(check["error_count"], 0, "{check}");
    assert_eq!(check["warning_count"], 0, "{check}");
    let pseudo = call(&mut a, "l10n_pseudo", json!({}));
    assert_eq!(pseudo["file"], "strings/qps.strings.json");
    assert_eq!(pseudo["direct_count"], 0, "{pseudo}");
    assert_eq!(pseudo["cut_count"], 0, "{pseudo}");
    // The player may pick it like any language.
    let mut sim = a.load_sim(SCENE, 1).unwrap();
    let mut host = HostSettings::for_project(None, &dir);
    host.settings.set("language", &json!("qps")).unwrap();
    host.attach(&mut sim.world);
    sim.run(1);
    assert!(text_of(&sim.world, "[Stårt~·]"), "{:?}", texts(&sim.world));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_check_flags_each_planted_fault() {
    let faults = repo().join("crates/engine-agent/tests/fixtures/l10n-faults");
    let mut a = Agent::new(faults, true);
    let check = call(&mut a, "l10n_check", json!({}));
    let found: Vec<(String, String, String)> = check["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["code"].as_str().unwrap().to_string(),
                p["language"].as_str().unwrap().to_string(),
                p["key"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    let has =
        |code: &str, lang: &str, key: &str| found.iter().any(|(c, l, k)| c == code && l == lang && k == key);
    assert!(has("l10n.missing_key", "de", "menu.quit"), "{check}");
    assert!(has("l10n.placeholder", "de", "hud.score"), "{check}");
    assert!(has("l10n.too_long", "de", "menu.start"), "{check}");
    assert!(has("l10n.missing_glyph", "de", "menu.title"), "{check}");
    assert_eq!(check["error_count"], 4, "{check}");
}

#[test]
fn extract_finds_missing_keys_and_translate_refuses_an_unreadable_reply() {
    let dir = copy_game(&game(), "extract");
    let scene = dir.join(SCENE);
    let text = std::fs::read_to_string(&scene).unwrap();
    std::fs::write(&scene, text.replace("{t:menu.quit}", "{t:menu.leave}")).unwrap();
    let mut a = Agent::new(dir.clone(), false);
    let report = call(&mut a, "l10n_extract", json!({}));
    assert_eq!(
        report["missing"],
        json!([{ "key": "menu.leave", "file": SCENE }]),
        "{report}"
    );
    assert_eq!(report["unused"], json!(["menu.quit"]), "{report}");
    let wrote = call(&mut a, "l10n_extract", json!({ "write": true }));
    assert_eq!(wrote["added"], 1);
    let base = std::fs::read_to_string(dir.join("strings/en.strings.json")).unwrap();
    assert!(base.contains("\"menu.leave\": {"), "{base}");

    // The offline provider's reply is not a table: every key is refused, nothing is written.
    let t = call(&mut a, "l10n_translate", json!({ "language": "de" }));
    assert_eq!(t["requests"], 1, "{t}");
    assert_eq!(t["drafted"], 0, "{t}");
    assert_eq!(t["cost_usd"], 0.0, "{t}");
    assert!(t["refused_count"].as_u64().unwrap() >= 1, "{t}");
    assert!(!dir.join("strings/de.strings.json").exists());
    let _ = std::fs::remove_dir_all(&dir);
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
fn each_language_matches_its_reference_image() {
    let Some(gpu) = gpu() else { return };
    let mut pictures = Vec::new();
    for lang in ["en", "fr", "ru"] {
        let sim = menu(Some(lang));
        let mut off = Offscreen::new(&gpu, W, H, 4, game().join("scenes"));
        off.render(&gpu, &extract(&sim.world), None).unwrap();
        let pixels = off.read_pixels(&gpu).unwrap();
        matches_reference(&pixels, &format!("l10n-{lang}.png"));
        pictures.push(pixels);
    }
    for pair in [(0, 1), (1, 2), (0, 2)] {
        let d = diff(&pictures[pair.0], &pictures[pair.1], REFERENCE_THRESHOLD);
        assert!(
            d.over_threshold > 0.002,
            "languages {pair:?} look the same: {d:?}"
        );
    }
}
