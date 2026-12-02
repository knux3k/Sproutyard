//! Proofs for one-shot sounds, cues, variants and voice limits (decision 0498, roadmap
//! AUD-3): scripts and cues write requests, the audio module turns them into `sound` events,
//! and the mixdown shows the voice limits at work.
#![cfg(feature = "script")]

use marionette_agent::Agent;
use serde_json::{Value, json};
use std::path::PathBuf;

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

fn xform(x: f64) -> Value {
    json!({ "translation": { "x": x, "y": 0.0, "z": 0.0 },
        "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
        "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } })
}

fn entity(id: u64, name: &str, components: Value) -> Value {
    json!({ "id": id, "name": name, "components": components })
}

/// A project with `s.scene.json` (a listener at the origin, then `extra` entities) and its
/// scripts.
fn project(tag: &str, resources: Value, extra: Vec<Value>, scripts: &[(&str, &str)]) -> (Agent, PathBuf) {
    let d = std::env::temp_dir().join(format!("marionette-oneshot-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    for (name, text) in scripts {
        std::fs::write(d.join(name), text).unwrap();
    }
    let mut entities = vec![entity(
        1,
        "ears",
        json!({ "AudioListener": { "volume": 1.0 }, "Transform": xform(0.0) }),
    )];
    entities.extend(extra);
    let scene =
        json!({ "format": "marionette.scene", "version": 1, "resources": resources, "entities": entities });
    std::fs::write(d.join("s.scene.json"), scene.to_string()).unwrap();
    (Agent::new(&d, false), d)
}

/// Runs the scene for `ticks` in a session; returns its id.
fn session(a: &mut Agent, seed: u64, ticks: u64) -> String {
    let s = call(
        a,
        "session_start",
        json!({ "scene": "s.scene.json", "seed": seed, "ticks": ticks }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    let errors = call(
        a,
        "observe_events",
        json!({ "session": id, "kind": "script_error" }),
    );
    assert_eq!(errors["events"], json!([]), "script errors");
    id
}

fn events(a: &mut Agent, id: &str, kind: &str) -> Vec<Value> {
    call(
        a,
        "observe_events",
        json!({ "session": id, "kind": kind, "limit": 1000 }),
    )["events"]
        .as_array()
        .unwrap()
        .clone()
}

fn near(v: &Value, want: f64) {
    let got = v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"));
    assert!((got - want).abs() < 1e-4, "{got} != {want}");
}

#[test]
fn a_script_plays_a_sound_at_a_point_and_one_that_follows_and_stops_it() {
    let script = r#"
export function update(self: Entity): void {
  const out: Record<string, string> = {};
  const refuse = (k: string, f: () => void) => {
    try { f(); out[k] = "allowed"; } catch (e) { out[k] = String((e as Error).message).split(":")[0]; }
  };
  if (engine.tick === 1) {
    engine.playSound("builtin:beep", { at: { x: -2, y: 0, z: 0 }, volume: 0.5, pitch: 1.5, bus: "fx" });
    engine.playSound("builtin:thud", { follow: engine.find("mover")! });
    engine.playSound("builtin:jump");
    refuse("empty", () => engine.playSound(""));
    refuse("pitch", () => engine.playSound("builtin:beep", { pitch: 20 }));
    refuse("volume", () => engine.playSound("builtin:beep", { volume: -1 }));
    refuse("point", () => engine.playSound("builtin:beep", { at: { x: NaN, y: 0, z: 0 } }));
    refuse("entity", () => engine.playSound("builtin:beep", { follow: 999 }));
    refuse("stop_entity", () => engine.stopSound(999));
    refuse("stop_fade", () => engine.stopSound(2, -1));
    engine.emit("probe", out);
  }
  if (engine.tick === 3) engine.stopSound(engine.find("mover")!, 0.1);
}
"#;
    let (mut a, d) = project(
        "script",
        json!({}),
        vec![
            entity(2, "mover", json!({ "Transform": xform(4.0) })),
            entity(3, "caller", json!({ "Script": { "path": "caller.ts" } })),
        ],
        &[("caller.ts", script)],
    );
    let id = session(&mut a, 1, 6);
    let probe = events(&mut a, &id, "probe");
    assert_eq!(
        probe[0]["detail"],
        json!({ "empty": "script.bad_value", "pitch": "script.bad_value", "volume": "script.bad_value",
                "point": "script.bad_value", "entity": "script.no_entity",
                "stop_entity": "script.no_entity", "stop_fade": "script.bad_value" })
    );
    let sounds = events(&mut a, &id, "sound");
    assert_eq!(sounds.len(), 3, "{sounds:?}");
    // At a point, 2 m to the left: gain 0.5 / (1 + 2), panned hard left, 1.5x, on a bus.
    let beep = &sounds[0];
    assert_eq!((beep["tick"].as_u64(), beep["entity"].as_u64()), (Some(1), None));
    let d0 = &beep["detail"];
    assert_eq!(d0["sound"], "builtin:beep");
    near(&d0["gain"], 0.5 / 3.0);
    near(&d0["pan"], -1.0);
    near(&d0["pitch"], 1.5);
    assert_eq!(d0["bus"], "fx");
    // Following: tied to the entity's id, heard from where it stands.
    assert_eq!(sounds[1]["entity"], 2);
    near(&sounds[1]["detail"]["gain"], 1.0 / 5.0);
    assert_eq!(sounds[1]["detail"]["request"], true);
    // Neither: heard at the listener at full volume.
    near(&sounds[2]["detail"]["gain"], 1.0);
    near(&sounds[2]["detail"]["pan"], 0.0);
    let stops = events(&mut a, &id, "sound_stop");
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0]["tick"], 3);
    assert_eq!(stops[0]["detail"]["entity"], 2);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn cues_play_when_an_entity_is_destroyed_or_an_event_names_it() {
    let script = r#"
export function update(self: Entity): void {
  if (engine.tick === 2) engine.emit("hit");
  if (engine.tick === 4) engine.destroy(engine.find("crate")!);
}
"#;
    let (mut a, d) = project(
        "cues",
        json!({}),
        vec![
            entity(
                2,
                "crate",
                json!({ "Transform": xform(3.0), "SoundBus": { "bus": "fx" },
                    "SoundCues": { "cues": [
                        { "when": "OnDestroy", "sound": "builtin:thud", "volume": 0.8 },
                        { "when": { "OnEvent": { "kind": "hit", "anywhere": false } }, "sound": "builtin:beep", "volume": 1.0 }
                    ] } }),
            ),
            entity(
                4,
                "bell",
                json!({ "Transform": xform(-3.0),
                    "SoundCues": { "cues": [
                        { "when": { "OnEvent": { "kind": "hit", "anywhere": true } }, "sound": "builtin:jump", "volume": 1.0 }
                    ] } }),
            ),
            entity(3, "caller", json!({ "Script": { "path": "caller.ts" } })),
        ],
        &[("caller.ts", script)],
    );
    let id = session(&mut a, 1, 8);
    let sounds = events(&mut a, &id, "sound");
    let list: Vec<(u64, String)> = sounds
        .iter()
        .map(|e| {
            (
                e["tick"].as_u64().unwrap(),
                e["detail"]["sound"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    // The crate's own `hit` cue does not fire (the event names the caller); the bell's
    // `anywhere` cue does, once. The crate's destroy cue sounds where it stood, on its bus,
    // although the entity is gone by the time the audio module looks.
    assert_eq!(
        list,
        [(2, "builtin:jump".to_string()), (4, "builtin:thud".to_string())],
        "{sounds:?}"
    );
    let thud = &sounds[1];
    assert_eq!(
        thud["entity"],
        Value::Null,
        "an entity that is gone is not followed"
    );
    near(&thud["detail"]["gain"], 0.8 / 4.0);
    near(&thud["detail"]["pan"], 1.0);
    assert_eq!(thud["detail"]["bus"], "fx");
    let _ = std::fs::remove_dir_all(d);
}

/// The sounds, pitches and volumes a seed picks for twenty beats.
fn picks(seed: u64) -> Vec<(String, f64, f64)> {
    let script =
        "export function update(self: Entity): void { if (engine.tick < 20) engine.emit(\"beat\"); }\n";
    let (mut a, d) = project(
        &format!("variants{seed}"),
        json!({}),
        vec![
            entity(
                2,
                "voice",
                json!({ "Transform": xform(1.0),
                    "SoundVariants": { "sounds": ["builtin:beep", "builtin:jump", "builtin:thud"],
                        "pitch_range": [0.8, 1.2], "volume_range": [0.5, 1.0] },
                    "SoundCues": { "cues": [
                        { "when": { "OnEvent": { "kind": "beat", "anywhere": true } }, "sound": "builtin:beep", "volume": 1.0 }
                    ] } }),
            ),
            entity(3, "caller", json!({ "Script": { "path": "caller.ts" } })),
        ],
        &[("caller.ts", script)],
    );
    let id = session(&mut a, seed, 22);
    let out = events(&mut a, &id, "sound")
        .iter()
        .map(|e| {
            let d = &e["detail"];
            (
                d["sound"].as_str().unwrap().to_string(),
                d["pitch"].as_f64().unwrap(),
                d["volume"].as_f64().unwrap(),
            )
        })
        .collect();
    let _ = std::fs::remove_dir_all(d);
    out
}

#[test]
fn variants_pick_the_same_sounds_for_one_seed_and_other_ones_for_another() {
    let a = picks(5);
    assert_eq!(a.len(), 20);
    assert_eq!(a, picks(5), "one seed, one sequence");
    assert_ne!(a, picks(6), "another seed, another sequence");
    for (sound, pitch, volume) in &a {
        assert!(["builtin:beep", "builtin:jump", "builtin:thud"].contains(&sound.as_str()));
        assert!(
            (0.8..=1.2).contains(pitch) && (0.5..=1.0).contains(volume),
            "{pitch} {volume}"
        );
    }
    let distinct: std::collections::BTreeSet<&String> = a.iter().map(|p| &p.0).collect();
    assert!(distinct.len() >= 2, "{distinct:?}");
}

const SEVEN: [&str; 7] = [
    "builtin:beep",
    "builtin:jump",
    "builtin:thud",
    "builtin:music_pad",
    "builtin:music_bass",
    "builtin:music_drums",
    "builtin:music_lead",
];

/// A hundred loud one-shots in one tick, over seven sounds, through a limiter on `master`.
fn hundred(tag: &str) -> (Agent, PathBuf) {
    let sounds = serde_json::to_string(&SEVEN).unwrap();
    let script = format!(
        "export function update(self: Entity): void {{\n  if (engine.tick !== 1) return;\n  const names = {sounds};\n  for (let i = 0; i < 100; i++) engine.playSound(names[i % 7], {{ volume: 1 }});\n}}\n"
    );
    let (a, d) = project(
        tag,
        json!({ "AudioMix": { "buses": [
            { "name": "master", "parent": "", "volume": 1.0, "mute": false, "lowpass_hz": 20000.0,
              "highpass_hz": 0.0, "reverb_send": 0.0, "pause_with_game": false, "duck": null }
        ] } }),
        vec![entity(3, "caller", json!({ "Script": { "path": "caller.ts" } }))],
        &[("caller.ts", &script)],
    );
    (a, d)
}

#[test]
fn a_hundred_one_shots_in_one_tick_stay_under_the_voice_cap_without_clipping() {
    let (mut a, d) = hundred("hundred");
    let r = call(
        &mut a,
        "audio_render",
        json!({ "scene": "s.scene.json", "ticks": 30 }),
    );
    let v = &r["voices"];
    // Every request was either started or dropped for being quieter than all it could replace.
    assert_eq!(
        v["started"].as_u64().unwrap() + v["dropped"].as_u64().unwrap(),
        100,
        "{v}"
    );
    assert!(v["peak"].as_u64().unwrap() <= 48, "{v}");
    // 100 sounds over 7 names means some names pass the per-sound limit of 12 and the total
    // passes 48: voices were stolen, and the report names the sounds.
    assert!(v["stolen"].as_u64().unwrap() > 0, "{v}");
    assert!(!v["by_sound"].as_array().unwrap().is_empty(), "{v}");
    assert_eq!(r["report"]["clipped"], 0, "{r}");
    assert!(r["report"]["left"]["rms"].as_f64().unwrap() > 0.01, "{r}");
    assert!(r.get("problems").is_none(), "{r}");
    // Same input, same bytes.
    let again = call(
        &mut a,
        "audio_render",
        json!({ "scene": "s.scene.json", "ticks": 30 }),
    );
    assert_eq!(r["hash"], again["hash"]);
    let _ = std::fs::remove_dir_all(d);
}
