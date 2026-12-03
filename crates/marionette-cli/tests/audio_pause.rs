//! Buses that pause with the game (decision 0505, roadmap AUD-2 part "pause"): a `WhilePaused`
//! script pauses the game at tick 60 and resumes it at tick 120. The `music` bus has
//! `pause_with_game`, the `ui` bus does not. The render shows the music fading out over
//! `PAUSE_FADE`, silent while paused and back afterwards, while `ui` plays throughout.
#![cfg(feature = "script")]

use marionette_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const PAUSE_AT: u64 = 60;
const RESUME_AT: u64 = 120;

const MENU: &str = r#"
export function update(self: Entity): void {
  const t = engine.resource("TimeControl");
  if (t === undefined) return;
  if (engine.tick === 60) engine.setResource("TimeControl", { ...t, paused: true });
  if (engine.tick === 120) engine.setResource("TimeControl", { ...t, paused: false });
}
"#;

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

fn xform() -> Value {
    json!({ "translation": { "x": 0.0, "y": 0.0, "z": 0.0 },
        "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
        "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } })
}

fn bus(name: &str, pause: bool, duck: Value) -> Value {
    json!({ "name": name, "parent": "", "volume": 1.0, "mute": false,
        "lowpass_hz": 20000.0, "highpass_hz": 0.0, "reverb_send": 0.0,
        "pause_with_game": pause, "duck": duck })
}

/// A project whose scene has a listener, the pausing menu script and, per `(sound, bus)`, a
/// looping source on that bus. `ui` ducks by 6 dB while `music` sounds.
fn project(tag: &str, sources: &[(&str, &str)]) -> (Agent, PathBuf) {
    let d = std::env::temp_dir().join(format!("marionette-audio-pause-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("menu.ts"), MENU).unwrap();
    let mut entities = vec![
        json!({ "id": 1, "name": "ears", "components": {
            "AudioListener": { "volume": 1.0 }, "Transform": xform() } }),
        json!({ "id": 2, "name": "menu", "components": {
            "Script": { "path": "menu.ts" }, "WhilePaused": {} } }),
    ];
    for (i, (sound, b)) in sources.iter().enumerate() {
        entities.push(
            json!({ "id": 3 + i as u64, "name": format!("source{i}"), "components": {
            "AudioSource": { "sound": sound, "volume": 0.5, "looping": true, "trigger": "OnStart" },
            "SoundBus": { "bus": b },
            "Transform": xform() } }),
        );
    }
    let duck = json!({ "when": "music", "db": 6.0, "attack": 0.0, "release": 0.0 });
    let resources = json!({
        "TimeControl": { "paused": false, "scale": 1.0, "paused_ticks": 0 },
        "AudioMix": { "buses": [bus("master", false, Value::Null), bus("music", true, Value::Null),
            bus("ui", false, duck)] },
    });
    let scene =
        json!({ "format": "marionette.scene", "version": 1, "resources": resources, "entities": entities });
    std::fs::write(d.join("s.scene.json"), scene.to_string()).unwrap();
    (Agent::new(&d, false), d)
}

/// Renders `ticks` to `w.wav`; returns the op's output and the samples (interleaved stereo).
fn render(a: &mut Agent, dir: &Path, ticks: u64) -> (Value, Vec<f64>) {
    let r = call(
        a,
        "audio_render",
        json!({ "scene": "s.scene.json", "ticks": ticks, "wav": "w.wav" }),
    );
    let bytes = std::fs::read(dir.join("w.wav")).unwrap();
    let samples = bytes[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| f64::from(i16::from_le_bytes(*c)) / 32767.0)
        .collect();
    (r, samples)
}

/// RMS of ticks `from..to` (60 ticks a second, 48 kHz).
fn rms(samples: &[f64], from: u64, to: u64) -> f64 {
    let at = |t: u64| (t * 800 * 2) as usize;
    let w = &samples[at(from)..at(to)];
    (w.iter().map(|x| x * x).sum::<f64>() / w.len() as f64).sqrt()
}

#[test]
fn a_paused_bus_goes_silent_and_comes_back_while_another_plays_on() {
    let (mut a, dir) = project("music", &[("builtin:beep", "music")]);
    let (r, s) = render(&mut a, &dir, 180);
    assert!(r.get("problems").is_none(), "{r}");
    let before = rms(&s, 10, PAUSE_AT);
    // The fade takes 0.1 s (6 ticks); from then on the music bus is held.
    let held = rms(&s, PAUSE_AT + 7, RESUME_AT);
    let after = rms(&s, RESUME_AT + 7, 180);
    assert!(before > 0.01, "{before}");
    assert!(held < 1e-4, "held {held}, before {before}");
    assert!(
        (after / before - 1.0).abs() < 0.1,
        "after {after}, before {before}"
    );
    assert_eq!(r["report"]["clicks"], 0, "{r}");
    assert_eq!(r["report"]["clipped"], 0, "{r}");
    // Same scene, same bytes.
    let (again, _) = render(&mut a, &dir, 180);
    assert_eq!(r["hash"], again["hash"]);

    let (mut a, dir) = project("ui", &[("builtin:beep", "ui")]);
    let (r, s) = render(&mut a, &dir, 180);
    let before = rms(&s, 10, PAUSE_AT);
    let held = rms(&s, PAUSE_AT + 7, RESUME_AT);
    assert!(before > 0.01, "{before}");
    assert!(
        (held / before - 1.0).abs() < 0.1,
        "a bus without pause_with_game plays on: {r}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn reports_name_held_buses_and_held_music_stops_ducking() {
    let (mut a, dir) = project("report", &[("builtin:beep", "music"), ("builtin:thud", "ui")]);
    // Ends inside the pause: music is held, and ui no longer ducks under it.
    let (r, _) = render(&mut a, &dir, 100);
    let buses = r["buses"].as_array().unwrap();
    let find = |n: &str| buses.iter().find(|b| b["name"] == n).unwrap().clone();
    assert_eq!(find("music")["paused"], true, "{r}");
    assert_eq!(find("ui")["paused"], false, "{r}");
    assert_eq!(f(&find("ui")["duck_db"]), 0.0, "{r}");
    assert!((f(&find("ui")["duck_db_max"]) - 6.0).abs() < 1e-4, "{r}");
    // `audio_mix` on the scene at tick 100 says the same from the simulation's side.
    let m = call(
        &mut a,
        "audio_mix",
        json!({ "scene": "s.scene.json", "ticks": 100 }),
    );
    let mb = m["buses"].as_array().unwrap();
    let held: Vec<&Value> = mb
        .iter()
        .filter(|b| b["paused"] == true)
        .map(|b| &b["name"])
        .collect();
    assert_eq!(held, [&json!("music")], "{m}");
    let m = call(
        &mut a,
        "audio_mix",
        json!({ "scene": "s.scene.json", "ticks": 150 }),
    );
    assert!(
        m["buses"]
            .as_array()
            .unwrap()
            .iter()
            .all(|b| b.get("paused").is_none()),
        "{m}"
    );
    let _ = std::fs::remove_dir_all(dir);
}
