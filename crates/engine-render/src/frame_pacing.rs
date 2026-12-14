//! Frame pacing of a window (package FRM-8, decision 0421): a frame-rate cap with a steady
//! cadence, an automatic render scale that holds a target frame time, and the late-frame
//! count. All of it is presentation: it reads frame times and changes only the extracted
//! frame's render scale, never the world, so the state hash is the same with it on and off.
//!
//! The three parts are plain state machines over times the caller supplies ([`FrameCap`] in
//! seconds, [`AutoScale`] in milliseconds), so tests drive them with a made-up clock.
//! [`FramePacing`] is the thin part the window loop holds: it turns `Instant`s into those
//! numbers and writes the results into [`FrameStats`].
//!
//! Ownership in C terms: every type here is a small struct of numbers held by value in the
//! window's loop state; nothing is allocated and nothing is shared.

use crate::extract::FrameData;
use crate::frame_stats::FrameStats;
use crate::scale::{MAX_SCALE, MIN_SCALE, ScaleSettings};
use engine_host::time::Instant;
use std::time::Duration;

/// How long before a capped frame's start the loop stops sleeping and spins instead. OS
/// timers wake late by a part of a millisecond; spinning the last stretch starts the frame on
/// time.
pub const SPIN_S: f64 = 0.001;

/// A cap at or above this share of the display's refresh rate is left to the display while
/// presenting with vsync: two clocks that nearly agree would drift past each other and show
/// a refresh twice now and then.
const CAP_BELOW_REFRESH: f64 = 0.95;

/// A frame is late when it is shown more than this many target frame times after the frame
/// before (with vsync: a refresh was shown twice).
pub const LATE_FACTOR: f64 = 1.5;

/// The frame rate the automatic scale holds when the settings name none and neither a cap
/// nor the display gives one.
const DEFAULT_TARGET_FPS: f64 = 60.0;

/// What the loop does before the next frame of a capped run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// Start the frame now.
    Go,
    /// Sleep until [`wake`], then ask again.
    Sleep,
    /// Less than [`SPIN_S`] is left: spin until the frame's start.
    Spin,
}

/// A frame-rate cap: frames start one period apart, on a schedule that does not drift with
/// how long a frame took. After a frame that overran its period the next one starts at once
/// and the schedule restarts there, so a stall is not followed by a burst of catch-up frames.
/// Times are seconds on any clock that only moves forward.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameCap {
    period: f64,
    /// The scheduled start of the next frame.
    next: Option<f64>,
}

impl FrameCap {
    /// A cap of `fps` frames per second; `None` when `fps` is not a positive number.
    pub fn new(fps: f64) -> Option<Self> {
        (fps.is_finite() && fps > 0.0).then_some(Self {
            period: 1.0 / fps,
            next: None,
        })
    }

    /// Seconds between frame starts.
    pub fn period(&self) -> f64 {
        self.period
    }

    /// A frame that started at `start` was shown at `done`: returns the earliest start of
    /// the next frame.
    pub fn frame(&mut self, start: f64, done: f64) -> f64 {
        // A start a little after its slot keeps the schedule; one more than a period after
        // it (the loop was busy elsewhere) starts a new schedule there.
        let slot = match self.next {
            Some(n) if start - n <= self.period => n,
            _ => start,
        };
        // Overran: go now and count the next period from here.
        let next = (slot + self.period).max(done);
        self.next = Some(next);
        next
    }

    /// Forgets the schedule (the window was hidden, or the display changed).
    pub fn reset(&mut self) {
        self.next = None;
    }
}

/// What to do at `now` before a frame that may start at `next` (seconds). With `spin`, the
/// last [`SPIN_S`] is spun so the frame starts on time; without it the loop sleeps all the
/// way (the display paces the frame anyway, as with vsync).
pub fn wait(now: f64, next: f64, spin: bool) -> Wait {
    if now >= next {
        Wait::Go
    } else if spin && next - now <= SPIN_S {
        Wait::Spin
    } else {
        Wait::Sleep
    }
}

/// When a sleep before a frame that may start at `next` ends (seconds): [`SPIN_S`] early
/// with `spin`, at the start without.
pub fn wake(next: f64, spin: bool) -> f64 {
    if spin { next - SPIN_S } else { next }
}

/// The player's choice for the automatic render scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoScaleSettings {
    /// Lowest factor the frame's render scale is multiplied by (0.5 to 1).
    pub min: f32,
    /// Highest factor (1 to 2).
    pub max: f32,
    /// Frame rate to hold; 0 takes the frame cap, else the display's refresh rate, else 60.
    pub target_fps: f64,
}

impl AutoScaleSettings {
    /// Lowest and highest value of `min`.
    pub const MIN_RANGE: (f32, f32) = (0.5, 1.0);
    /// Lowest and highest value of `max`.
    pub const MAX_RANGE: (f32, f32) = (1.0, 2.0);

    /// The bounds inside their ranges, on whole steps.
    fn bounds(&self) -> (f32, f32) {
        let fit = |x: f32, (lo, hi): (f32, f32)| if x.is_finite() { x.clamp(lo, hi) } else { lo };
        (
            on_step(fit(self.min, Self::MIN_RANGE)),
            on_step(fit(self.max, Self::MAX_RANGE)),
        )
    }
}

/// The automatic scale changes by this much at a time.
pub const SCALE_STEP: f32 = 0.05;
/// Frames judged together.
const WINDOW: u32 = 6;
/// This many frames above the target in one window lower the scale.
const OVER_FRAMES: u32 = 2;
/// Frames left out after a change: frames drawn at the old scale are still on their way to
/// the screen, and the renderer makes new images for the new size.
const SETTLE: u32 = 2;
/// Windows without a frame above the target before a higher scale is tried.
const QUIET_WINDOWS: u32 = 4;
/// Windows a higher scale is on trial: a lowering during them means the try failed.
const TRIAL_WINDOWS: u32 = 16;
/// A failed try doubles the wait before the next, up to this many times [`QUIET_WINDOWS`].
const MAX_BACKOFF: u32 = 16;
/// Frames over the target are also counted over about this many windows, each window
/// weighing a sixteenth less than the one after it; a count of [`MISS_LIMIT`] (three frames
/// in a hundred) lowers the scale. This catches a scale that only just fails: a late frame
/// now and then, never two in one window.
const MISS_WINDOWS: f32 = 16.0;
const MISS_LIMIT: f32 = 3.0;
/// A continuous frame time is above the target past this factor (timer noise).
const OVER_TOLERANCE: f64 = 1.03;
/// The frame time fell to this share of what it was when a try failed: the load changed, so
/// the next try does not wait.
const LOAD_FELL: f64 = 0.9;

/// The nearest whole step.
fn on_step(x: f32) -> f32 {
    (x / SCALE_STEP).round() * SCALE_STEP
}

/// Holds a target frame time by moving a render scale factor between two bounds, one small
/// step at a time (decision 0421).
///
/// It sees only frame times, and with vsync those come in whole refreshes: a frame is on
/// time or a refresh late, and how much room is left cannot be seen. So it works by trying:
/// two frames above the target in a window of six (or a window whose mean is above it, or
/// about three late frames in a hundred) lower the scale by a step at once; after four
/// windows without a late frame it tries a step up, and when
/// that try fails (the scale has to come down again within 16 windows) it waits twice as
/// long before the next, up to 16 times. A try that held, a frame time that fell by a tenth
/// since the failed try, or a load that rose ends the wait. The scale so settles on the
/// highest step that holds the target, or one step above it while trying.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoScale {
    min: f32,
    max: f32,
    target_ms: f64,
    /// A frame above this is over the target, and so is a window whose mean (its longest
    /// frame left out) is above `mean_ms`.
    over_ms: f64,
    mean_ms: f64,
    factor: f32,
    /// Frames of the current window, how many were over, their summed time and the longest.
    frames: u32,
    over: u32,
    sum_ms: f64,
    longest_ms: f64,
    /// Frames over the target lately (see [`MISS_WINDOWS`]).
    misses: f32,
    /// Frames still left out after the last change.
    settle: u32,
    /// Windows in a row without a frame over the target.
    quiet: u32,
    /// Windows since the last step up; below [`TRIAL_WINDOWS`] it is still on trial.
    since_up: u32,
    /// Times [`QUIET_WINDOWS`] to wait before the next try.
    backoff: u32,
    /// Mean frame time of the quiet window before the last step up, and of the one before
    /// the last try that failed.
    tried_ms: f64,
    failed_ms: f64,
    /// Changes so far and the lowest factor used.
    steps: u32,
    lowest: f32,
}

impl AutoScale {
    /// A controller that starts at the highest factor. `target_ms` is the frame time to
    /// hold; `quantum_ms` is the display's refresh time when frame times come in whole
    /// refreshes (vsync), which widens what counts as on time to half a refresh.
    pub fn new(settings: AutoScaleSettings, target_ms: f64, quantum_ms: Option<f64>) -> Self {
        let (min, max) = settings.bounds();
        let target_ms = if target_ms.is_finite() && target_ms > 0.0 {
            target_ms
        } else {
            1000.0 / DEFAULT_TARGET_FPS
        };
        // Whole refreshes: on time, or half a refresh and more late. A continuous time: one
        // frame may be off by timer noise, the mean of a window may not.
        let (over_ms, mean_ms) = match quantum_ms {
            Some(q) if q.is_finite() && q > 0.0 => (target_ms + q / 2.0, target_ms + q / 2.0),
            _ => (target_ms * OVER_TOLERANCE, target_ms),
        };
        Self {
            min,
            max,
            target_ms,
            over_ms,
            mean_ms,
            factor: max,
            frames: 0,
            over: 0,
            sum_ms: 0.0,
            longest_ms: 0.0,
            misses: 0.0,
            settle: 0,
            quiet: 0,
            since_up: TRIAL_WINDOWS,
            backoff: 1,
            tried_ms: 0.0,
            failed_ms: 0.0,
            steps: 0,
            lowest: max,
        }
    }

    /// The factor to multiply the frame's render scale by.
    pub fn factor(&self) -> f32 {
        self.factor
    }

    /// The frame time held, in milliseconds.
    pub fn target_ms(&self) -> f64 {
        self.target_ms
    }

    /// The bounds in use (the settings, inside their ranges and on whole steps).
    pub fn bounds(&self) -> (f32, f32) {
        (self.min, self.max)
    }

    /// Changes of the factor so far.
    pub fn steps(&self) -> u32 {
        self.steps
    }

    /// The lowest factor used so far.
    pub fn lowest(&self) -> f32 {
        self.lowest
    }

    /// Takes the time one frame needed and returns the factor for the next frames.
    pub fn frame(&mut self, ms: f64) -> f32 {
        if self.settle > 0 {
            self.settle -= 1;
            return self.factor;
        }
        self.frames += 1;
        self.sum_ms += ms;
        self.longest_ms = self.longest_ms.max(ms);
        if ms > self.over_ms {
            self.over += 1;
        }
        if self.over >= OVER_FRAMES {
            self.lower(false);
        } else if self.frames >= WINDOW {
            self.window_done();
        }
        self.factor
    }

    /// Too many frames over the target: one step down. It was a failed try when the last
    /// step up is still on trial, or when the scale `barely` failed (the load did not jump).
    fn lower(&mut self, barely: bool) {
        if barely || self.since_up < TRIAL_WINDOWS {
            self.backoff = (self.backoff * 2).min(MAX_BACKOFF);
            self.failed_ms = self.tried_ms;
        } else {
            // The load rose: what the last tries found no longer holds.
            self.backoff = 1;
        }
        self.since_up = TRIAL_WINDOWS;
        self.quiet = 0;
        self.misses = 0.0;
        self.set(self.factor - SCALE_STEP);
        self.restart();
    }

    /// A window ended without enough frames over the target to lower the scale.
    fn window_done(&mut self) {
        // Without the longest frame: one stall (a load, a compile) is not a heavy window.
        let mean = (self.sum_ms - self.longest_ms) / f64::from(self.frames.max(2) - 1);
        if mean > self.mean_ms {
            return self.lower(false);
        }
        self.misses = self.misses * (1.0 - 1.0 / MISS_WINDOWS) + self.over as f32;
        if self.misses >= MISS_LIMIT {
            return self.lower(true);
        }
        let quiet = self.over == 0;
        self.restart();
        if self.since_up < TRIAL_WINDOWS {
            self.since_up += 1;
            if self.since_up == TRIAL_WINDOWS {
                // The higher scale held.
                self.backoff = 1;
            }
        }
        if !quiet {
            self.quiet = 0;
            return;
        }
        self.quiet += 1;
        if self.backoff > 1 && mean < self.failed_ms * LOAD_FELL {
            self.backoff = 1;
        }
        if self.factor < self.max && self.quiet >= QUIET_WINDOWS * self.backoff {
            self.quiet = 0;
            self.since_up = 0;
            self.tried_ms = mean;
            self.set(self.factor + SCALE_STEP);
        }
    }

    fn restart(&mut self) {
        self.frames = 0;
        self.over = 0;
        self.sum_ms = 0.0;
        self.longest_ms = 0.0;
    }

    fn set(&mut self, factor: f32) {
        let factor = on_step(factor).clamp(self.min, self.max);
        if factor != self.factor {
            self.factor = factor;
            self.steps += 1;
            self.lowest = self.lowest.min(factor);
            self.settle = SETTLE;
        }
    }
}

/// The automatic scale of a run, for [`FrameStats`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoScaleStats {
    pub min: f32,
    pub max: f32,
    pub target_ms: f64,
    /// The factor of the last frame.
    pub scale: f32,
    /// The lowest factor used.
    pub lowest: f32,
    /// How often the factor changed.
    pub steps: u32,
}

/// Multiplies the render scale of `frame` by `factor`, as a player's own render scale does.
/// A factor of 1 leaves the frame as it is, so a run at full scale draws exactly as without
/// the automatic scale.
pub fn apply_factor(frame: &mut FrameData, factor: f32) {
    if factor == 1.0 {
        return;
    }
    let base = frame.scale.unwrap_or(ScaleSettings {
        scale: 1.0,
        sharpness: 0.0,
        foveation: 0.0,
    });
    frame.scale = Some(ScaleSettings {
        scale: (base.scale * factor).clamp(MIN_SCALE, MAX_SCALE),
        ..base
    });
}

/// The pacing state of one window: the cap, the automatic scale and the late-frame count.
pub struct FramePacing {
    /// Times are measured from here.
    origin: Instant,
    fps_cap: Option<f64>,
    settings: Option<AutoScaleSettings>,
    cap: Option<FrameCap>,
    /// Spin the last stretch before a capped frame (not with vsync: the display paces it).
    spin: bool,
    auto: Option<AutoScale>,
    /// The frame time late frames are judged against, in seconds.
    target_s: Option<f64>,
    last_shown: Option<f64>,
}

impl FramePacing {
    /// Pacing for a window with this cap (frames per second) and automatic scale. Nothing
    /// is paced until [`FramePacing::display`] says how frames reach the screen.
    pub fn new(fps_cap: Option<f64>, auto_scale: Option<AutoScaleSettings>) -> Self {
        Self {
            origin: Instant::now(),
            fps_cap: fps_cap.filter(|c| c.is_finite() && *c > 0.0),
            settings: auto_scale,
            cap: None,
            spin: false,
            auto: None,
            target_s: None,
            last_shown: None,
        }
    }

    /// The surface was configured (at start, and again after a lost device): whether frames
    /// wait for the display, and its refresh rate if the OS reports one.
    pub fn display(&mut self, vsync: bool, refresh_hz: Option<f64>) {
        let refresh_hz = refresh_hz.filter(|hz| hz.is_finite() && *hz > 0.0);
        // With vsync the display already spaces frames: a cap only matters below its rate.
        let cap = self
            .fps_cap
            .filter(|c| !vsync || refresh_hz.is_none_or(|hz| *c < hz * CAP_BELOW_REFRESH));
        self.cap = cap.and_then(FrameCap::new);
        self.spin = !vsync;
        let paced_fps = match (cap, refresh_hz) {
            (Some(c), _) => Some(c),
            (None, Some(hz)) if vsync => Some(hz),
            _ => None,
        };
        self.target_s = paced_fps.map(|fps| 1.0 / fps);
        let old = self.auto.map(|a| a.factor());
        self.auto = self.settings.map(|s| {
            let fps = if s.target_fps.is_finite() && s.target_fps > 0.0 {
                s.target_fps
            } else {
                paced_fps.or(refresh_hz).unwrap_or(DEFAULT_TARGET_FPS)
            };
            let quantum_ms = refresh_hz.filter(|_| vsync).map(|hz| 1000.0 / hz);
            // With vsync a frame takes whole refreshes: hold the nearest count of them.
            let target_ms = match quantum_ms {
                Some(q) => ((1000.0 / fps / q).round().max(1.0)) * q,
                None => 1000.0 / fps,
            };
            let mut auto = AutoScale::new(s, target_ms, quantum_ms);
            if let Some(f) = old {
                auto.factor = f.clamp(auto.min, auto.max);
                auto.lowest = auto.factor;
            }
            auto
        });
        self.last_shown = None;
    }

    /// Lays the automatic scale over an extracted frame.
    pub fn apply(&self, frame: &mut FrameData) {
        if let Some(a) = &self.auto {
            apply_factor(frame, a.factor());
        }
    }

    /// A frame that started at `start` was presented at `done`. `counted` is false for the
    /// warm-up frames, which are neither judged late nor fed to the automatic scale. Returns
    /// the earliest start of the next frame when a cap is on.
    pub fn presented(
        &mut self,
        start: Instant,
        done: Instant,
        counted: bool,
        stats: &mut FrameStats,
    ) -> Option<Instant> {
        let (s, d) = (self.seconds(start), self.seconds(done));
        if counted {
            if let (Some(target), Some(last)) = (self.target_s, self.last_shown)
                && d - last > target * LATE_FACTOR
            {
                stats.late_frames += 1;
            }
            if let Some(a) = self.auto.as_mut() {
                a.frame((d - s) * 1000.0);
            }
        }
        self.last_shown = Some(d);
        stats.late_target_ms = self.target_s.map(|t| t * 1000.0);
        stats.auto_scale = self.auto.map(|a| AutoScaleStats {
            min: a.min,
            max: a.max,
            target_ms: a.target_ms,
            scale: a.factor,
            lowest: a.lowest,
            steps: a.steps,
        });
        let next = self.cap.as_mut().map(|c| c.frame(s, d))?;
        Some(self.origin + Duration::from_secs_f64(next.max(0.0)))
    }

    /// No frames were drawn for a while (the window was hidden): the gap is not a late frame
    /// and the cap's schedule starts again.
    pub fn pause(&mut self) {
        self.last_shown = None;
        if let Some(c) = self.cap.as_mut() {
            c.reset();
        }
    }

    /// What to do at `now` before a frame that may start at `next`.
    pub fn wait(&self, now: Instant, next: Instant) -> Wait {
        wait(self.seconds(now), self.seconds(next), self.spin)
    }

    /// When a sleep before a frame that may start at `next` ends.
    pub fn wake(&self, next: Instant) -> Instant {
        self.origin + Duration::from_secs_f64(wake(self.seconds(next), self.spin).max(0.0))
    }

    fn seconds(&self, t: Instant) -> f64 {
        t.saturating_duration_since(self.origin).as_secs_f64()
    }
}

/// Spins until `next` (at most a few milliseconds: a longer wait is slept, not spun).
pub fn spin_until(next: Instant) {
    let limit = Instant::now() + Duration::from_secs_f64(SPIN_S * 4.0);
    while Instant::now() < next.min(limit) {
        std::hint::spin_loop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cap_keeps_its_schedule_and_restarts_it_after_a_stall() {
        let mut cap = FrameCap::new(100.0).unwrap();
        assert_eq!(FrameCap::new(0.0), None);
        assert_eq!(FrameCap::new(f64::NAN), None);
        // Frames that take 2 ms start 10 ms apart whatever they take.
        let n1 = cap.frame(0.0, 0.002);
        assert!((n1 - 0.010).abs() < 1e-12);
        let n2 = cap.frame(n1 + 0.0003, n1 + 0.004);
        assert!(
            (n2 - 0.020).abs() < 1e-12,
            "a late start does not move the schedule"
        );
        // A 50 ms frame: the next starts at once, and the one after a period later.
        let n3 = cap.frame(n2, n2 + 0.050);
        assert!((n3 - (n2 + 0.050)).abs() < 1e-12);
        let n4 = cap.frame(n3, n3 + 0.002);
        assert!((n4 - (n3 + 0.010)).abs() < 1e-12, "no burst of catch-up frames");
        // Started long after the schedule (the loop was busy elsewhere): no catch-up either.
        let n5 = cap.frame(n4 + 0.100, n4 + 0.102);
        assert!((n5 - (n4 + 0.110)).abs() < 1e-12);
    }

    #[test]
    fn waits_sleep_first_and_spin_the_last_millisecond() {
        assert_eq!(wait(1.0, 0.9, true), Wait::Go);
        assert_eq!(wait(1.0, 1.0, true), Wait::Go);
        assert_eq!(wait(1.0, 1.010, true), Wait::Sleep);
        assert_eq!(wake(1.010, true), 1.010 - SPIN_S);
        assert_eq!(wait(1.0095, 1.010, true), Wait::Spin);
        assert_eq!(wait(1.0, 1.010, false), Wait::Sleep);
        assert_eq!(wait(1.0095, 1.010, false), Wait::Sleep);
        assert_eq!(wake(1.010, false), 1.010);
    }

    #[test]
    fn bounds_stay_in_range_and_on_steps() {
        let s = AutoScaleSettings {
            min: 0.2,
            max: 9.0,
            target_fps: 0.0,
        };
        let a = AutoScale::new(s, 16.0, None);
        assert_eq!(a.bounds(), (0.5, 2.0));
        assert_eq!(a.factor(), 2.0, "starts at the highest factor");
        let s = AutoScaleSettings {
            min: 0.62,
            max: f32::NAN,
            target_fps: 0.0,
        };
        let a = AutoScale::new(s, f64::NAN, None);
        assert!((a.bounds().0 - 0.6).abs() < 1e-6 && a.bounds().1 == 1.0);
        assert!((a.target_ms() - 1000.0 / 60.0).abs() < 1e-9);
    }

    #[test]
    fn one_slow_frame_changes_nothing_and_two_lower_the_scale_by_one_step() {
        let s = AutoScaleSettings {
            min: 0.5,
            max: 1.0,
            target_fps: 0.0,
        };
        let mut a = AutoScale::new(s, 10.0, None);
        for ms in [9.0, 40.0, 9.0, 9.0, 9.0, 9.0] {
            assert_eq!(a.frame(ms), 1.0);
        }
        a.frame(11.0);
        assert_eq!(a.frame(11.0), 0.95, "two frames over the target in one window");
        assert_eq!((a.steps(), a.lowest()), (1, 0.95));
    }

    #[test]
    fn a_factor_of_one_leaves_the_frame_alone() {
        let mut f = FrameData::default();
        apply_factor(&mut f, 1.0);
        assert!(f.scale.is_none());
        apply_factor(&mut f, 0.8);
        assert_eq!(f.scale.map(|s| (s.scale, s.sharpness)), Some((0.8, 0.0)));
        // On top of a scene's own scale, and never outside the renderer's range.
        apply_factor(&mut f, 0.5);
        assert_eq!(f.scale.map(|s| s.scale), Some(MIN_SCALE));
    }

    #[test]
    fn the_display_decides_what_the_cap_and_the_target_are() {
        let auto = AutoScaleSettings {
            min: 0.5,
            max: 1.0,
            target_fps: 0.0,
        };
        let mut stats = FrameStats::default();
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);

        // Vsync at 60 Hz with a cap of 60: the display paces, the target is one refresh.
        let mut p = FramePacing::new(Some(60.0), Some(auto));
        p.display(true, Some(60.0));
        assert_eq!(p.presented(ms(100), ms(110), true, &mut stats), None);
        assert!((stats.late_target_ms.unwrap() - 1000.0 / 60.0).abs() < 1e-9);
        assert!((stats.auto_scale.unwrap().target_ms - 1000.0 / 60.0).abs() < 1e-9);

        // Vsync at 60 Hz with a cap of 30: the cap spaces frames and is the target.
        let mut p = FramePacing::new(Some(30.0), Some(auto));
        p.display(true, Some(60.0));
        let next = p.presented(ms(100), ms(110), true, &mut stats).unwrap();
        assert!(next > ms(130) && next < ms(136), "{:?}", next - t0);
        assert!((stats.auto_scale.unwrap().target_ms - 2000.0 / 60.0).abs() < 1e-9);
        assert_eq!(p.wait(ms(111), next), Wait::Sleep);
        assert!(
            p.wake(next) >= next - Duration::from_nanos(1),
            "no spinning with vsync"
        );

        // Immediate, no cap, no refresh rate: nothing to be late against, target 60.
        let mut p = FramePacing::new(None, Some(auto));
        p.display(false, None);
        assert_eq!(p.presented(ms(100), ms(110), true, &mut stats), None);
        assert_eq!(stats.late_target_ms, None);
        assert!((stats.auto_scale.unwrap().target_ms - 1000.0 / 60.0).abs() < 1e-9);

        // No automatic scale asked for: none reported, frames untouched.
        let mut p = FramePacing::new(Some(120.0), None);
        p.display(false, Some(60.0));
        let next = p.presented(ms(100), ms(101), true, &mut stats).unwrap();
        assert_eq!(stats.auto_scale, None);
        assert_eq!(p.wait(ms(102), next), Wait::Sleep);
        assert!(p.wake(next) < next);
        let mut f = FrameData::default();
        p.apply(&mut f);
        assert!(f.scale.is_none());
    }

    #[test]
    fn late_frames_are_counted_after_warm_up_and_not_across_a_pause() {
        let mut stats = FrameStats::default();
        let mut p = FramePacing::new(None, None);
        p.display(true, Some(100.0)); // 10 ms a frame
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        p.presented(ms(0), ms(10), false, &mut stats);
        p.presented(ms(10), ms(40), false, &mut stats);
        assert_eq!(stats.late_frames, 0, "warm-up frames are not judged");
        p.presented(ms(40), ms(50), true, &mut stats);
        p.presented(ms(50), ms(64), true, &mut stats);
        assert_eq!(stats.late_frames, 0, "14 ms is within one and a half frames");
        p.presented(ms(64), ms(80), true, &mut stats);
        assert_eq!(stats.late_frames, 1);
        p.pause();
        p.presented(ms(5000), ms(5010), true, &mut stats);
        assert_eq!(stats.late_frames, 1, "the hidden time is not a late frame");
    }
}
