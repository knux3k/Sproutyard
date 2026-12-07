//! Proofs for the offline mixdown (decision 0495, roadmap AUD-1): `audio_render` runs the
//! windowed sound player against a memory backend and reports the mix as numbers.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCENE: &str = "examples/blend-and-sound.scene.json";

/// `audio_render` of SCENE for 600 ticks, seed 1, 48 kHz: the hash of the samples' bits.
/// The sound path uses only `+ - * /`, `sqrt` and `libm`, so this is the same on every
/// platform. A change here changes what the player plays: say so in the commit.
const RENDER_600: &str = "d885e8c7b233c2d2";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

/// A project with a listener at the origin facing -Z and one looping beep at `x`.
fn beep_at(tag: &str, x: f32) -> (Agent, PathBuf) {
    let dir = std::env::temp_dir().join(format!("sproutyard-mixdown-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut a = Agent::new(&dir, false);
    call(&mut a, "scene_create", json!({ "scene": "s.scene.json" }));
    let pose = |x: f32| {
        json!({ "translation": { "x": x, "y": 0.0, "z": 0.0 },
            "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
            "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } })
    };
    call(
        &mut a,
        "entity_create",
        json!({ "scene": "s.scene.json", "components": {
            "AudioListener": { "volume": 1.0 }, "Transform": pose(0.0) } }),
    );
    call(
        &mut a,
        "entity_create",
        json!({ "scene": "s.scene.json", "components": {
            "AudioSource": { "sound": "builtin:beep", "volume": 1.0, "looping": true,
                "trigger": "OnStart" },
            "Transform": pose(x) } }),
    );
    (a, dir)
}

#[test]
fn the_example_scene_renders_to_a_pinned_hash() {
    let mut a = Agent::new(repo(), false);
    let r = call(
        &mut a,
        "audio_render",
        json!({ "scene": SCENE, "seed": 1, "ticks": 600 }),
    );
    let again = call(
        &mut a,
        "audio_render",
        json!({ "scene": SCENE, "seed": 1, "ticks": 600 }),
    );
    assert_eq!(r["hash"], again["hash"], "same input, same bytes");
    assert_eq!(r["hash"], RENDER_600, "{r}");
    let report = &r["report"];
    assert_eq!(report["frames"], 480_000);
    assert_eq!(report["clipped"], 0, "{report}");
    assert_eq!(report["clicks"], 0, "{report}");
    // The hum and the music both play from the first tick.
    assert_eq!(report["onsets"][0]["tick"], 0, "{report}");
    assert!(f(&report["left"]["rms"]) > 0.01, "{report}");
    assert!(r.get("problems").is_none(), "{r}");
}

#[test]
fn a_left_source_is_louder_on_the_left_and_its_loop_does_not_click() {
    let (mut a, dir) = beep_at("left", -3.0);
    let r = call(
        &mut a,
        "audio_render",
        json!({ "scene": "s.scene.json", "ticks": 120, "wav": "out/left.wav" }),
    );
    let rep = &r["report"];
    let (l, rr) = (f(&rep["left"]["rms"]), f(&rep["right"]["rms"]));
    assert!(l > 0.01 && l > 4.0 * rr, "left {l} right {rr}: {rep}");
    // Two seconds of a 0.15 s loop: about 13 loop points, none of them a click.
    assert_eq!(rep["clicks"], 0, "{rep}");
    assert!(f(&rep["max_step"]) < 0.1, "{rep}");
    // Each loop starts loud again after fading out: one onset per loop, the first at tick 0.
    let onsets = rep["onsets"].as_array().unwrap();
    assert_eq!(onsets[0]["tick"], 0);
    assert!(onsets.len() >= 10, "{rep}");
    // The beep is 880 Hz: its energy sits in the low-mid band.
    let bands = rep["bands"].as_array().unwrap();
    assert_eq!(bands[1]["name"], "low_mid");
    assert!(f(&bands[1]["rms"]) > 4.0 * f(&bands[3]["rms"]), "{bands:?}");
    let wav = std::fs::read(dir.join("out/left.wav")).unwrap();
    assert_eq!(wav.len(), 44 + 120 * 800 * 4);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_right_source_mirrors_and_a_session_is_rendered_ahead_unchanged() {
    let (mut a, dir) = beep_at("session", 3.0);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": "s.scene.json", "ticks": 10 }),
    )["session"]
        .as_str()
        .unwrap()
        .to_string();
    let before = call(&mut a, "session_step", json!({ "session": s, "ticks": 0 }));
    let r = call(&mut a, "audio_render", json!({ "session": s, "ticks": 30 }));
    assert_eq!(r["from_tick"], 10);
    // The beep started at tick 0, before the render: a session is heard from now on.
    assert_eq!(r["report"]["onsets"].as_array().unwrap().len(), 0, "{r}");
    let after = call(&mut a, "session_step", json!({ "session": s, "ticks": 0 }));
    assert_eq!(before, after, "rendering ahead leaves the session as it was");
    let scene = call(
        &mut a,
        "audio_render",
        json!({ "scene": "s.scene.json", "ticks": 30 }),
    );
    let rep = &scene["report"];
    assert!(f(&rep["right"]["rms"]) > 4.0 * f(&rep["left"]["rms"]), "{rep}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn scenario_tests_assert_on_the_mixdown() {
    let (mut a, dir) = beep_at("scenario", -3.0);
    let out = call(
        &mut a,
        "test_run",
        json!({ "scenario": { "scene": "s.scene.json", "ticks": 60, "assertions": [
            { "audio": { "onset_tick": 0, "peak_at_most": 0.5, "clicks_at_most": 0,
                "clipped_at_most": 0 } },
            { "audio": { "onset_tick": 30, "within": 0 } }
        ] } }),
    );
    let res = &out["results"][0]["assertions"];
    assert_eq!(res[0]["passed"], true, "{out}");
    assert_eq!(res[1]["passed"], false, "{out}");
    assert!(
        res[1]["message"].as_str().unwrap().contains("onsets at ticks"),
        "{out}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn renders_are_bounded() {
    let (mut a, dir) = beep_at("bounded", 0.0);
    let err = a
        .call(
            "audio_render",
            json!({ "scene": "s.scene.json", "ticks": 60 * 121 }),
        )
        .unwrap_err();
    assert!(err.to_string().contains("at most"), "{err}");
    let err = a
        .call(
            "audio_render",
            json!({ "scene": "s.scene.json", "ticks": 1, "rate": 1000 }),
        )
        .unwrap_err();
    assert!(err.to_string().contains("rate"), "{err}");
    let _ = std::fs::remove_dir_all(dir);
}

// Mixer buses (decisions 0496, 0497, roadmap AUD-2).

/// A bus as JSON, open and at full volume.
/// 60 looping sources on a line and a `SoundField` over a square of counts (decisions 0506
/// and 0507, roadmap AUD-8).
#[test]
fn many_sources_report_real_silent_and_grouped_voices() {
    let dir = std::env::temp_dir().join(format!("sproutyard-mixdown-many-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut entities = vec![json!({ "id": 1, "components": { "AudioListener": { "volume": 1.0 } } })];
    for i in 0..60u64 {
        entities.push(json!({ "id": 10 + i, "components": {
            "Position": { "x": 2.0 + i as f32, "y": 0.0, "z": 0.0 },
            "AudioSource": { "sound": "builtin:beep", "volume": 0.05, "looping": true, "trigger": "OnStart" } } }));
    }
    entities.push(json!({ "id": 2, "components": {
        "Position": { "x": 0.0, "y": 0.0, "z": 0.0 },
        "SoundField": { "sound": "builtin:music_pad", "count_from": "rain", "radius": 6.0, "volume": 0.2, "full": 400 } } }));
    let cells: Vec<Value> = (-1..1)
        .flat_map(|x| (-1..1).map(move |z| json!({ "x": x, "z": z, "count": 50 })))
        .collect();
    let scene = json!({ "format": "marionette.scene", "version": 1,
        "resources": { "SoundCounts": { "layers": [ { "name": "rain", "cell": 4.0, "cells": cells } ] } },
        "entities": entities });
    std::fs::write(dir.join("s.scene.json"), scene.to_string()).unwrap();
    let mut a = Agent::new(&dir, false);
    let m = call(
        &mut a,
        "audio_mix",
        json!({ "scene": "s.scene.json", "ticks": 1, "limit": 60 }),
    );
    assert_eq!(
        m["voices"],
        json!({ "real": 48, "silent": 13, "fields": 1, "grouped": 200 }),
        "{m}"
    );
    let sources = m["sources"].as_array().unwrap();
    // The field is all round the listener: the loudest, at sqrt(200 / 400) of its volume.
    assert_eq!(sources[0]["field"], 200, "{m}");
    assert!((f(&sources[0]["gain"]) - 0.2 * 0.5f64.sqrt()).abs() < 1e-6);
    assert_eq!(sources.iter().filter(|s| s["silent"] == true).count(), 12);
    assert_eq!(m["more"], 1);
    let r = call(
        &mut a,
        "audio_render",
        json!({ "scene": "s.scene.json", "ticks": 10 }),
    );
    let v = &r["voices"];
    assert_eq!(
        (&v["playing"], &v["silent"], &v["fields"], &v["grouped"]),
        (&json!(48), &json!(13), &json!(1), &json!(200)),
        "{v}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn bus(name: &str, parent: &str) -> Value {
    json!({ "name": name, "parent": parent, "volume": 1.0, "mute": false,
        "lowpass_hz": 20000.0, "highpass_hz": 0.0, "reverb_send": 0.0,
        "pause_with_game": false, "duck": null })
}

/// A listener at the origin and, per `(sound, volume, bus)`, a looping source on it.
fn mixer_project(tag: &str, sources: &[(&str, f32, Option<&str>)], buses: Option<Value>) -> (Agent, PathBuf) {
    let (mut a, dir) = beep_at(tag, 0.0);
    call(
        &mut a,
        "entity_delete",
        json!({ "scene": "s.scene.json", "id": 2 }),
    );
    for (sound, volume, b) in sources {
        let mut c = json!({
            "AudioSource": { "sound": sound, "volume": volume, "looping": true, "trigger": "OnStart" },
            "Transform": { "translation": { "x": 0.0, "y": 0.0, "z": 0.0 },
                "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
                "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } } });
        if let Some(b) = b {
            c["SoundBus"] = json!({ "bus": b });
        }
        call(
            &mut a,
            "entity_create",
            json!({ "scene": "s.scene.json", "components": c }),
        );
    }
    if let Some(buses) = buses {
        call(
            &mut a,
            "resource_set",
            json!({ "scene": "s.scene.json", "resource": "AudioMix", "value": { "buses": buses } }),
        );
    }
    (a, dir)
}

fn render(a: &mut Agent, ticks: u64) -> Value {
    call(
        a,
        "audio_render",
        json!({ "scene": "s.scene.json", "ticks": ticks }),
    )
}

/// RMS of frames `from..to` (seconds) of a 48 kHz render written as WAV.
fn window_rms(a: &mut Agent, dir: &Path, ticks: u64, from: f64, to: f64) -> f64 {
    call(
        a,
        "audio_render",
        json!({ "scene": "s.scene.json", "ticks": ticks, "wav": "w.wav" }),
    );
    let bytes = std::fs::read(dir.join("w.wav")).unwrap();
    let samples: Vec<f64> = bytes[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| f64::from(i16::from_le_bytes(*c)) / 32767.0)
        .collect();
    let (a0, a1) = ((from * 48_000.0) as usize * 2, (to * 48_000.0) as usize * 2);
    let w = &samples[a0..a1];
    (w.iter().map(|x| x * x).sum::<f64>() / w.len() as f64).sqrt()
}

#[test]
fn muting_a_bus_removes_its_sound() {
    let open = json!([bus("master", ""), bus("sfx", "")]);
    let (mut a, dir) = mixer_project("mute", &[("builtin:music_drums", 1.0, Some("sfx"))], Some(open));
    let loud = render(&mut a, 60);
    assert!(f(&loud["report"]["left"]["rms"]) > 0.01, "{loud}");
    let mut muted = bus("sfx", "");
    muted["mute"] = json!(true);
    call(
        &mut a,
        "resource_set",
        json!({ "scene": "s.scene.json", "resource": "AudioMix",
            "value": { "buses": [bus("master", ""), muted] } }),
    );
    let quiet = render(&mut a, 60);
    assert_eq!(f(&quiet["report"]["left"]["peak"]), 0.0, "{quiet}");
    // audio_mix shows the mute through the bus chain.
    let m = call(&mut a, "audio_mix", json!({ "scene": "s.scene.json" }));
    assert_eq!(m["buses"][1]["name"], "sfx");
    assert_eq!(m["buses"][1]["gain"], 0.0, "{m}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_low_pass_on_master_cuts_the_high_band() {
    let (mut a, dir) = mixer_project(
        "lowpass",
        &[("builtin:music_drums", 1.0, None)],
        Some(json!([bus("master", "")])),
    );
    let open = render(&mut a, 120);
    let mut master = bus("master", "");
    master["lowpass_hz"] = json!(1000.0);
    call(
        &mut a,
        "resource_set",
        json!({ "scene": "s.scene.json", "resource": "AudioMix", "value": { "buses": [master] } }),
    );
    let cut = render(&mut a, 120);
    let high = |r: &Value| f(&r["report"]["bands"][3]["rms"]);
    let low = |r: &Value| f(&r["report"]["bands"][0]["rms"]);
    // At least 20 dB off the band above 6 kHz; the kick below 250 Hz stays within 1 dB.
    assert!(
        high(&cut) < 0.1 * high(&open),
        "{} vs {}",
        high(&cut),
        high(&open)
    );
    assert!(low(&cut) > 0.89 * low(&open), "{} vs {}", low(&cut), low(&open));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn speech_on_voice_ducks_music_within_the_attack_time() {
    let mut music = bus("music", "");
    music["duck"] = json!({ "when": "voice", "db": 6.0, "attack": 0.2, "release": 0.5 });
    // The voice bus is muted so the music alone is measured; its voice still sounds.
    let mut voice = bus("voice", "");
    voice["mute"] = json!(true);
    let buses = json!([bus("master", ""), music, voice]);
    let pad = ("builtin:music_pad", 0.5, Some("music"));
    let (mut a, dir) = mixer_project("duck-off", &[pad], Some(buses.clone()));
    let (mut b, dir_b) = mixer_project(
        "duck-on",
        &[pad, ("builtin:beep", 1.0, Some("voice"))],
        Some(buses),
    );
    // Just after the attack time (0.2 s, plus the 30 ms glide): 6 dB down, half the level.
    let ratio = window_rms(&mut b, &dir_b, 90, 0.25, 0.75) / window_rms(&mut a, &dir, 90, 0.25, 0.75);
    assert!((ratio - 0.501).abs() < 0.02, "ratio {ratio}");
    // In the first 20 ms it has barely started.
    let early = window_rms(&mut b, &dir_b, 90, 0.0, 0.02) / window_rms(&mut a, &dir, 90, 0.0, 0.02);
    assert!(early > 0.9, "early ratio {early}");
    let r = render(&mut b, 90);
    let music_bus = &r["buses"][1];
    assert_eq!(music_bus["name"], "music");
    assert!((f(&music_bus["duck_db_max"]) - 6.0).abs() < 1e-4, "{r}");
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(dir_b);
}

#[test]
fn sixty_four_loud_sounds_stay_under_full_scale_with_the_limiter() {
    let many = vec![("builtin:beep", 1.0, None); 64];
    let (mut a, dir) = mixer_project("limit", &many, None);
    let raw = render(&mut a, 30);
    assert!(
        f(&raw["report"]["clipped"]) > 0.0,
        "without a mixer it clips: {raw}"
    );
    call(
        &mut a,
        "resource_set",
        json!({ "scene": "s.scene.json", "resource": "AudioMix", "value": { "buses": [] } }),
    );
    let limited = render(&mut a, 30);
    let rep = &limited["report"];
    assert_eq!(rep["clipped"], 0, "{rep}");
    assert!(f(&rep["left"]["peak"]) < 0.99, "{rep}");
    assert!(f(&rep["left"]["rms"]) > 0.3, "still loud: {rep}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_reverb_send_adds_a_tail_and_renders_the_same_twice() {
    let dry = json!([bus("master", ""), bus("sfx", "")]);
    let mut wet_bus = bus("sfx", "");
    wet_bus["reverb_send"] = json!(0.5);
    let (mut a, dir) = mixer_project("dry", &[("builtin:beep", 0.5, Some("sfx"))], Some(dry));
    let (mut b, dir_b) = mixer_project(
        "wet",
        &[("builtin:beep", 0.5, Some("sfx"))],
        Some(json!([bus("master", ""), wet_bus])),
    );
    let d = render(&mut a, 60);
    let w = render(&mut b, 60);
    assert!(
        f(&w["report"]["left"]["rms"]) > 1.05 * f(&d["report"]["left"]["rms"]),
        "{d} {w}"
    );
    assert_eq!(render(&mut b, 60)["hash"], w["hash"]);
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(dir_b);
}
