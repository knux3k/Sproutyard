//! Frame pacing (FRM-8, decision 0421): the automatic render scale holding a target frame
//! time under a changing load on a supplied clock, the frame cap's spacing, and the promise
//! that none of it reaches the simulation.

use engine_core::{Sim, default_registry};
use engine_render::compare::{REFERENCE_THRESHOLD, diff};
use engine_render::frame_pacing::{
    AutoScale, AutoScaleSettings, FrameCap, FramePacing, SCALE_STEP, SPIN_S, Wait, apply_factor, spin_until,
    wait, wake,
};
use engine_render::frame_stats::FrameStats;
use engine_render::{Gpu, Offscreen, Pacer, extract};
use std::path::Path;
use std::time::{Duration, Instant};

/// The same numbers on every run and machine (a small linear congruential generator).
struct Noise(u64);

impl Noise {
    /// From 0 up to 1.
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

const BOUNDS: AutoScaleSettings = AutoScaleSettings {
    min: 0.5,
    max: 1.0,
    target_fps: 0.0,
};

/// Milliseconds of every frame that do not depend on the resolution.
const FIXED_MS: f64 = 2.0;

/// What a frame costs at render scale factor `s`: a fixed part and a part that grows with the
/// pixel count, whose weight `per_pixel_ms` is the load that changes.
fn cost(per_pixel_ms: f64, s: f32) -> f64 {
    FIXED_MS + per_pixel_ms * f64::from(s) * f64::from(s)
}

/// The highest factor at which a frame still fits `target_ms`, inside the bounds.
fn ideal(per_pixel_ms: f64, target_ms: f64) -> f32 {
    (((target_ms - FIXED_MS) / per_pixel_ms).sqrt() as f32).clamp(BOUNDS.min, BOUNDS.max)
}

/// The load of frame `i`: light, heavy, a slow ramp to heavier, too heavy for the lowest
/// scale, lighter, light again. 1,500 frames each.
fn load(i: usize, heavy: f64) -> f64 {
    let (phase, at) = (i / PHASE, (i % PHASE) as f64 / PHASE as f64);
    match phase {
        0 | 5 => heavy * 0.4,
        1 => heavy,
        2 => heavy * (1.0 + 0.4 * at),
        3 => heavy * 3.0,
        _ => heavy * 0.65,
    }
}

const PHASE: usize = 1500;

/// Runs the controller over the changing load. `shown` turns a frame's cost into the frame
/// time the loop measures; `settle` frames after each change of load are not judged.
/// Returns, for the judged frames: how many, how many were more than one step from the ideal
/// factor, and how many missed a target that could be held.
fn run(
    mut auto: AutoScale,
    (target_ms, heavy): (f64, f64),
    (settle, seed): (usize, u64),
    shown: impl Fn(f64, &mut Noise) -> f64,
) -> (u32, u32, u32) {
    let mut noise = Noise(seed);
    // A frame is drawn with the factor of two frames before: frames are always on their way.
    let (mut drawn, mut next) = (auto.factor(), auto.factor());
    let (mut judged, mut off, mut missed) = (0, 0, 0);
    for i in 0..6 * PHASE {
        let k = load(i, heavy);
        // Frame times are noisy by 1% either way, so the ideal factor is a narrow band.
        let ms = cost(k, drawn) * (1.0 + 0.02 * (noise.next() - 0.5));
        let (low, high) = (ideal(k, target_ms / 1.01), ideal(k, target_ms / 0.99));
        let seen = shown(ms, &mut noise);
        // The ramp is judged all along: the scale has to follow it.
        if i % PHASE >= settle || i / PHASE == 2 {
            judged += 1;
            if drawn < low - SCALE_STEP - 1e-4 || drawn > high + SCALE_STEP + 1e-4 {
                off += 1;
            }
            if cost(k, BOUNDS.min) <= target_ms && seen > target_ms * 1.03 + 0.5 {
                missed += 1;
            }
        }
        drawn = next;
        next = auto.frame(seen);
    }
    (judged, off, missed)
}

#[test]
fn the_scale_holds_the_target_within_one_step_under_a_changing_load() {
    // 100 frames per second without vsync: the loop sees the frame time itself. From the
    // highest scale to the lowest takes 10 steps of at most 8 frames, the way back 10 steps
    // of 26: 400 frames after a change the scale has to be there.
    let target = 10.0;
    for seed in 1..=4 {
        // Loads that fit at factors from 0.94 down to 0.63, between steps and on them.
        for heavy in [9.0, 11.3, 14.0, 14.18, 17.1, 20.0] {
            let auto = AutoScale::new(BOUNDS, target, None);
            let (judged, off, missed) = run(auto, (target, heavy), (400, seed), |ms, _| ms);
            assert!(judged > 5000);
            assert_eq!(
                off, 0,
                "load {heavy}, seed {seed}: frames more than one step from the ideal scale, of {judged}"
            );
            assert!(
                missed * 50 <= judged,
                "load {heavy}, seed {seed}: {missed} of {judged} frames over the target"
            );
        }
    }
}

#[test]
fn with_vsync_the_scale_holds_the_refresh_within_one_step_too() {
    // 60 Hz with vsync: a frame takes whole refreshes, so the loop sees 16.7 ms or 33.3 ms
    // (with some jitter) and never how much room is left. After a load fell, the next try of
    // a higher scale can be 384 frames away, so the scale is judged 600 frames (10 seconds)
    // after a change.
    let q = 1000.0 / 60.0;
    for seed in 1..=4 {
        for fits_at in [0.52, 0.58, 0.64, 0.7, 0.745] {
            let heavy = (q - FIXED_MS) / fits_at;
            let auto = AutoScale::new(BOUNDS, q, Some(q));
            let (judged, off, missed) = run(auto, (q, heavy), (600, seed), |ms, noise| {
                (ms / q).ceil().max(1.0) * q + 0.6 * (noise.next() - 0.5)
            });
            assert!(judged > 5000);
            assert_eq!(
                off, 0,
                "load {heavy}, seed {seed}: frames more than one step from the ideal scale, of {judged}"
            );
            assert!(
                missed * 50 <= judged,
                "load {heavy}, seed {seed}: {missed} of {judged} frames missed a refresh"
            );
        }
    }
}

#[test]
fn a_steady_load_is_left_alone() {
    // Room to spare at the highest scale: no step, ever.
    let mut auto = AutoScale::new(BOUNDS, 10.0, None);
    let mut noise = Noise(3);
    for _ in 0..5000 {
        auto.frame(6.0 + noise.next());
    }
    assert_eq!((auto.factor(), auto.steps()), (1.0, 0));
    // A stall now and then (a load, a compile) does not move it either.
    for i in 0..5000 {
        auto.frame(if i % 100 == 0 { 80.0 } else { 6.0 });
    }
    assert_eq!((auto.factor(), auto.steps()), (1.0, 0));
}

/// The window loop's wait with a made-up clock: sleeps wake up to `overshoot_s` late, spins
/// end a few microseconds after the frame's start. Returns the new time.
fn wait_for(mut now: f64, next: f64, spin: bool, overshoot_s: f64, noise: &mut Noise) -> f64 {
    loop {
        match wait(now, next, spin) {
            Wait::Go => return now,
            Wait::Sleep => now = wake(next, spin) + overshoot_s * noise.next(),
            Wait::Spin => now = next + 2e-6 * noise.next(),
        }
    }
}

#[test]
fn the_cap_spaces_frames_within_half_a_millisecond() {
    for fps in [30.0, 60.0, 144.0, 240.0] {
        let mut cap = FrameCap::new(fps).unwrap();
        let period = cap.period();
        let mut noise = Noise(11);
        let (mut now, mut next) = (0.25, 0.0);
        let mut starts = Vec::new();
        for i in 0..2000 {
            // The OS wakes the loop up to 0.9 ms late; the last millisecond is spun.
            now = wait_for(now, next, true, SPIN_S * 0.9, &mut noise);
            let start = now;
            starts.push(start);
            // A frame takes 5% to 60% of the period; frame 1,000 stalls for 80 ms.
            now += if i == 1000 {
                0.080
            } else {
                period * (0.05 + 0.55 * noise.next())
            };
            next = cap.frame(start, now);
        }
        for (i, w) in starts.windows(2).enumerate() {
            let gap = w[1] - w[0];
            if i == 1000 {
                assert!(
                    (gap - 0.080).abs() < 0.0005,
                    "the frame after a stall starts at once"
                );
            } else {
                assert!(
                    (gap - period).abs() < 0.0005,
                    "{fps} fps: frames {i} and {} start {:.3} ms apart",
                    i + 1,
                    gap * 1000.0
                );
            }
        }
    }
    // Without the spin the same loop is as uneven as the OS timer: that is why it spins.
    let mut cap = FrameCap::new(144.0).unwrap();
    let mut noise = Noise(11);
    let (mut now, mut next, mut last, mut worst) = (0.0f64, 0.0f64, None::<f64>, 0.0f64);
    for _ in 0..2000 {
        now = wait_for(now, next, false, 0.0009, &mut noise);
        if let Some(l) = last {
            worst = worst.max((now - l - cap.period()).abs());
        }
        last = Some(now);
        next = cap.frame(now, now + 0.001);
        now += 0.001;
    }
    assert!(worst > 0.0005, "{worst}");
}

#[test]
fn the_cap_holds_its_spacing_on_the_real_clock() {
    // The loop of `window.rs` in small: sleep, spin the last millisecond, work, present.
    let mut pacing = FramePacing::new(Some(250.0), None);
    pacing.display(false, None);
    let mut stats = FrameStats::default();
    let mut starts = Vec::new();
    let mut next: Option<Instant> = None;
    while starts.len() < 150 {
        if let Some(n) = next {
            match pacing.wait(Instant::now(), n) {
                Wait::Go => {}
                Wait::Sleep => {
                    std::thread::sleep(pacing.wake(n).saturating_duration_since(Instant::now()));
                    continue;
                }
                Wait::Spin => spin_until(n),
            }
        }
        let start = Instant::now();
        starts.push(start);
        std::thread::sleep(Duration::from_micros(700));
        next = pacing.presented(start, Instant::now(), true, &mut stats);
    }
    let mut errors: Vec<f64> = starts
        .windows(2)
        .map(|w| ((w[1] - w[0]).as_secs_f64() - 0.004).abs() * 1000.0)
        .collect();
    errors.sort_by(f64::total_cmp);
    // A busy test machine may hold the thread back now and then: the median frame decides.
    let median = errors[errors.len() / 2];
    println!(
        "cap of 250 fps: median spacing error {median:.3} ms, 95th {:.3} ms, worst {:.3} ms",
        errors[errors.len() * 95 / 100],
        errors[errors.len() - 1]
    );
    assert!(median < 0.5, "median spacing error {median:.3} ms");
}

/// A cube moving along x with a camera and its own render scale.
const SCENE: &str = r#"{"format": "marionette.scene", "version": 1,
  "resources": {"RenderScale": {"scale": 1.0, "sharpness": 0.2}}, "entities": [
  {"id": 1, "name": "mover", "components": {"Model": {"asset": "primitive:cube"},
      "Position": {"x": 0, "y": 0, "z": 0}, "Velocity": {"x": 6, "y": 0, "z": 0}}},
  {"id": 2, "name": "camera", "components": {"Camera": {"clear_color": {"r": 0, "g": 0, "b": 0, "a": 1},
      "projection": {"Perspective": {"far": 100.0, "fov_y_degrees": 60.0, "near": 0.1}}},
      "Transform": {"translation": {"x": 0, "y": 2, "z": 10}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1},
      "scale": {"x": 1, "y": 1, "z": 1}}}}
]}"#;

#[test]
fn the_state_hash_is_the_same_with_pacing_on_and_off() {
    let sim = || Sim::from_text(SCENE, None, default_registry(), 1).unwrap();
    let (mut off, mut on) = (sim(), sim());
    let (mut pace_off, mut pace_on) = (Pacer::new(), Pacer::new());
    let mut auto = AutoScale::new(BOUNDS, 10.0, None);
    let mut lowest = 1.0f32;
    for i in 0..240 {
        // Both loops owe the same time; only one paces its frames.
        for (pace, sim) in [(&mut pace_off, &mut off), (&mut pace_on, &mut on)] {
            pace.add(1.0 / 60.0, &sim.world);
            while pace.due(&sim.world) {
                pace.step(sim);
            }
        }
        let plain = pace_off.extract(&off.world);
        let mut paced = pace_on.extract(&on.world);
        // A load that is too heavy for a while, so the scale really moves.
        let factor = auto.frame(if i < 120 { 14.0 } else { 6.0 });
        apply_factor(&mut paced, factor);
        lowest = lowest.min(paced.scale.map_or(1.0, |s| s.scale));
        assert_eq!(plain.scale.map(|s| s.scale), Some(1.0), "the scene's own scale");
        assert_eq!(off.state_hash(), on.state_hash(), "tick {}", on.tick());
    }
    assert!(lowest < 0.8, "the automatic scale was at work: lowest {lowest}");
    assert!(off.tick() >= 239 && off.tick() == on.tick());
    // What a headless run draws comes from `extract`, which knows nothing of the pacing.
    assert_eq!(extract(&on.world).scale.map(|s| s.scale), Some(1.0));
}

/// On a GPU: one renderer draws the same tick while the automatic scale steps down to its
/// lower bound and back up, as the window loop has it do. Every step resizes the internal
/// images; the picture stays close to native, and back at factor 1 it is native again, pixel
/// for pixel.
#[test]
fn stepping_the_scale_keeps_the_picture_on_one_renderer() {
    let gpu = match Gpu::headless() {
        Ok(g) => g,
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            return;
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    };
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let text = std::fs::read_to_string(examples.join("lighting.scene.json")).unwrap();
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    sim.run(60);
    let mut off = Offscreen::new(&gpu, 320, 180, 4, examples);
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    let native = off.read_pixels(&gpu).unwrap();

    let steps = ((1.0 - BOUNDS.min) / SCALE_STEP).round() as i32;
    for i in (0..steps).rev().chain(1..=steps) {
        let factor = if i == steps {
            1.0
        } else {
            BOUNDS.min + i as f32 * SCALE_STEP
        };
        let mut frame = extract(&sim.world);
        apply_factor(&mut frame, factor);
        off.render(&gpu, &frame, None).unwrap();
        let shown = off.read_pixels(&gpu).unwrap();
        if i == steps {
            assert!(shown == native, "back at factor 1 the picture is not native");
        } else {
            let d = diff(&native, &shown, REFERENCE_THRESHOLD);
            assert!(d.mean < 6.0, "factor {factor}: {d:?}");
        }
    }
}
