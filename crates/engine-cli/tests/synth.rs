//! Synth operations (decision 0220) through the operation table: render a score to numbers and
//! a WAV, with no sound card. Sample hashes are not pinned across platforms (the maths library
//! differs); block-size independence is proved in `crates/engine-synth/tests`.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn call(a: &mut Agent, op: &str, input: Value) -> Value {
    a.call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

#[test]
fn example_score_renders_clean() {
    let dir = std::env::temp_dir().join(format!("sproutyard-synth-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(
        repo().join("examples/synth-demo.score.json"),
        dir.join("demo.score.json"),
    )
    .unwrap();
    let mut a = Agent::new(&dir, false);
    let r = call(
        &mut a,
        "synth_render",
        json!({ "file": "demo.score.json", "wav": "out/demo.wav", "envelope_ms": 500 }),
    );
    let rep = &r["report"];
    assert_eq!(rep["non_finite"], 0);
    assert_eq!(rep["clipped"], 0);
    assert!(
        rep["peak"].as_f64().unwrap() > 0.1 && rep["peak"].as_f64().unwrap() <= 1.0,
        "{rep}"
    );
    assert!(
        rep["first_sound_frame"].as_u64().unwrap() < 100,
        "the first note starts at once (a pad fades in from silence): {rep}"
    );
    assert!(rep["dc"].as_f64().unwrap().abs() < 0.01, "{rep}");
    // Master gain 0 at 3 s: the last second is silent, the first half-second is not.
    let env = r["envelope"].as_array().unwrap();
    assert_eq!(env.len(), 8);
    assert!(env[0].as_f64().unwrap() > 0.01);
    assert!(env[7].as_f64().unwrap() < 0.001, "{env:?}");
    let wav = std::fs::read(dir.join("out/demo.wav")).unwrap();
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(wav.len(), 44 + 48_000 * 4 * 4);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bad_score_is_a_diagnostic_and_patches_list() {
    let mut a = Agent::new(std::env::temp_dir(), false);
    let e = a
        .call(
            "synth_render",
            json!({ "score": { "notes": [{ "note": 60, "patch": "nope" }] } }),
        )
        .unwrap_err();
    assert!(e.to_string().contains("unknown patch"), "{e}");
    let p = call(&mut a, "synth_patches", json!({ "all": true }));
    assert_eq!(p["presets"].as_array().unwrap().len(), 7);
    assert_eq!(p["patches"]["pad"]["wave"], "saw");
}

/// `sfx_make` (decision 0501): all recipes land as WAVs with a licence record that lists them,
/// the numbers say none clips, a second call keeps the record's other entries, and bad names
/// are refused.
#[test]
fn sfx_make_writes_every_recipe_with_a_record() {
    let dir = std::env::temp_dir().join(format!("sproutyard-sfx-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut a = Agent::new(&dir, false);
    let r = call(&mut a, "sfx_make", json!({"recipe": "all", "seed": 7}));
    let made = r["made"].as_array().unwrap();
    assert_eq!(made.len(), 15);
    for m in made {
        assert_eq!(m["clipped"], 0, "{m}");
        assert!(m["peak"].as_f64().unwrap() <= 0.99, "{m}");
        assert!(m["seconds"].as_f64().unwrap() <= 2.5, "{m}");
        assert!(dir.join(m["file"].as_str().unwrap()).is_file(), "{m}");
    }
    let r2 = call(
        &mut a,
        "sfx_make",
        json!({"recipe": "coin", "name": "pling", "dir": "assets/sfx", "pitch": 2.0}),
    );
    assert_eq!(r2["record"], "assets/sfx/asset.json");
    let rec: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("assets/sfx/asset.json")).unwrap()).unwrap();
    assert_eq!(rec["format"], "marionette.pool_asset/1");
    assert_eq!(rec["files"].as_array().unwrap().len(), 16, "{rec}");
    for bad in [
        json!({"recipe": "boom"}),
        json!({"recipe": "coin", "name": "../x"}),
        json!({"recipe": "all", "name": "x"}),
    ] {
        assert!(a.call("sfx_make", bad.clone()).is_err(), "{bad}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `audio_check` (decision 0502): the sfx recipes pass, a clipped file and a loop with a seam
/// are flagged, a folder lists the problems first, and what is no sound file is an error entry.
#[test]
fn audio_check_flags_a_clipped_file_and_a_bad_loop() {
    let dir = std::env::temp_dir().join(format!("sproutyard-check-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("snd")).unwrap();
    let mut a = Agent::new(&dir, false);
    call(&mut a, "sfx_make", json!({"recipe": "all", "dir": "snd"}));
    let tone = |hz: f32, amp: f32, n: usize| -> Vec<f32> {
        (0..n)
            .map(|i| (amp * (std::f32::consts::TAU * hz * i as f32 / 44_100.0).sin()).clamp(-1.0, 1.0))
            .collect()
    };
    let wav = |name: &str, s: &[f32]| {
        std::fs::write(dir.join("snd").join(name), engine_audio::wav_bytes(s, 44_100)).unwrap();
    };
    wav("clipped.wav", &tone(220.0, 3.0, 44_100));
    wav("seam.wav", &tone(441.0, 0.5, 44_100 - 25));
    wav("fine.wav", &tone(441.0, 0.5, 44_100));
    std::fs::write(dir.join("snd/broken.ogg"), b"OggS not really").unwrap();

    let r = call(
        &mut a,
        "audio_check",
        json!({"path": "snd", "looping": true, "limit": 50}),
    );
    assert_eq!(r["found"], 19, "{r}");
    let files = r["files"].as_array().unwrap();
    let by = |name: &str| files.iter().find(|f| f["file"] == format!("snd/{name}")).unwrap();
    assert!(
        by("clipped.wav")["flags"]
            .as_array()
            .unwrap()
            .contains(&json!("clipped"))
    );
    assert!(
        by("seam.wav")["flags"]
            .as_array()
            .unwrap()
            .contains(&json!("loop_click"))
    );
    assert!(
        by("fine.wav")["flags"].as_array().unwrap().is_empty(),
        "{}",
        by("fine.wav")
    );
    assert!(by("broken.ogg")["error"].is_string());
    // Problems come first: everything flagged precedes the first clean file.
    let flagged = r["flagged"].as_u64().unwrap() as usize;
    assert!(
        files[..flagged]
            .iter()
            .all(|f| f["error"].is_string() || !f["flags"].as_array().unwrap().is_empty())
    );
    // A single file, paged output and bad input.
    let one = call(
        &mut a,
        "audio_check",
        json!({"path": "snd/fine.wav", "target_lufs": -23.0}),
    );
    assert_eq!(
        (one["found"].as_u64(), one["files"][0]["gain_limit"].as_str()),
        (Some(1), Some("loudness"))
    );
    let paged = call(&mut a, "audio_check", json!({"path": "snd"}));
    assert_eq!(
        (paged["files"].as_array().unwrap().len(), paged["more"].as_u64()),
        (8, Some(11))
    );
    assert!(
        paged.to_string().len() < 6_000,
        "{} bytes",
        paged.to_string().len()
    );
    for bad in [
        json!({"path": "nothing"}),
        json!({"path": "../x"}),
        json!({"path": "snd", "target_lufs": 5.0}),
    ] {
        assert!(a.call("audio_check", bad.clone()).is_err(), "{bad}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
