//! Space (decisions 0499 and 0500, roadmap AUD-4), checked without ears: offline mixdowns
//! through the player's own code. A burst in a hall rings on after it ends where the same
//! burst outside is silent; a longer decay rings longer, close to the decay asked for; a zone
//! the listener is outside of changes no byte; a wall between listener and source lowers the
//! high band far more than the low band; and occlusion rays stay within their cap.
//!
//! The wall here is a test ray caster (a plane), so this crate needs no physics; the CLI's
//! `audio_space` test does the same through real colliders.

use engine_audio::{AudioModule, MAX_OCCLUSION_RAYS, Mixdown, Player, SoundBank, render};
use engine_core::module::{RayCaster, RayFilter, RayHit};
use engine_core::{Module, Sim};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

const RATE: u32 = 48_000;

/// Noise: a 0.1 s burst (`burst`) and one second that loops without a seam (`noise`).
fn bank() -> SoundBank {
    let mut seed: u32 = 7;
    let mut next = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 * 0.6 - 0.3
    };
    let burst: Arc<[f32]> = (0..RATE / 10).map(|_| next()).collect();
    let noise: Arc<[f32]> = (0..RATE).map(|_| next()).collect();
    let mut bank = SoundBank::default();
    bank.insert("burst", RATE, burst).unwrap();
    bank.insert("noise", RATE, noise).unwrap();
    bank
}

fn scene(entities: Vec<Value>) -> String {
    let mut all =
        vec![json!({ "id": 1, "name": "ears", "components": { "AudioListener": { "volume": 1.0 } } })];
    all.extend(entities);
    json!({ "format": "marionette.scene", "version": 1, "resources": {}, "entities": all }).to_string()
}

/// A spatial source at `at` (in front of the listener, which faces -Z).
fn source(id: u64, at: [f32; 3], sound: &str, looping: bool, occlusion: bool) -> Value {
    let mut c = json!({
        "Position": { "x": at[0], "y": at[1], "z": at[2] },
        "AudioSource": { "sound": sound, "volume": 1.0, "looping": looping, "trigger": "OnStart" },
        "SoundSpatial": { "min_distance": 1.0, "max_distance": 50.0, "rolloff": "Inverse",
            "rear_muffle": 0.0, "doppler": 0.0 } });
    if occlusion {
        c["SoundOcclusion"] = json!({ "db": 12.0, "lowpass_hz": 1000.0 });
    }
    json!({ "id": id, "name": format!("s{id}"), "components": c })
}

/// A 20 x 6 x 30 m hall centred at `at`.
fn hall(at: [f32; 3], decay: f32) -> Value {
    json!({ "id": 50, "name": "hall", "components": {
        "Position": { "x": at[0], "y": at[1], "z": at[2] },
        "ReverbZone": { "size": { "x": 20.0, "y": 6.0, "z": 30.0 }, "fade": 2.0, "decay": decay, "wet": 0.5 } } })
}

/// A wall across the line of hearing: the plane z = -2, 10 m wide (scene id 99, no entity).
#[derive(bevy_ecs::prelude::Resource)]
struct Wall;

fn wall_ray(
    world: &bevy_ecs::world::World,
    o: [f32; 3],
    d: [f32; 3],
    max: f32,
    _: RayFilter,
) -> Option<RayHit> {
    world.get_resource::<Wall>()?;
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let u = d.map(|c| c / len);
    if u[2].abs() < 1e-6 {
        return None;
    }
    let t = (-2.0 - o[2]) / u[2];
    let p = [o[0] + u[0] * t, o[1] + u[1] * t, -2.0];
    (t > 0.0 && t <= max && p[0].abs() < 5.0 && p[1].abs() < 5.0).then_some(RayHit {
        entity: 99,
        distance: t,
        point: p,
        normal: [0.0, 0.0, -u[2].signum()],
        tile: None,
    })
}

fn sim(text: &str, wall: bool) -> Sim {
    let modules = Arc::new(vec![Box::new(AudioModule) as Box<dyn Module>]);
    let mut sim = Sim::with_modules(text, None, 1, modules, Default::default()).unwrap();
    sim.world.insert_resource(bank());
    sim.world.insert_resource(RayCaster(wall_ray));
    if wall {
        sim.world.insert_resource(Wall);
    }
    sim
}

fn mix(text: &str, ticks: u64, wall: bool) -> Mixdown {
    let m = render(&mut sim(text, wall), ticks, RATE).unwrap();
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

fn db(x: f64) -> f64 {
    20.0 * x.max(1e-12).log10()
}

/// RMS of the seconds `from..to` of a mixdown.
fn window(m: &Mixdown, from: f64, to: f64) -> f64 {
    let at = |s: f64| ((s * f64::from(RATE)) as usize).min(m.frames.len());
    rms(&m.frames[at(from)..at(to)])
}

/// The burst 3 m ahead, 1.5 s rendered.
fn burst(zone: Option<Value>) -> Mixdown {
    let mut e = vec![source(2, [0.0, 0.0, -3.0], "bank:burst", false, false)];
    e.extend(zone);
    mix(&scene(e), 90, false)
}

#[test]
fn a_burst_in_a_hall_rings_on_and_outside_it_does_not() {
    let dry = burst(None);
    let inside = burst(Some(hall([0.0; 3], 2.5)));
    let outside = burst(Some(hall([100.0, 0.0, 0.0], 2.5)));
    // The burst ends at 0.1 s (plus a glide); its tail is what is left from 0.3 s on.
    let (dry_tail, hall_tail) = (window(&dry, 0.3, 1.0), window(&inside, 0.3, 1.0));
    println!(
        "tail 0.3-1.0 s: dry {:.1} dB, in the hall {:.1} dB (burst {:.1} dB)",
        db(dry_tail),
        db(hall_tail),
        db(window(&dry, 0.0, 0.1))
    );
    assert!(dry_tail < 1e-6, "the dry burst has a tail: {dry_tail}");
    // In the hall the tail over 0.3-1.0 s is within 25 dB of the burst itself.
    let below = db(window(&dry, 0.0, 0.1)) - db(hall_tail);
    assert!(below < 25.0, "the hall tail is {below:.1} dB under the burst");
    let space = inside.space.unwrap();
    assert_eq!((space.zones, space.wet, space.decay), (1, 0.5, 2.5));
    // A zone the listener is outside of sends nothing: the same bytes as no zone at all.
    assert_eq!(outside.space.unwrap().wet, 0.0);
    assert!(outside.frames == dry.frames, "a far zone changed the sound");
}

#[test]
fn a_longer_decay_rings_longer_close_to_what_was_asked() {
    for decay in [0.8f32, 2.5] {
        let m = burst(Some(hall([0.0; 3], decay)));
        // The fall in decibels between two windows a known time apart, made per second.
        let (a, b) = (window(&m, 0.3, 0.4), window(&m, 0.6, 0.7));
        let slope = (db(a) - db(b)) / 0.3;
        let measured = 60.0 / slope;
        println!("decay asked {decay} s: tail falls {slope:.1} dB/s, so 60 dB in {measured:.2} s");
        let ratio = measured / f64::from(decay);
        assert!(
            (0.6..1.4).contains(&ratio),
            "asked {decay} s, measured {measured:.2} s"
        );
    }
}

/// Mean power at the frequencies `hz` over the channel sum (Goertzel, 1,024 frame blocks).
fn power(frames: &[[f32; 2]], hz: &[f64]) -> f64 {
    let mut total = 0.0;
    for &f in hz {
        let c = 2.0 * (std::f64::consts::TAU * f / f64::from(RATE)).cos();
        for block in frames.as_chunks::<1024>().0 {
            let (mut s1, mut s2) = (0.0f64, 0.0f64);
            for x in block {
                let s = f64::from(x[0] + x[1]) + c * s1 - s2;
                s2 = s1;
                s1 = s;
            }
            total += s1 * s1 + s2 * s2 - c * s1 * s2;
        }
    }
    total
}

fn spread(from: f64, to: f64) -> Vec<f64> {
    (0..9).map(|i| from + (to - from) * f64::from(i) / 8.0).collect()
}

#[test]
fn a_wall_lowers_the_high_band_far_more_than_the_low_band() {
    let text = scene(vec![source(2, [0.5, 0.0, -5.0], "bank:noise", true, true)]);
    let (clear, walled) = (mix(&text, 60, false), mix(&text, 60, true));
    // Settled: from a fifth of a second on.
    let (c, w) = (
        &clear.frames[RATE as usize / 5..],
        &walled.frames[RATE as usize / 5..],
    );
    let pdb = |a: f64, b: f64| 10.0 * (a.max(1e-30) / b.max(1e-30)).log10();
    let high = pdb(
        power(w, &spread(4_000.0, 9_000.0)),
        power(c, &spread(4_000.0, 9_000.0)),
    );
    let low = pdb(power(w, &spread(100.0, 400.0)), power(c, &spread(100.0, 400.0)));
    println!("behind the wall: high band (4-9 kHz) {high:.1} dB, low band (100-400 Hz) {low:.1} dB");
    // The low band falls by the 12 dB asked for; the 1 kHz low-pass takes the high band
    // down by at least another 20 dB.
    assert!((-13.5..-10.5).contains(&low), "low band {low:.1} dB");
    assert!(high < -32.0, "high band only {high:.1} dB");
    assert_eq!(walled.voices.occluded, 1);
    assert_eq!(clear.voices.occluded, 0);
    assert!(walled.voices.rays > 0);
    // Without `SoundOcclusion` the wall changes nothing.
    let plain = scene(vec![source(2, [0.5, 0.0, -5.0], "bank:noise", true, false)]);
    assert!(mix(&plain, 30, true).frames == mix(&plain, 30, false).frames);
}

#[test]
fn rays_stay_within_their_cap_and_every_source_is_reached() {
    // 64 occluded sources behind the wall, spread over it.
    let entities: Vec<Value> = (0..64u64)
        .map(|i| {
            let x = (i % 8) as f32 - 3.5;
            let y = (i / 8) as f32 * 0.5 - 1.75;
            source(10 + i, [x, y, -6.0], "bank:noise", true, true)
        })
        .collect();
    let mut s = sim(&scene(entities), true);
    let mut p = Player::offline(PathBuf::from("."), RATE).unwrap();
    let mut out = Vec::new();
    let mut last = 0;
    for t in 0..30 {
        s.step();
        assert!(p.frame(&mut s.world, 1.0 / 60.0).is_empty());
        let rays = p.voice_stats().rays;
        assert!(
            rays - last <= MAX_OCCLUSION_RAYS as u64,
            "tick {t}: {} rays",
            rays - last
        );
        last = rays;
        out.clear();
        p.render_frames(800, &mut out).unwrap();
    }
    let v = p.voice_stats();
    println!(
        "64 occluded sources: {} rays in 30 ticks, {} occluded",
        v.rays, v.occluded
    );
    assert_eq!(v.occluded, 64, "{v:?}");
}
