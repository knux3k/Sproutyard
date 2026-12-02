//! Proofs for the offline mixdown (decision 0495, roadmap AUD-1): `audio_render` runs the
//! windowed sound player against a memory backend and reports the mix as numbers.

use marionette_agent::Agent;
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
    let dir = std::env::temp_dir().join(format!("marionette-mixdown-{tag}-{}", std::process::id()));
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
