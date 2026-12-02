//! The gain and low-pass stage on every voice's track (decision 0495).
//!
//! kira's own volume takes decibels and turns them back into a gain with the platform's
//! `powf`, and its filter uses the platform's `tan`. Those differ in the last bit between
//! operating systems, so a mixdown would not hash the same on Linux and Windows. This stage
//! keeps the gain linear and computes the filter coefficient with `libm`, so the player's
//! own sound path is pure `+ - * /` and `libm`: the same bytes everywhere. kira then only
//! sees 0 dB volumes, which it special-cases to exactly 1.
//!
//! The game side and the audio thread share two `f32` targets through atomics (one store, one
//! load each, no lock, no allocation). The effect glides toward a new target over
//! [`GLIDE_SECONDS`] so per-frame changes do not crackle.

use kira::Frame;
use kira::effect::{Effect, EffectBuilder};
use kira::info::Info;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Parameter changes glide over this long.
pub(crate) const GLIDE_SECONDS: f32 = 0.03;
/// Cutoff meaning "no low-pass"; the filter is skipped at or above it.
const OPEN: f32 = crate::OPEN_HZ;

/// Targets written by the player, read by the audio thread at the start of each buffer.
struct Targets {
    gain: AtomicU32,
    cutoff: AtomicU32,
}

/// The player's side of one stage. Cheap to keep: one `Arc` to two atomics.
pub(crate) struct FxHandle(Arc<Targets>);

impl FxHandle {
    pub(crate) fn set_gain(&self, gain: f32) {
        self.0.gain.store(gain.max(0.0).to_bits(), Relaxed);
    }
    pub(crate) fn set_cutoff(&self, hz: f32) {
        self.0.cutoff.store(hz.to_bits(), Relaxed);
    }
}

/// Builds a stage starting at `gain` (and at `cutoff` hertz when it filters).
pub(crate) struct FxBuilder {
    pub gain: f32,
    /// `None`: never filters (no per-frame filter work).
    pub cutoff: Option<f32>,
}

impl EffectBuilder for FxBuilder {
    type Handle = FxHandle;

    // kira's API takes effects as `Box<dyn Effect>` (its mixer holds many kinds per track);
    // this is the one heap object per voice, made off the audio thread.
    fn build(self) -> (Box<dyn Effect>, FxHandle) {
        let gain = self.gain.max(0.0);
        let cutoff = self.cutoff.unwrap_or(OPEN);
        let targets = Arc::new(Targets {
            gain: AtomicU32::new(gain.to_bits()),
            cutoff: AtomicU32::new(cutoff.to_bits()),
        });
        let fx = Fx {
            // Shared: the handle writes, the effect reads.
            targets: Arc::clone(&targets),
            gain: Ramp::at(gain),
            filters: self.cutoff.is_some(),
            cutoff,
            g: Ramp::at(0.0),
            rate: 0,
            glide_frames: 1.0,
            ic1: [0.0; 2],
            ic2: [0.0; 2],
        };
        (Box::new(fx), FxHandle(targets))
    }
}

/// A value moving linearly to a target in a fixed number of frames.
#[derive(Clone, Copy)]
struct Ramp {
    now: f32,
    to: f32,
    step: f32,
}

impl Ramp {
    fn at(v: f32) -> Self {
        Self {
            now: v,
            to: v,
            step: 0.0,
        }
    }
    fn retarget(&mut self, to: f32, frames: f32) {
        if to != self.to {
            self.to = to;
            self.step = (to - self.now) / frames.max(1.0);
        }
    }
    fn next(&mut self) -> f32 {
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

struct Fx {
    targets: Arc<Targets>,
    gain: Ramp,
    filters: bool,
    cutoff: f32,
    /// The filter's `tan(pi * cutoff / rate)`, glided directly (one `tan` per change, not per
    /// frame).
    g: Ramp,
    rate: u32,
    glide_frames: f32,
    ic1: [f32; 2],
    ic2: [f32; 2],
}

/// The state-variable low-pass coefficient for `hz` at `rate` (`libm`, so the same bits on
/// every platform).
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
        self.g = Ramp::at(coefficient(self.cutoff, sample_rate));
    }

    fn on_start_processing(&mut self) {
        let gain = f32::from_bits(self.targets.gain.load(Relaxed));
        self.gain.retarget(gain, self.glide_frames);
        let cutoff = f32::from_bits(self.targets.cutoff.load(Relaxed));
        if self.filters && cutoff != self.cutoff {
            self.cutoff = cutoff;
            self.g.retarget(coefficient(cutoff, self.rate), self.glide_frames);
        }
    }

    fn process(&mut self, input: &mut [Frame], _dt: f64, _info: &Info) {
        for frame in input.iter_mut() {
            let gain = self.gain.next();
            let mut x = [frame.left, frame.right];
            if self.filters {
                // Two-pole state-variable low-pass, no resonance (k = 2), as kira's own
                // filter, with the coefficient from `libm`.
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
                    *v = v2;
                }
            }
            frame.left = x[0] * gain;
            frame.right = x[1] * gain;
        }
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
}
