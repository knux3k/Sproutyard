//! The gain, filter and limiter stage on every voice's and every bus's track (decisions 0495,
//! 0496).
//!
//! kira's own volume takes decibels and turns them back into a gain with the platform's
//! `powf`, and its filter uses the platform's `tan`. Those differ in the last bit between
//! operating systems, so a mixdown would not hash the same on Linux and Windows. This stage
//! keeps the gain linear and computes filter coefficients with `libm`, so the player's own
//! sound path is pure `+ - * /` and `libm`: the same bytes everywhere. kira then only sees
//! 0 dB volumes, which it special-cases to exactly 1.
//!
//! The game side and the audio thread share `f32` targets through atomics (one store, one
//! load each, no lock, no allocation). The effect glides toward a new target over
//! [`GLIDE_SECONDS`] so per-frame changes do not crackle.

use kira::Frame;
use kira::effect::{Effect, EffectBuilder};
use kira::info::Info;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Parameter changes glide over this long.
pub(crate) const GLIDE_SECONDS: f32 = 0.03;
/// Cutoff meaning "no low-pass".
const OPEN: f32 = crate::OPEN_HZ;
/// The limiter keeps every sample at or below this (about -0.2 dBFS).
pub(crate) const LIMIT: f32 = 0.98;
/// Seconds for the limiter to let go after a peak.
const LIMIT_RELEASE: f32 = 0.1;

/// Targets written by the player, read by the audio thread at the start of each buffer.
struct Targets {
    gain: AtomicU32,
    lowpass: AtomicU32,
    highpass: AtomicU32,
    /// Seconds a change glides over (a fade-out sets a longer one).
    glide: AtomicU32,
}

/// The player's side of one stage. Cheap to keep: one `Arc` to three atomics.
pub(crate) struct FxHandle(Arc<Targets>);

impl FxHandle {
    pub(crate) fn set_gain(&self, gain: f32) {
        self.0.gain.store(gain.max(0.0).to_bits(), Relaxed);
    }
    pub(crate) fn set_cutoff(&self, hz: f32) {
        self.0.lowpass.store(hz.to_bits(), Relaxed);
    }
    pub(crate) fn set_highpass(&self, hz: f32) {
        self.0.highpass.store(hz.to_bits(), Relaxed);
    }
    /// Seconds the next changes glide over (default [`GLIDE_SECONDS`]).
    pub(crate) fn set_glide(&self, seconds: f32) {
        self.0.glide.store(seconds.max(GLIDE_SECONDS).to_bits(), Relaxed);
    }
}

/// Builds a stage starting at `gain`.
pub(crate) struct FxBuilder {
    pub gain: f32,
    /// Low-pass from this many hertz. `None`: no low-pass work at all.
    pub cutoff: Option<f32>,
    /// High-pass from this many hertz (a bus). `None`: no high-pass work at all.
    pub highpass: Option<f32>,
    /// A peak limiter after the gain (the `master` bus).
    pub limiter: bool,
    /// Skip a filter while it is open (a bus: an open bus passes sound through untouched).
    pub bypass_open: bool,
}

impl FxBuilder {
    /// A voice's or stem's stage: gain, and a low-pass when `cutoff` is given.
    pub(crate) fn voice(gain: f32, cutoff: Option<f32>) -> Self {
        Self {
            gain,
            cutoff,
            highpass: None,
            limiter: false,
            bypass_open: false,
        }
    }

    /// A bus's stage: both filters (skipped while open) and, on `master`, the limiter.
    pub(crate) fn bus(bus: &crate::mixer::Bus, master: bool) -> Self {
        Self {
            gain: if bus.mute { 0.0 } else { bus.volume },
            cutoff: Some(bus.lowpass_hz),
            highpass: Some(bus.highpass_hz),
            limiter: master,
            bypass_open: true,
        }
    }
}

impl EffectBuilder for FxBuilder {
    type Handle = FxHandle;

    // kira's API takes effects as `Box<dyn Effect>` (its mixer holds many kinds per track);
    // this is the one heap object per track, made off the audio thread.
    fn build(self) -> (Box<dyn Effect>, FxHandle) {
        let (fx, handle) = self.build_fx();
        (Box::new(fx), handle)
    }
}

impl FxBuilder {
    fn build_fx(self) -> (Fx, FxHandle) {
        let gain = self.gain.max(0.0);
        let lp = self.cutoff.unwrap_or(OPEN);
        let hp = self.highpass.unwrap_or(0.0);
        let targets = Arc::new(Targets {
            gain: AtomicU32::new(gain.to_bits()),
            lowpass: AtomicU32::new(lp.to_bits()),
            highpass: AtomicU32::new(hp.to_bits()),
            glide: AtomicU32::new(GLIDE_SECONDS.to_bits()),
        });
        let fx = Fx {
            // Shared: the handle writes, the effect reads.
            targets: Arc::clone(&targets),
            gain: Ramp::at(gain),
            lowpass: self.cutoff.map(Svf::new),
            highpass: self.highpass.map(Svf::new),
            limiter: self.limiter.then_some(Limiter {
                env: 0.0,
                release: 0.0,
            }),
            bypass_open: self.bypass_open,
            rate: 0,
            glide_frames: 1.0,
        };
        (fx, FxHandle(targets))
    }
}

/// A value moving linearly to a target in a fixed number of frames.
#[derive(Clone, Copy)]
pub(crate) struct Ramp {
    now: f32,
    to: f32,
    step: f32,
}

impl Ramp {
    pub(crate) fn at(v: f32) -> Self {
        Self {
            now: v,
            to: v,
            step: 0.0,
        }
    }
    pub(crate) fn retarget(&mut self, to: f32, frames: f32) {
        if to != self.to {
            self.to = to;
            self.step = (to - self.now) / frames.max(1.0);
        }
    }
    pub(crate) fn next(&mut self) -> f32 {
        if self.now != self.to {
            let n = self.now + self.step;
            // Land exactly on the target instead of overshooting it.
            self.now = if (self.step > 0.0 && n >= self.to) || (self.step < 0.0 && n <= self.to) {
                self.to
            } else {
                n
            };
        }
        self.now
    }
}

/// Two-pole state-variable filter, no resonance (k = 2), as kira's own filter, with the
/// coefficient `tan(pi * cutoff / rate)` from `libm` and glided directly (one `tan` per
/// change, not per frame).
struct Svf {
    cutoff: f32,
    g: Ramp,
    ic1: [f32; 2],
    ic2: [f32; 2],
}

impl Svf {
    fn new(cutoff: f32) -> Self {
        Self {
            cutoff,
            g: Ramp::at(0.0),
            ic1: [0.0; 2],
            ic2: [0.0; 2],
        }
    }
    fn set_rate(&mut self, rate: u32) {
        self.g = Ramp::at(coefficient(self.cutoff, rate));
    }
    fn retarget(&mut self, cutoff: f32, rate: u32, frames: f32) {
        if cutoff != self.cutoff {
            self.cutoff = cutoff;
            self.g.retarget(coefficient(cutoff, rate), frames);
        }
    }
    /// Open and not gliding: a bus skips it (and forgets its state, so reopening is clean).
    fn idle(&mut self, high: bool) -> bool {
        let open = if high {
            self.cutoff <= 0.0
        } else {
            self.cutoff >= OPEN
        };
        let idle = open && self.g.now == self.g.to;
        if idle {
            self.ic1 = [0.0; 2];
            self.ic2 = [0.0; 2];
        }
        idle
    }

    /// Filters one frame in place; `high` keeps the high-pass output instead of the low-pass.
    fn run(&mut self, x: &mut [f32; 2], high: bool) {
        let g = self.g.next();
        let a1 = 1.0 / (1.0 + g * (g + 2.0));
        let a2 = g * a1;
        let a3 = g * a2;
        for ((v, ic1), ic2) in x.iter_mut().zip(self.ic1.iter_mut()).zip(self.ic2.iter_mut()) {
            let v3 = *v - *ic2;
            let v1 = *ic1 * a1 + v3 * a2;
            let v2 = *ic2 + *ic1 * a2 + v3 * a3;
            *ic1 = v1 * 2.0 - *ic1;
            *ic2 = v2 * 2.0 - *ic2;
            *v = if high { *v - v1 * 2.0 - v2 } else { v2 };
        }
    }
}

/// Peak limiter with instant attack: the envelope is at least every sample's peak, and the
/// gain is `LIMIT / envelope` above the limit, so no sample leaves above `LIMIT`. The
/// envelope falls back over [`LIMIT_RELEASE`].
struct Limiter {
    env: f32,
    /// Per-frame envelope multiplier.
    release: f32,
}

impl Limiter {
    fn run(&mut self, x: &mut [f32; 2]) {
        let peak = x[0].abs().max(x[1].abs());
        self.env = peak.max(self.env * self.release);
        if self.env > LIMIT {
            let g = LIMIT / self.env;
            x[0] *= g;
            x[1] *= g;
        }
    }
}

struct Fx {
    targets: Arc<Targets>,
    gain: Ramp,
    lowpass: Option<Svf>,
    highpass: Option<Svf>,
    limiter: Option<Limiter>,
    bypass_open: bool,
    rate: u32,
    glide_frames: f32,
}

/// The state-variable coefficient for `hz` at `rate` (`libm`, so the same bits on every
/// platform).
fn coefficient(hz: f32, rate: u32) -> f32 {
    let r = (f64::from(hz) / f64::from(rate.max(1))).clamp(0.0001, 0.5);
    libm::tan(std::f64::consts::PI * r) as f32
}

impl Effect for Fx {
    fn init(&mut self, sample_rate: u32, _internal_buffer_size: usize) {
        self.on_change_sample_rate(sample_rate);
    }

    fn on_change_sample_rate(&mut self, sample_rate: u32) {
        self.rate = sample_rate;
        self.glide_frames = GLIDE_SECONDS * sample_rate as f32;
        for f in [self.lowpass.as_mut(), self.highpass.as_mut()]
            .into_iter()
            .flatten()
        {
            f.set_rate(sample_rate);
        }
        if let Some(l) = self.limiter.as_mut() {
            l.release = libm::expf(-1.0 / (LIMIT_RELEASE * sample_rate.max(1) as f32));
        }
    }

    fn on_start_processing(&mut self) {
        self.glide_frames = f32::from_bits(self.targets.glide.load(Relaxed)) * self.rate as f32;
        let gain = f32::from_bits(self.targets.gain.load(Relaxed));
        self.gain.retarget(gain, self.glide_frames);
        if let Some(f) = self.lowpass.as_mut() {
            let hz = f32::from_bits(self.targets.lowpass.load(Relaxed));
            f.retarget(hz, self.rate, self.glide_frames);
        }
        if let Some(f) = self.highpass.as_mut() {
            let hz = f32::from_bits(self.targets.highpass.load(Relaxed));
            f.retarget(hz, self.rate, self.glide_frames);
        }
    }

    fn process(&mut self, input: &mut [Frame], _dt: f64, _info: &Info) {
        for frame in input.iter_mut() {
            let x = self.frame([frame.left, frame.right]);
            frame.left = x[0];
            frame.right = x[1];
        }
    }
}

impl Fx {
    /// One frame through the stage: filters, gain, limiter.
    fn frame(&mut self, mut x: [f32; 2]) -> [f32; 2] {
        // A NaN or infinite sample (a damaged float WAV, a game generator) is silence here:
        // kept, it would stay in the filters' state and past the limiter until a restart.
        for v in &mut x {
            if !v.is_finite() {
                *v = 0.0;
            }
        }
        let gain = self.gain.next();
        if let Some(f) = self.lowpass.as_mut()
            && !(self.bypass_open && f.idle(false))
        {
            f.run(&mut x, false);
        }
        if let Some(f) = self.highpass.as_mut()
            && !(self.bypass_open && f.idle(true))
        {
            f.run(&mut x, true);
        }
        x[0] *= gain;
        x[1] *= gain;
        if let Some(l) = self.limiter.as_mut() {
            l.run(&mut x);
        }
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ramps_land_on_the_target() {
        let mut r = Ramp::at(0.0);
        r.retarget(1.0, 4.0);
        let v: Vec<f32> = (0..6).map(|_| r.next()).collect();
        assert_eq!(v, vec![0.25, 0.5, 0.75, 1.0, 1.0, 1.0]);
        r.retarget(0.0, 3.0);
        assert_eq!(r.next(), 1.0 - 1.0 / 3.0);
    }

    #[test]
    fn the_coefficient_matches_the_formula() {
        let g = coefficient(1000.0, 48_000);
        assert!((g - (std::f32::consts::PI / 48.0).tan()).abs() < 1e-6);
    }

    #[test]
    fn the_limiter_never_lets_a_sample_past_the_limit() {
        let mut l = Limiter {
            env: 0.0,
            release: 0.999,
        };
        for i in 0..1000 {
            let v = (i as f32 * 0.37).sin() * 25.0;
            let mut x = [v, -v];
            l.run(&mut x);
            assert!(x[0].abs() <= LIMIT + 1e-6 && x[1].abs() <= LIMIT + 1e-6);
        }
    }

    /// One NaN sample (a damaged float WAV, a game generator) is dropped at the stage: the
    /// filters keep no NaN, so the bus plays on, and nothing past the limiter is NaN.
    #[test]
    fn a_nan_sample_leaves_the_filters_clean() {
        let bus = crate::mixer::Bus {
            lowpass_hz: 2000.0,
            highpass_hz: 50.0,
            ..crate::mixer::Bus::new("music", "master")
        };
        let (mut fx, _) = FxBuilder::bus(&bus, true).build_fx();
        fx.on_change_sample_rate(48_000);
        for v in [0.5, f32::NAN, f32::INFINITY, 0.5, 0.25] {
            let x = fx.frame([v, -v]);
            assert!(x.iter().all(|s| s.is_finite()), "{v}: {x:?}");
        }
    }

    #[test]
    fn the_high_pass_removes_a_constant() {
        let mut f = Svf::new(200.0);
        f.set_rate(48_000);
        let mut x = [0.0; 2];
        for _ in 0..48_000 {
            x = [0.5, 0.5];
            f.run(&mut x, true);
        }
        assert!(x[0].abs() < 1e-3, "{x:?}");
    }
}
