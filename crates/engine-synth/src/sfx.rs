//! Sound effects from recipes (decision 0501): a coin, a jump, an explosion made of a few
//! layers, with no sample files. A [`Layer`] is one oscillator or one burst of filtered noise
//! with an exponential pitch (or cutoff) sweep and an envelope; a recipe is a list of layers
//! at start times. [`render`] owns the one `Vec<f32>` it returns; recipes and parameters are
//! plain `Copy` data, so there is nothing to free or share.
//!
//! The same recipe, seed and knobs give the same samples on one platform (the oscillators use
//! the platform's `sin`, so do not pin a hash across platforms; pin tolerances). The finished
//! buffer is scaled to peak exactly at `level`, so a recipe never clips, and its last 5 ms
//! fade out so it never clicks at the end.

use crate::dsp::{Biquad, FilterKind, Osc, Rng, Wave};

/// Sample rate of every effect.
pub const RATE: u32 = 44_100;
/// Longest effect in seconds, whatever the `length` knob says.
pub const MAX_SECONDS: f32 = 2.5;
/// The recipes, in the order they are listed to agents.
pub const RECIPES: [&str; 15] = [
    "coin",
    "jump",
    "land",
    "hit",
    "hurt",
    "explosion",
    "laser",
    "click",
    "hover",
    "power-up",
    "door",
    "footstep",
    "error",
    "win",
    "lose",
];

/// The knobs of one render.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SfxParams {
    /// Jitters pitch, timing and noise a few percent: two seeds differ, one seed repeats.
    pub seed: u32,
    /// Multiplies every pitch (0.25 to 4).
    pub pitch: f32,
    /// Multiplies every duration (0.5 to 2; the result is capped at [`MAX_SECONDS`]).
    pub length: f32,
    /// Peak of the result as a linear level (0.05 to 0.99).
    pub level: f32,
}

impl Default for SfxParams {
    fn default() -> Self {
        Self {
            seed: 1,
            pitch: 1.0,
            length: 1.0,
            level: 0.8,
        }
    }
}

/// One oscillator or noise burst.
#[derive(Clone, Copy)]
struct Layer {
    wave: Wave,
    /// Start in seconds and length in seconds (before the length knob).
    at: f32,
    dur: f32,
    /// Pitch (or filter cutoff for noise) at the start and the end, in hertz.
    f0: f32,
    f1: f32,
    /// Seconds to fade in, and the time constant of the exponential decay (0: no decay).
    attack: f32,
    decay: f32,
    gain: f32,
    filter: FilterKind,
    /// Vibrato rate in hertz and depth in cents.
    vib_hz: f32,
    vib_cents: f32,
}

impl Layer {
    const fn tone(wave: Wave, at: f32, dur: f32, f0: f32, f1: f32, decay: f32, gain: f32) -> Self {
        Self {
            wave,
            at,
            dur,
            f0,
            f1,
            attack: 0.002,
            decay,
            gain,
            filter: FilterKind::Off,
            vib_hz: 0.0,
            vib_cents: 0.0,
        }
    }
    /// Noise through a filter whose cutoff sweeps from `c0` to `c1`.
    const fn noise(filter: FilterKind, at: f32, dur: f32, c0: f32, c1: f32, decay: f32, gain: f32) -> Self {
        Self {
            filter,
            ..Self::tone(Wave::Noise, at, dur, c0, c1, decay, gain)
        }
    }
    const fn vibrato(mut self, hz: f32, cents: f32) -> Self {
        self.vib_hz = hz;
        self.vib_cents = cents;
        self
    }
    const fn attack(mut self, seconds: f32) -> Self {
        self.attack = seconds;
        self
    }
    const fn filtered(mut self, kind: FilterKind) -> Self {
        self.filter = kind;
        self
    }
}

use Wave::{Noise, Saw, Sine, Square, Triangle};

/// Square notes `step` seconds apart; the last one rings for `last` seconds.
fn arpeggio(out: &mut Vec<Layer>, notes: &[f32], step: f32, last: f32) {
    for (i, &hz) in notes.iter().enumerate() {
        let at = i as f32 * step;
        let (dur, decay) = if i + 1 == notes.len() {
            (last, last * 0.4)
        } else {
            (step, 0.0)
        };
        out.push(Layer::tone(Square, at, dur, hz, hz, decay, 0.5));
    }
}

/// The layers of a recipe, or `None` for an unknown name.
fn layers(name: &str) -> Option<Vec<Layer>> {
    use FilterKind::{BandPass, HighPass, LowPass};
    let mut l = Vec::new();
    match name {
        "coin" => {
            l.push(Layer::tone(Square, 0.0, 0.07, 987.8, 987.8, 0.0, 0.5));
            l.push(Layer::tone(Square, 0.07, 0.3, 1318.5, 1318.5, 0.12, 0.5));
        }
        "jump" => l.push(Layer::tone(Square, 0.0, 0.2, 260.0, 700.0, 0.14, 0.6)),
        "land" => {
            l.push(Layer::noise(LowPass, 0.0, 0.12, 700.0, 150.0, 0.04, 0.7));
            l.push(Layer::tone(Sine, 0.0, 0.12, 120.0, 50.0, 0.05, 0.8));
        }
        "hit" => {
            l.push(Layer::noise(BandPass, 0.0, 0.1, 1800.0, 600.0, 0.04, 0.7));
            l.push(Layer::tone(Square, 0.0, 0.1, 220.0, 90.0, 0.05, 0.5));
        }
        "hurt" => {
            l.push(Layer::tone(Saw, 0.0, 0.32, 430.0, 160.0, 0.2, 0.6).vibrato(18.0, 40.0));
            l.push(Layer::noise(BandPass, 0.0, 0.08, 1500.0, 500.0, 0.03, 0.3));
        }
        "explosion" => {
            l.push(Layer::noise(LowPass, 0.0, 0.9, 2500.0, 80.0, 0.3, 0.9).attack(0.004));
            l.push(Layer::tone(Sine, 0.0, 0.6, 90.0, 30.0, 0.25, 0.9));
        }
        "laser" => {
            l.push(Layer::tone(Saw, 0.0, 0.24, 1800.0, 200.0, 0.15, 0.5));
            l.push(Layer::tone(Square, 0.0, 0.24, 1810.0, 190.0, 0.12, 0.3));
        }
        "click" => {
            l.push(Layer::tone(Square, 0.0, 0.025, 1500.0, 1200.0, 0.006, 0.5));
            l.push(Layer::noise(HighPass, 0.0, 0.012, 4000.0, 4000.0, 0.003, 0.3));
        }
        "hover" => l.push(Layer::tone(Sine, 0.0, 0.06, 700.0, 900.0, 0.03, 0.5)),
        "power-up" => arpeggio(&mut l, &[523.25, 659.26, 783.99, 1046.5, 1318.5], 0.06, 0.25),
        "door" => {
            l.push(Layer::tone(Sine, 0.0, 0.15, 70.0, 40.0, 0.06, 0.9));
            l.push(
                Layer::tone(Saw, 0.05, 0.35, 150.0, 110.0, 0.2, 0.4)
                    .filtered(LowPass)
                    .attack(0.03)
                    .vibrato(30.0, 80.0),
            );
        }
        "footstep" => {
            l.push(Layer::noise(LowPass, 0.0, 0.09, 900.0, 250.0, 0.03, 0.8));
            l.push(Layer::tone(Sine, 0.0, 0.07, 90.0, 60.0, 0.03, 0.5));
        }
        "error" => {
            l.push(Layer::tone(Square, 0.0, 0.11, 220.0, 220.0, 0.0, 0.5));
            l.push(Layer::tone(Square, 0.12, 0.2, 165.0, 165.0, 0.1, 0.5));
        }
        "win" => {
            arpeggio(&mut l, &[523.25, 659.26, 783.99, 1046.5], 0.08, 0.08);
            for hz in [1046.5, 1318.5, 1568.0] {
                l.push(Layer::tone(Triangle, 0.32, 0.5, hz, hz, 0.25, 0.4));
            }
        }
        "lose" => {
            l.push(Layer::tone(Saw, 0.0, 0.15, 392.0, 392.0, 0.0, 0.4).filtered(LowPass));
            l.push(Layer::tone(Saw, 0.15, 0.15, 329.6, 329.6, 0.0, 0.4).filtered(LowPass));
            l.push(Layer::tone(Saw, 0.3, 0.15, 261.6, 261.6, 0.0, 0.4).filtered(LowPass));
            l.push(Layer::tone(Saw, 0.45, 0.5, 196.0, 120.0, 0.25, 0.4).filtered(LowPass));
        }
        _ => return None,
    }
    Some(l)
}

/// Renders one recipe to mono samples at [`RATE`], or `None` for an unknown name. The buffer
/// peaks at `level`, is at most [`MAX_SECONDS`] long and ends faded out.
pub fn render(name: &str, params: &SfxParams) -> Option<Vec<f32>> {
    let layers = layers(name)?;
    let pitch = params.pitch.clamp(0.25, 4.0);
    let length = params.length.clamp(0.5, 2.0);
    let level = params.level.clamp(0.05, 0.99);
    let rate = RATE as f32;
    let mut rng = Rng::new(params.seed.wrapping_mul(2_654_435_761).wrapping_add(0x1234_5678));
    // One pitch jitter for the whole effect (so a chord stays a chord) and a small timing
    // jitter per layer: about 6 % and 8 ms.
    let jitter = 1.0 + 0.06 * rng.sample();
    let total = layers
        .iter()
        .map(|l| (l.at + l.dur) * length)
        .fold(0.0f32, f32::max)
        .min(MAX_SECONDS);
    let frames = ((total + 0.01) * rate) as usize;
    let mut out = vec![0.0f32; frames];
    for l in &layers {
        let at = ((l.at * length + 0.008 * rng.sample().abs() * f32::from(l.at > 0.0)) * rate) as usize;
        let n = ((l.dur * length).min(MAX_SECONDS) * rate) as usize;
        let mut osc = Osc::default();
        let mut noise = Rng::new(rng.0 ^ 0x9E37_79B9);
        let mut filter = Biquad::default();
        let ratio = if l.f0 > 0.0 { l.f1 / l.f0 } else { 1.0 };
        for i in 0..n {
            let Some(slot) = out.get_mut(at + i) else {
                break;
            };
            let t = i as f32 / rate;
            let x = i as f32 / n.max(1) as f32;
            // Exponential sweep between the two frequencies.
            let mut f = l.f0 * ratio.powf(x);
            if l.wave != Noise {
                f *= pitch * jitter;
                if l.vib_cents != 0.0 {
                    f *= (l.vib_cents / 1200.0 * (std::f32::consts::TAU * l.vib_hz * t).sin()).exp2();
                }
            }
            let mut s = if l.wave == Noise {
                // The cutoff of noise follows the pitch knob too.
                if i % 32 == 0 {
                    filter.set(l.filter, f * pitch * jitter, 0.9, rate);
                }
                filter.process(osc.next(Noise, 0.0, &mut noise))
            } else {
                let inc = (f / rate).clamp(0.0, 0.49);
                let raw = osc.next(l.wave, inc, &mut noise);
                if l.filter == FilterKind::Off {
                    raw
                } else {
                    if i % 32 == 0 {
                        filter.set(l.filter, (f * 4.0).min(6000.0), 0.9, rate);
                    }
                    filter.process(raw)
                }
            };
            let fade_in = if l.attack > 0.0 {
                (t / l.attack).min(1.0)
            } else {
                1.0
            };
            let decay = if l.decay > 0.0 { (-t / l.decay).exp() } else { 1.0 };
            // Short fade out at the layer's end: no click where it stops.
            let left = (n - i) as f32 / rate;
            s *= l.gain * fade_in * decay * (left / 0.004).min(1.0);
            *slot += s;
        }
    }
    // The whole effect fades over its last 5 ms, then is scaled to peak at `level`.
    let tail = ((0.005 * rate) as usize).min(out.len());
    let len = out.len();
    for (k, s) in out.iter_mut().skip(len - tail).enumerate() {
        *s *= 1.0 - (k + 1) as f32 / tail as f32;
    }
    let peak = out.iter().fold(0.0f32, |p, s| p.max(s.abs()));
    if peak > 0.0 {
        let k = level / peak;
        for s in &mut out {
            *s *= k;
        }
    }
    Some(out)
}
