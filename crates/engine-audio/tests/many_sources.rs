//! Many sources (decisions 0506 and 0507, roadmap AUD-8): only what is heard is played.
//! Offline mixdowns through the player's own code show that 5,000 sources sound like their
//! loudest 48, that a source coming into earshot starts in phase, that replays render the
//! same bytes, and that a `SoundField` plays from counts per cell.

use engine_audio::{AudioModule, Mixdown, SoundBank, render};
use engine_core::{Module, Sim};
use serde_json::{Value, json};
use std::sync::Arc;

const RATE: u32 = 48_000;

fn scene(resources: Value, entities: Vec<Value>) -> String {
    let mut all =
        vec![json!({ "id": 1, "name": "ears", "components": { "AudioListener": { "volume": 1.0 } } })];
    all.extend(entities);
    json!({ "format": "marionette.scene", "version": 1, "resources": resources, "entities": all }).to_string()
}

fn source(id: u64, at: [f32; 3], sound: &str, volume: f32, looping: bool) -> Value {
    json!({ "id": id, "name": format!("s{id}"), "components": {
        "Position": { "x": at[0], "y": at[1], "z": at[2] },
        "AudioSource": { "sound": sound, "volume": volume, "looping": looping, "trigger": "OnStart" } } })
}

fn mix(text: &str, ticks: u64) -> Mixdown {
    let modules = Arc::new(vec![Box::new(AudioModule) as Box<dyn Module>]);
    let mut sim = Sim::with_modules(text, None, 1, modules, Default::default()).unwrap();
    // Four short sounds of the game's own, so 48 one-shots stay under the per-sound limit.
    let jump: Arc<[f32]> = Arc::from(engine_audio::builtin_samples("jump").unwrap());
    let mut bank = SoundBank::default();
    for name in CROWD {
        bank.insert(&name[5..], 44_100, Arc::clone(&jump)).unwrap();
    }
    sim.world.insert_resource(bank);
    let m = render(&mut sim, ticks, RATE).unwrap();
    assert!(m.problems.is_empty(), "{:?}", m.problems);
    m
}

fn rms(frames: &[[f32; 2]]) -> f64 {
    let sum: f64 = frames
        .iter()
        .map(|f| f64::from(f[0]) * f64::from(f[0]) + f64::from(f[1]) * f64::from(f[1]))
        .sum();
    (sum / (2 * frames.len().max(1)) as f64).sqrt()
}

/// RMS of `a - b` over `range`, relative to the RMS of `b` there, in decibels.
fn difference_db(a: &[[f32; 2]], b: &[[f32; 2]], range: std::ops::Range<usize>) -> f64 {
    let d: Vec<[f32; 2]> = a[range.clone()]
        .iter()
        .zip(&b[range.clone()])
        .map(|(x, y)| [x[0] - y[0], x[1] - y[1]])
        .collect();
    20.0 * (rms(&d).max(1e-12) / rms(&b[range]).max(1e-12)).log10()
}

const SOUNDS: [&str; 4] = [
    "builtin:beep",
    "builtin:jump",
    "builtin:thud",
    "builtin:music_pad",
];

/// Source `i` of a town: on a spiral round the listener, farther with each one, so the
/// loudest are the first and every pan is used.
fn town(n: u64) -> Vec<Value> {
    (0..n)
        .map(|i| {
            let r = 2.0 + i as f32 * 0.02;
            let a = i as f32 * 2.399_963;
            let sound = SOUNDS[(i % 4) as usize];
            source(10 + i, [r * a.cos(), 0.0, r * a.sin()], sound, 0.05, true)
        })
        .collect()
}

#[test]
fn five_thousand_sources_sound_like_their_loudest_48_and_replay_the_same() {
    const TICKS: u64 = 30;
    let all = mix(&scene(json!({}), town(5_000)), TICKS);
    let loudest = mix(&scene(json!({}), town(48)), TICKS);
    assert_eq!(all.frames.len(), loudest.frames.len());
    let v = &all.voices;
    assert_eq!((v.playing, v.silent, v.peak), (48, 4_952, 48), "{v:?}");
    assert_eq!((v.started, v.stolen, v.silenced), (5_000, 0, 0), "{v:?}");
    let db = difference_db(&all.frames, &loudest.frames, 0..all.frames.len());
    println!("5,000 sources against their loudest 48: difference {db:.1} dB");
    assert!(db < -120.0, "{db} dB");
    assert!(rms(&all.frames) > 0.01);
    // Replays sound the same: the same bytes.
    let again = mix(&scene(json!({}), town(5_000)), TICKS);
    assert!(again.frames == all.frames, "a replay rendered other samples");
}

const CROWD: [&str; 4] = ["bank:c0", "bank:c1", "bank:c2", "bank:c3"];

/// 48 loud one-shots at the listener fill every voice; a quieter loop starts silent and
/// ranks in when they end, a quarter second later.
fn crowd_then_loop(crowd: bool) -> String {
    let mut e = vec![source(2, [9.0, 0.0, 0.0], "builtin:beep", 0.1, true)];
    if crowd {
        e.extend((0..48).map(|i| source(10 + i, [0.0, 0.0, 0.0], CROWD[i as usize % 4], 0.02, false)));
    }
    scene(json!({}), e)
}

#[test]
fn a_source_that_comes_into_earshot_is_in_phase_with_one_that_played_all_along() {
    const TICKS: u64 = 40;
    let woken = mix(&crowd_then_loop(true), TICKS);
    let along = mix(&crowd_then_loop(false), TICKS);
    let v = &woken.voices;
    assert_eq!((v.woken, v.peak, v.playing, v.silent), (1, 48, 1, 0), "{v:?}");
    assert_eq!(along.voices.woken, 0);
    // From tick 20 on (the one-shots ended near tick 15 and the glide in is 30 ms) the loop
    // that kept time silently renders the same samples as the one that sounded throughout.
    let from = 20 * RATE as usize / 60;
    let db = difference_db(&woken.frames, &along.frames, from..woken.frames.len());
    println!("woken loop against one that played all along: difference {db:.1} dB");
    assert!(db < -120.0, "{db} dB");
    // A loop restarted from its beginning instead would differ by about its own level.
    let shift = RATE as usize / 100;
    let shifted: Vec<[f32; 2]> = std::iter::repeat_n([0.0; 2], shift)
        .chain(along.frames.iter().copied())
        .take(along.frames.len())
        .collect();
    let off = difference_db(&shifted, &along.frames, from..woken.frames.len());
    assert!(off > -10.0, "a loop 10 ms out of phase differs by only {off} dB");
}

/// A loop at 5 m, and 48 louder loops that fly past the listener from 40 m on one side to
/// 40 m on the other in one second: they are heard only within 20 m.
fn fly_past(crowd: bool) -> String {
    let mut e = vec![source(2, [0.0, 0.0, 5.0], "builtin:beep", 0.06, true)];
    if crowd {
        e.extend((0..48).map(|i| {
            let mut s = source(10 + i, [-40.0, 0.0, 0.0], CROWD[i as usize % 4], 0.02, true);
            s["components"]["Velocity"] = json!({ "x": 80.0, "y": 0.0, "z": 0.0 });
            s["components"]["SoundSpatial"] = json!({ "min_distance": 1.0, "max_distance": 20.0,
                "rolloff": "Linear", "rear_muffle": 0.0, "doppler": 0.0 });
            s
        }));
    }
    scene(json!({}), e)
}

#[test]
fn a_source_that_goes_silent_and_comes_back_keeps_its_place_in_the_sound() {
    const TICKS: u64 = 60;
    let passed = mix(&fly_past(true), TICKS);
    let alone = mix(&fly_past(false), TICKS);
    let v = &passed.voices;
    assert!(v.silenced >= 1 && v.woken >= 1, "{v:?}");
    // From tick 50 the crowd is 27 m away and out of hearing: what is left is the loop, which
    // must be where it would have been had it never gone silent.
    let from = 50 * RATE as usize / 60;
    let db = difference_db(&passed.frames, &alone.frames, from..passed.frames.len());
    println!("loop silenced and woken against one alone: difference {db:.1} dB");
    assert!(db < -120.0, "{db} dB");
}

fn field_scene(count: u32) -> String {
    let resources = json!({ "SoundCounts": { "layers": [
        { "name": "people", "cell": 4.0, "cells": [ { "x": 0, "z": 0, "count": count }, { "x": 9, "z": 9, "count": 500 } ] }
    ] } });
    scene(
        resources,
        vec![json!({ "id": 2, "name": "square", "components": {
            "Position": { "x": 2.0, "y": 0.0, "z": 2.0 },
            "SoundField": { "sound": "builtin:music_pad", "count_from": "people", "radius": 10.0, "volume": 0.5, "full": 100 } } })],
    )
}

#[test]
fn a_sound_field_plays_from_counts_per_cell() {
    let quiet = mix(&field_scene(25), 20);
    let full = mix(&field_scene(100), 20);
    let none = mix(&field_scene(0), 20);
    // The far cell (36 m away) is outside the radius: only the near cell counts.
    assert_eq!(
        (full.voices.fields, full.voices.grouped),
        (1, 100),
        "{:?}",
        full.voices
    );
    assert_eq!(quiet.voices.grouped, 25);
    // A quarter of the people sound half as loud (sources add in power).
    let ratio = rms(&quiet.frames) / rms(&full.frames);
    assert!((ratio - 0.5).abs() < 0.01, "{ratio}");
    assert!(rms(&none.frames) < 1e-6);
}
