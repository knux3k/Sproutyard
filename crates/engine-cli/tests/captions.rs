//! Captions for sounds (decision 0687, roadmap A11Y-1), end to end on `examples/captions.scene.json`
//! (a door slams on the left, wind loops, footsteps come from the right at ticks 30 and 90, and
//! a script posts a spoken line with no sound at tick 60):
//! - with the player's captions on, the lines of the caption area at pinned ticks are the
//!   expected ones: the side marks, one line for a loop, one for a repeat, the speaker's name,
//!   and each line gone when its time is over;
//! - the state hash is the same with captions on, off and at another size, and with captions
//!   off nothing of the caption area is drawn;
//! - the player's size and background reach the drawn text and panel;
//! - `observe_describe` with `captions` lists the same lines for an agent;
//! - two reference images (normal and large text; skipped without a GPU unless
//!   `SPROUTYARD_REQUIRE_GPU=1`).

use engine_agent::{Agent, engine};
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::extract::UiLook;
use engine_render::{Gpu, Offscreen, extract};
use engine_settings::HostSettings;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCENE: &str = "captions.scene.json";
const W: u32 = 640;
const H: u32 = 360;
/// The entity whose text is the caption lines, and the panel behind it.
const TEXT: u64 = 6;
const PANEL: u64 = 5;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn examples() -> PathBuf {
    repo().join("examples")
}

/// The scene run `ticks` ticks the way a window runs it: the settings host before each tick.
/// `set` are the player's choices.
fn play(ticks: u64, set: &[(&str, Value)]) -> engine_core::Sim {
    let mut sim = engine::load_file(&examples().join(SCENE), SCENE, 1).unwrap();
    let mut host = HostSettings::open(None, Vec::new());
    for (k, v) in set {
        host.settings.set(k, v).unwrap();
    }
    host.attach(&mut sim.world);
    for _ in 0..ticks {
        let tick = sim.tick();
        host.poll(&mut sim.world, tick);
        sim.step();
    }
    // The frame after the last tick sees what the host reads next.
    let tick = sim.tick();
    host.poll(&mut sim.world, tick);
    sim
}

fn on() -> Vec<(&'static str, Value)> {
    vec![("a11y.captions", json!(true))]
}

fn caption_text(world: &bevy_ecs::world::World) -> Option<(String, f32)> {
    extract(world)
        .ui
        .iter()
        .find(|u| u.entity == TEXT)
        .and_then(|u| match &u.look {
            UiLook::FontText { text, size, .. } | UiLook::Text { text, size, .. } => {
                Some((text.clone(), *size))
            }
            _ => None,
        })
}

#[test]
fn captions_show_the_expected_lines_at_pinned_ticks() {
    let at = |ticks| caption_text(&play(ticks, &on()).world).map(|t| t.0);
    // The door (left) and the wind (a loop, once) from the first tick.
    assert_eq!(at(2).as_deref(), Some("< A door slams\nWind howls"));
    // Footsteps from the right at tick 30.
    assert_eq!(at(32).as_deref(), Some("< A door slams\nWind howls\nFootsteps >"));
    // The spoken line posted with no sound, at tick 60.
    assert_eq!(
        at(62).as_deref(),
        Some("< A door slams\nWind howls\nFootsteps >\nMara: Over here!")
    );
    // The same footsteps again at tick 90 are one line, not two.
    assert_eq!(
        at(92).as_deref(),
        Some("< A door slams\nWind howls\nFootsteps >\nMara: Over here!")
    );
    // The wind (importance 0, 2 s) goes first, then the door (3 s), then the footsteps, which
    // the repeat at 90 kept until tick 270, and last the spoken line (importance 2, 4 s).
    assert_eq!(
        at(130).as_deref(),
        Some("< A door slams\nFootsteps >\nMara: Over here!")
    );
    assert_eq!(at(185).as_deref(), Some("Footsteps >\nMara: Over here!"));
    assert_eq!(at(275).as_deref(), Some("Mara: Over here!"));
    // Long after, everything has gone and the area draws nothing.
    assert_eq!(at(400), None);
}

#[test]
fn the_hash_is_the_same_with_captions_on_off_and_large_and_off_draws_nothing() {
    let mut off = play(150, &[]);
    let hashes: Vec<String> = [
        off.state_hash(),
        play(150, &on()).state_hash(),
        play(
            150,
            &[
                ("a11y.captions", json!(true)),
                ("a11y.caption_size", json!(1.75)),
                ("a11y.caption_background", json!(0.2)),
            ],
        )
        .state_hash(),
    ]
    .iter()
    .map(|h| format!("{h:?}"))
    .collect();
    assert!(hashes.iter().all(|h| *h == hashes[0]), "{hashes:?}");
    let ids: Vec<u64> = extract(&off.world).ui.iter().map(|u| u.entity).collect();
    assert!(!ids.contains(&TEXT) && !ids.contains(&PANEL), "{ids:?}");
    assert!(
        off.world
            .get_resource::<engine_core::captions::CaptionBoard>()
            .is_none()
    );
}

#[test]
fn the_players_size_and_background_reach_the_drawn_caption() {
    let drawn = |set: &[(&str, Value)]| {
        let sim = play(2, set);
        let frame = extract(&sim.world);
        let alpha = frame
            .ui
            .iter()
            .find(|u| u.entity == PANEL)
            .and_then(|u| match &u.look {
                UiLook::Rect { color } => Some(color[3]),
                _ => None,
            });
        (caption_text(&sim.world).map(|t| t.1), alpha)
    };
    assert_eq!(drawn(&on()), (Some(18.0), Some(0.6)));
    let big = [
        ("a11y.captions", json!(true)),
        ("a11y.caption_size", json!(1.5)),
        ("a11y.caption_background", json!(1.0)),
    ];
    assert_eq!(drawn(&big), (Some(27.0), Some(1.0)));
    // Out of range is refused, never clamped silently.
    let mut host = HostSettings::open(None, Vec::new());
    assert!(host.settings.set("a11y.caption_size", &json!(5.0)).is_err());
}

#[test]
fn observe_describe_lists_the_captions_for_an_agent() {
    let mut a = Agent::new(examples(), false);
    let call = |a: &mut Agent, captions: bool| {
        a.call(
            "observe_describe",
            json!({ "scene": SCENE, "ticks": 62, "captions": captions }),
        )
        .unwrap()
    };
    let seen = call(&mut a, true);
    assert_eq!(
        seen["captions"],
        json!(["< A door slams", "Wind howls", "Footsteps >", "Mara: Over here!"]),
        "{seen}"
    );
    // Without the flag the answer is what it was: no captions, and no caption texts.
    assert!(call(&mut a, false).get("captions").is_none());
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
fn captions_match_their_reference_images_at_two_sizes() {
    let Some(gpu) = gpu() else { return };
    let mut pictures = Vec::new();
    for (name, size) in [("captions-normal.png", 1.0), ("captions-large.png", 1.75)] {
        let sim = play(
            62,
            &[("a11y.captions", json!(true)), ("a11y.caption_size", json!(size))],
        );
        let mut off = Offscreen::new(&gpu, W, H, 4, examples());
        off.render(&gpu, &extract(&sim.world), None).unwrap();
        let pixels = off.read_pixels(&gpu).unwrap();
        matches_reference(&pixels, name);
        pictures.push(pixels);
    }
    let d = diff(&pictures[0], &pictures[1], REFERENCE_THRESHOLD);
    assert!(d.over_threshold > 0.002, "the two sizes look the same: {d:?}");
}
