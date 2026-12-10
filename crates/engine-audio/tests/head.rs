//! Sound placed round the head (decision 0508, roadmap AUD-9), checked without ears: offline
//! mixdowns through the player's own code, measured at each ear. A source behind sounds
//! darker than the same source in front although both ears hear the same delay; a source
//! below has its notch lower than one above; the far ear hears a side source about 0.66 ms
//! late; a turning head makes no clicks; and without a headset the default stays panning.

use engine_audio::{AudioModule, Player, SoundBank, SoundDirection};
use engine_core::{Module, Sim};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;

const RATE: u32 = 48_000;
const DT: f32 = 1.0 / 60.0;

/// One second of white noise and of a 500 Hz sine (a whole number of periods, so both loop
/// without a seam).
fn bank() -> SoundBank {
    let mut seed: u32 = 1;
    let noise: Arc<[f32]> = (0..RATE)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 * 0.6 - 0.3
        })
        .collect();
    let sine: Arc<[f32]> = (0..RATE)
        .map(|i| 0.3 * (std::f32::consts::TAU * 500.0 * i as f32 / RATE as f32).sin())
        .collect();
    let mut bank = SoundBank::default();
    bank.insert("noise", RATE, noise).unwrap();
    bank.insert("sine", RATE, sine).unwrap();
    bank
}

/// A listener at the origin facing -Z (with a `SoundHead` when `head`) and one looping
/// source at `at`.
fn sim(at: [f32; 3], sound: &str, head: bool) -> Sim {
    let mut ears = json!({ "AudioListener": { "volume": 1.0 } });
    if head {
        ears["SoundHead"] = json!({ "radius": 0.0875, "near_field": 1.0 });
    }
    let scene = json!({ "format": "marionette.scene", "version": 1, "resources": {}, "entities": [
        { "id": 1, "name": "ears", "components": ears },
        { "id": 2, "name": "source", "components": {
            "Position": { "x": at[0], "y": at[1], "z": at[2] },
            "AudioSource": { "sound": sound, "volume": 1.0, "looping": true, "trigger": "OnStart" } } }
    ] });
    let modules = Arc::new(vec![Box::new(AudioModule) as Box<dyn Module>]);
    let mut sim = Sim::with_modules(&scene.to_string(), None, 1, modules, Default::default()).unwrap();
    sim.world.insert_resource(bank());
    sim
}

/// Renders `ticks` ticks; `head_at(tick)` is the headset's pose that tick, if any.
fn render(
    sim: &mut Sim,
    direction: SoundDirection,
    ticks: u64,
    head_at: impl Fn(u64) -> Option<([f32; 3], [f32; 4])>,
) -> Vec<[f32; 2]> {
    let mut p = Player::offline(PathBuf::from("."), RATE).unwrap();
    p.set_direction(direction);
    let end_of = |t: u64| (t as f64 * f64::from(DT) * f64::from(RATE)).round() as usize;
    let mut out = Vec::new();
    for t in 0..ticks {
        sim.step();
        p.set_head(head_at(t));
        let problems = p.frame(&mut sim.world, DT);
        assert!(problems.is_empty(), "{problems:?}");
        p.render_frames(end_of(t + 1) - end_of(t), &mut out).unwrap();
    }
    out
}

/// One second of a still source round the head, after the first fifth of a second.
fn still(at: [f32; 3], sound: &str) -> Vec<[f32; 2]> {
    let out = render(&mut sim(at, sound, true), SoundDirection::Head, 72, |_| None);
    out[RATE as usize / 5..].to_vec()
}

/// Mean power of channel `ch` at the frequencies `hz` (Goertzel over 1,024 frame blocks).
fn power(frames: &[[f32; 2]], ch: usize, hz: &[f64]) -> f64 {
    let mut total = 0.0;
    for &f in hz {
        let c = 2.0 * (std::f64::consts::TAU * f / f64::from(RATE)).cos();
        for block in frames.as_chunks::<1024>().0 {
            let (mut s1, mut s2) = (0.0f64, 0.0f64);
            for x in block {
                let s = f64::from(x[ch]) + c * s1 - s2;
                s2 = s1;
                s1 = s;
            }
            total += s1 * s1 + s2 * s2 - c * s1 * s2;
        }
    }
    total
}

fn db(a: f64, b: f64) -> f64 {
    10.0 * (a.max(1e-30) / b.max(1e-30)).log10()
}

fn spread(from: f64, to: f64) -> Vec<f64> {
    (0..9).map(|i| from + (to - from) * f64::from(i) / 8.0).collect()
}

/// Treble over bass at one ear, in decibels.
fn tilt(frames: &[[f32; 2]], ch: usize) -> f64 {
    db(
        power(frames, ch, &spread(4_000.0, 9_000.0)),
        power(frames, ch, &spread(200.0, 700.0)),
    )
}

#[test]
fn front_and_back_differ_at_the_ears_though_the_delay_is_the_same() {
    // 30 degrees left of front and 30 degrees left of straight behind, 3 m away.
    let (s, c) = (1.5f32, 2.598f32);
    let front = still([-s, 0.0, -c], "bank:noise");
    let back = still([-s, 0.0, c], "bank:noise");
    let (f_near, b_near) = (tilt(&front, 0), tilt(&back, 0));
    let (f_far, b_far) = (tilt(&front, 1), tilt(&back, 1));
    println!("treble over bass, near ear: front {f_near:.1} dB, back {b_near:.1} dB");
    println!("treble over bass, far ear: front {f_far:.1} dB, back {b_far:.1} dB");
    // The near ear carries it (behind, the outer ear shades the treble); the far ear is in
    // the head's shadow either way, so it differs little (it is not brighter behind).
    assert!(
        f_near - b_near > 3.0,
        "near ear: front {f_near:.1} dB, back {b_near:.1} dB"
    );
    assert!(f_far >= b_far, "far ear: front {f_far:.1} dB, back {b_far:.1} dB");
    // The treble difference between the ears differs too.
    let (f_ild, b_ild) = (f_near - f_far, b_near - b_far);
    println!("treble difference between the ears: front {f_ild:.1} dB, back {b_ild:.1} dB");
    assert!(f_ild - b_ild > 3.0, "front {f_ild:.1} dB, back {b_ild:.1} dB");
    // The cone of confusion: the delay between the ears is the same in front and behind.
    assert_eq!(lag(&front), lag(&back));
}

#[test]
fn up_and_down_differ_by_where_the_notch_is() {
    // 40 degrees up and 40 degrees down, in front, 3 m away.
    let (h, d) = (1.928f32, 2.298f32);
    let up = still([0.0, h, -d], "bank:noise");
    let down = still([0.0, -h, -d], "bank:noise");
    let notch = |m: &[[f32; 2]], ch: usize| {
        db(
            power(m, ch, &spread(5_500.0, 6_500.0)),
            power(m, ch, &spread(9_500.0, 10_500.0)),
        )
    };
    for ch in 0..2 {
        let (u, d) = (notch(&up, ch), notch(&down, ch));
        println!("ear {ch}: 6 kHz over 10 kHz, up {u:.1} dB, down {d:.1} dB");
        assert!(u - d > 6.0, "ear {ch}: up {u:.1} dB, down {d:.1} dB");
    }
}

/// Frames the right ear lags the left (cross-correlation peak within 1.5 ms).
fn lag(frames: &[[f32; 2]]) -> i64 {
    let n = frames.len().min(RATE as usize / 2);
    let x = &frames[100..n];
    (-72i64..=72)
        .max_by(|&a, &b| {
            let c = |k: i64| -> f64 {
                x.iter()
                    .enumerate()
                    .skip(80)
                    .take(x.len() - 160)
                    .map(|(i, f)| f64::from(f[0]) * f64::from(x[(i as i64 + k) as usize][1]))
                    .sum()
            };
            c(a).total_cmp(&c(b))
        })
        .unwrap()
}

#[test]
fn the_far_ear_hears_a_side_source_late() {
    let left = still([-3.0, 0.0, 0.0], "bank:noise");
    let right = still([3.0, 0.0, 0.0], "bank:noise");
    // 0.656 ms at 48 kHz is 31.5 frames.
    let (l, r) = (lag(&left), lag(&right));
    println!("a source on the left: the right ear lags {l} frames; on the right {r}");
    assert!((30..=33).contains(&l), "{l}");
    assert!((-33..=-30).contains(&r), "{r}");
    // And louder at the near ear in the treble.
    assert!(tilt(&left, 0) - tilt(&left, 1) > 10.0);
}

/// Largest second difference of channel `ch`: a step or a kink in the signal shows here,
/// a smooth 500 Hz sine stays near `A (2 pi 500 / 48000)^2`.
fn roughness(frames: &[[f32; 2]], ch: usize) -> f32 {
    frames
        .windows(3)
        .map(|w| (w[2][ch] - 2.0 * w[1][ch] + w[0][ch]).abs())
        .fold(0.0, f32::max)
}

/// Rotation about +Y (turning left) by `deg` degrees.
fn yaw(deg: f32) -> [f32; 4] {
    let h = deg.to_radians() / 2.0;
    [0.0, h.sin(), 0.0, h.cos()]
}

#[test]
fn a_turning_head_makes_no_clicks() {
    let at = [0.0, 0.0, -2.0];
    let still_out = render(&mut sim(at, "bank:sine", true), SoundDirection::Auto, 60, |_| {
        Some(([0.0; 3], yaw(0.0)))
    });
    // A full turn in two seconds, then a jump of 90 degrees in one frame, held.
    let turning = render(&mut sim(at, "bank:sine", true), SoundDirection::Auto, 180, |t| {
        let deg = if t < 120 { t as f32 * 3.0 } else { 90.0 };
        Some(([0.0; 3], yaw(deg)))
    });
    let skip = RATE as usize / 10;
    for ch in 0..2 {
        let calm = roughness(&still_out[skip..], ch);
        let rough = roughness(&turning[skip..], ch);
        println!("ear {ch}: largest second difference still {calm:.5}, turning {rough:.5}");
        // Bound: a turn may add at most half again to a still head's roughness. A click of
        // a level step of only 1% of the sine's 0.3 would add 0.003, about seven times it.
        assert!(rough <= calm * 1.5, "ear {ch}: {rough} against {calm} still");
    }
    // Level steps: the RMS of each 10 ms window (five periods) differs from the one before
    // by under 1 dB, through the whole turn and the jump.
    let w = RATE as usize / 100;
    for ch in 0..2 {
        let levels: Vec<f64> = turning[skip..]
            .chunks_exact(w)
            .map(|c| (c.iter().map(|f| f64::from(f[ch]).powi(2)).sum::<f64>() / w as f64).sqrt())
            .collect();
        let step = levels
            .windows(2)
            .map(|p| db(p[1] * p[1], p[0] * p[0]).abs())
            .fold(0.0, f64::max);
        println!("ear {ch}: largest level step between 10 ms windows {step:.2} dB");
        assert!(step < 1.0, "ear {ch}: {step:.2} dB");
    }
}

#[test]
fn speakers_keep_panning_and_replays_match() {
    let at = [-2.0, 1.0, -1.0];
    let plain = render(
        &mut sim(at, "bank:noise", false),
        SoundDirection::Auto,
        30,
        |_| None,
    );
    // A scene with a head but no headset: Auto pans, byte for byte as without the head.
    let auto = render(&mut sim(at, "bank:noise", true), SoundDirection::Auto, 30, |_| {
        None
    });
    assert!(plain == auto, "Auto without a headset must pan as before");
    // Pan wins over a headset; Head works without one (headphones).
    let pan = render(&mut sim(at, "bank:noise", true), SoundDirection::Pan, 30, |_| {
        Some(([0.0; 3], [0.0, 0.0, 0.0, 1.0]))
    });
    assert!(plain == pan);
    let head = render(&mut sim(at, "bank:noise", true), SoundDirection::Head, 30, |_| {
        None
    });
    assert!(head != plain);
    let again = render(&mut sim(at, "bank:noise", true), SoundDirection::Head, 30, |_| {
        None
    });
    assert!(head == again, "the same scene must render the same bytes");
}
