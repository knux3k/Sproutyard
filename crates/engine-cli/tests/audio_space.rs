//! Space through real physics (decisions 0499 and 0500, roadmap AUD-4): a scene built with
//! operations, its wall a fixed collider and its listener inside its own kinematic capsule.
//! `audio_mix` says the source is behind the wall and hears it 12 dB lower and closed to
//! 1 kHz; `audio_render` darkens the high bands and reports the occluded voice and the hall's
//! reverb; moved past the wall's end, the source is clear again.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::PathBuf;

const S: &str = "s.scene.json";

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

fn pose(at: [f32; 3]) -> Value {
    json!({ "translation": { "x": at[0], "y": at[1], "z": at[2] },
        "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
        "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } })
}

/// A listener in a capsule at the origin facing -Z, inside a hall; a 10 m wide wall at
/// z = -2; a looping drum stem 5 m ahead at `x` with `SoundOcclusion`. Returns the agent, its
/// folder and the source's id.
fn project(tag: &str) -> (Agent, PathBuf, u64) {
    let dir = std::env::temp_dir().join(format!("sproutyard-space-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut a = Agent::new(&dir, false);
    call(&mut a, "scene_create", json!({ "scene": S }));
    call(
        &mut a,
        "resource_set",
        json!({ "scene": S, "resource": "PhysicsSettings",
            "value": { "mode": "Dim3", "gravity": { "x": 0.0, "y": 0.0, "z": 0.0 } } }),
    );
    call(
        &mut a,
        "entity_create",
        json!({ "scene": S, "components": {
            "AudioListener": { "volume": 1.0 }, "Transform": pose([0.0; 3]),
            "RigidBody": { "kind": "Kinematic", "angular_damping": 0.0, "gravity_scale": 0.0,
                "linear_damping": 0.0, "lock_rotations": true },
            "Collider": { "density": 1.0, "friction": 0.5, "restitution": 0.0, "sensor": false,
                "shape": { "Capsule": { "half_height": 0.5, "radius": 0.4 } } } } }),
    );
    call(
        &mut a,
        "entity_create",
        json!({ "scene": S, "components": {
            "Transform": pose([0.0, 0.0, -2.0]),
            "Collider": { "density": 1.0, "friction": 0.5, "restitution": 0.0, "sensor": false,
                "shape": { "Cuboid": { "half_extents": { "x": 5.0, "y": 3.0, "z": 0.1 } } } } } }),
    );
    call(
        &mut a,
        "entity_create",
        json!({ "scene": S, "components": {
            "Transform": pose([0.0, 1.0, -4.0]),
            "ReverbZone": { "size": { "x": 20.0, "y": 6.0, "z": 20.0 }, "fade": 2.0, "decay": 2.0,
                "wet": 0.4 } } }),
    );
    let made = call(
        &mut a,
        "entity_create",
        json!({ "scene": S, "components": {
            "Transform": pose([0.5, 0.0, -5.0]),
            "AudioSource": { "sound": "builtin:music_drums", "volume": 1.0, "looping": true,
                "trigger": "OnStart" },
            "SoundSpatial": { "min_distance": 1.0, "max_distance": 50.0, "rolloff": "Inverse",
                "rear_muffle": 0.0, "doppler": 0.0 },
            "SoundOcclusion": { "db": 12.0, "lowpass_hz": 1000.0 } } }),
    );
    let id = made["id"].as_u64().unwrap();
    (a, dir, id)
}

fn band(r: &Value, name: &str) -> f64 {
    let b = r["report"]["bands"].as_array().unwrap();
    f(&b.iter().find(|b| b["name"] == name).unwrap()["rms"])
}

#[test]
fn a_wall_occludes_through_real_colliders_and_the_hall_rings() {
    let (mut a, dir, id) = project("wall");
    let m = call(&mut a, "audio_mix", json!({ "scene": S, "ticks": 1 }));
    let s = &m["sources"][0];
    assert_eq!(s["id"], id);
    assert_eq!(s["occluded"], true, "{m}");
    assert!((f(&s["lowpass_hz"]) - 1000.0).abs() < 1.0, "{s}");
    let space = &m["space"];
    assert_eq!(
        (space["zones"].as_u64(), f(&space["decay"])),
        (Some(1), 2.0),
        "{m}"
    );
    let walled = call(&mut a, "audio_render", json!({ "scene": S, "ticks": 90 }));
    assert_eq!(walled["voices"]["occluded"], 1, "{walled}");
    assert_eq!(walled["space"]["zones"], 1);

    // Past the wall's end the source is clear.
    // `Position` too, where it is kept beside `Transform`; the sound is placed by it first.
    call(
        &mut a,
        "component_set",
        json!({ "scene": S, "id": id, "component": "Transform", "value": pose([15.0, 0.0, -5.0]) }),
    );
    call(
        &mut a,
        "component_set",
        json!({ "scene": S, "id": id, "component": "Position", "value": { "x": 15.0, "y": 0.0, "z": -5.0 } }),
    );
    let m = call(&mut a, "audio_mix", json!({ "scene": S, "ticks": 1 }));
    assert_eq!(m["sources"][0]["occluded"], false, "{m}");
    let clear = call(&mut a, "audio_render", json!({ "scene": S, "ticks": 90 }));
    assert!(clear["voices"].get("occluded").is_none(), "{clear}");

    let ratio = |name: &str| 20.0 * (band(&walled, name) / band(&clear, name)).log10();
    let (low, high) = (ratio("low"), ratio("high"));
    println!("behind a collider: low band {low:.1} dB, high band {high:.1} dB");
    assert!(high < low - 15.0, "high {high:.1} dB, low {low:.1} dB");
    let _ = std::fs::remove_dir_all(&dir);
}
