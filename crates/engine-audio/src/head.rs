//! Sound placed round the head (decision 0508, roadmap AUD-9).
//!
//! Panning tells left from right only. With a head model each real voice gets what a head
//! does to sound: the far ear hears it later (the time difference between the ears), the
//! head shades the far ear's treble and the ear's own rim shades sound from behind (head
//! shadow), the outer ear cuts a notch whose pitch rises with the source (elevation), and a
//! source at the hand is much louder at the near ear (near field). It is a model of a round
//! head (a few lines of formulas), not a measured data set, so there is nothing to license.
//!
//! What the game decides is scene data: [`SoundHead`] on the listener opts the scene in and
//! sets the head's size. Whether a machine uses it is presentation: the player's
//! [`SoundDirection`] (a setting), default `Auto`, uses it while a headset reports a head pose
//! and keeps panning on speakers.
//!
//! Ownership: the player computes [`Cues`] (plain numbers) each frame on its own thread and
//! hands them to the audio thread through a [`HeadHandle`] (one `Arc` of atomics, as `fx.rs`
//! does). The [`HeadFx`] effect owns its delay line, a fixed array allocated once off the
//! audio thread when the voice's track is made, so processing never allocates or blocks.

use crate::{Ear, SPEED_OF_SOUND, dot, rotate};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use kira::Frame;
use kira::effect::{Effect, EffectBuilder};
use kira::info::Info;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// On the `AudioListener`'s entity: the scene wants sound placed round a head of this size
/// when the player's settings allow it (decision 0508). Without it, sound is panned.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SoundHead {
    /// Head radius in metres (0.0875 is an adult's average; 0.05 to 0.15 are used). A larger
    /// head hears a longer delay between the ears and its shadow starts at lower pitches.
    pub radius: f32,
    /// 0..1: how much louder a source inside 1 m is at the near ear (1 = up to twice, at
    /// the side of the head).
    pub near_field: f32,
}

impl Default for SoundHead {
    fn default() -> Self {
        Self {
            radius: 0.0875,
            near_field: 1.0,
        }
    }
}

/// How the player places sound (a player setting, `audio.direction`; never simulation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SoundDirection {
    /// Round the head while a headset reports the head (`Player::set_head`), else panned.
    #[default]
    Auto,
    /// Always panned (speakers).
    Pan,
    /// Always round the head (headphones), when the listener has a [`SoundHead`].
    Head,
}

impl SoundDirection {
    /// The setting's words: `auto`, `pan`, `head`.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "auto" => Some(Self::Auto),
            "pan" => Some(Self::Pan),
            "head" => Some(Self::Head),
            _ => None,
        }
    }
}

/// Smallest and largest head radius used (a value outside is clamped).
const RADIUS: (f32, f32) = (0.05, 0.15);
/// The ears sit this far behind the sides of the head (degrees), as in the spherical head
/// model of Brown and Duda (1998); it makes the shadow differ between front and back.
const EAR_BACK_DEG: f32 = 10.0;
/// Treble at the ear facing straight away from the source, as a share of the open level
/// (Brown and Duda's alpha minimum), and the angle where it is reached.
const SHADOW_MIN: f32 = 0.1;
const SHADOW_AT_DEG: f32 = 150.0;
/// The outer ear shades treble from straight behind down to this share.
const REAR_SHADE: f32 = 0.25;
/// The elevation notch: from `NOTCH_LOW_HZ` for a source 40 degrees down to `NOTCH_HIGH_HZ`
/// 40 degrees up; `NOTCH_DEPTH` (a gain) at or below the horizon, fading out by 60 up.
const NOTCH_LOW_HZ: f32 = 6_000.0;
const NOTCH_HIGH_HZ: f32 = 10_000.0;
const NOTCH_DEPTH: f32 = 0.18;
/// The notch's width (1 / Q).
const NOTCH_K: f32 = 0.5;
/// Most delay between the ears in seconds (a 0.15 m head: 1.1 ms), and the delay line's
/// length, enough for that at 192 kHz.
const MAX_DELAY: f32 = 0.0012;
const LINE: usize = 256;

/// What the head does to one voice: per ear (left, right) a delay, a treble share and a
/// gain, and one elevation notch for both. Plain numbers, computed each frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cues {
    /// Seconds each ear hears the sound late (the near ear 0).
    pub delay: [f32; 2],
    /// Treble above the head's shadow pitch, as a share of the open level (1 = open).
    pub treble: [f32; 2],
    /// Broadband gain per ear (the near field; 1 elsewhere).
    pub gain: [f32; 2],
    /// Centre of the elevation notch in hertz, and its gain there (1 = no notch).
    pub notch_hz: f32,
    pub notch_gain: f32,
}

impl Cues {
    /// A source at the centre of the head: both ears alike.
    pub const NEUTRAL: Self = Self {
        delay: [0.0; 2],
        treble: [1.0; 2],
        gain: [1.0; 2],
        notch_hz: NOTCH_HIGH_HZ,
        notch_gain: 1.0,
    };
}

/// Treble share at an ear facing `deg` degrees away from the source (Brown and Duda's
/// alpha: 2 facing it, `SHADOW_MIN` at `SHADOW_AT_DEG`).
fn shadow(deg: f32) -> f32 {
    let t = (deg / SHADOW_AT_DEG) * std::f32::consts::PI;
    (1.0 + SHADOW_MIN / 2.0) + (1.0 - SHADOW_MIN / 2.0) * libm::cosf(t)
}

/// The cues of a source at `source` for a listener `ear` with head `head`. `libm` only, so
/// the same numbers on every platform (the mixdown hashes the same).
pub fn cues(ear: &Ear, source: [f32; 3], head: &SoundHead) -> Cues {
    let d = [
        source[0] - ear.position[0],
        source[1] - ear.position[1],
        source[2] - ear.position[2],
    ];
    let dist = dot(d, d).sqrt();
    if dist < 1e-6 {
        return Cues::NEUTRAL;
    }
    let [x, y, z, w] = ear.rotation;
    // Into the head's frame: +X right, +Y up, -Z front (the inverse rotation).
    let u = rotate([-x, -y, -z, w], [d[0] / dist, d[1] / dist, d[2] / dist]);
    let radius = head.radius.clamp(RADIUS.0, RADIUS.1);
    let to_deg = 180.0 / std::f32::consts::PI;

    // Time between the ears (Woodworth): the far ear hears it later.
    let lateral = u[0].clamp(-1.0, 1.0);
    let side = libm::asinf(lateral.abs());
    let itd = (radius / SPEED_OF_SOUND * (side + libm::sinf(side))).min(MAX_DELAY);
    let delay = if lateral >= 0.0 { [itd, 0.0] } else { [0.0, itd] };

    // Head shadow per ear, from the angle between the source and the ear's axis, and the
    // outer ear's shade behind.
    let (sb, cb) = (
        libm::sinf(EAR_BACK_DEG / to_deg),
        libm::cosf(EAR_BACK_DEG / to_deg),
    );
    let behind = u[2].max(0.0);
    let rear = 1.0 - (1.0 - REAR_SHADE) * behind;
    let at_ear = |axis: [f32; 3]| {
        let deg = libm::acosf(dot(u, axis).clamp(-1.0, 1.0)) * to_deg;
        shadow(deg) * rear
    };
    let treble = [at_ear([-cb, 0.0, sb]), at_ear([cb, 0.0, sb])];

    // Elevation: the outer ear's notch rises with the source and fades above.
    let up = libm::asinf(u[1].clamp(-1.0, 1.0)) * to_deg;
    let notch_hz = NOTCH_LOW_HZ + (NOTCH_HIGH_HZ - NOTCH_LOW_HZ) * ((up + 40.0) / 80.0).clamp(0.0, 1.0);
    let notch_gain = NOTCH_DEPTH + (1.0 - NOTCH_DEPTH) * (up / 60.0).clamp(0.0, 1.0);

    // Near field: inside 1 m the near ear gets louder and the far ear quieter.
    let near = ((1.0 - dist) / (1.0 - 2.0 * radius)).clamp(0.0, 1.0) * head.near_field.clamp(0.0, 1.0);
    let boost = near * lateral.abs();
    let (near_gain, far_gain) = (1.0 + boost, 1.0 - 0.5 * boost);
    let gain = if lateral >= 0.0 {
        [far_gain, near_gain]
    } else {
        [near_gain, far_gain]
    };
    Cues {
        delay,
        treble,
        gain,
        notch_hz,
        notch_gain,
    }
}

/// Cue targets the player writes and the audio thread reads at the start of each buffer.
struct Targets {
    delay: [AtomicU32; 2],
    treble: [AtomicU32; 2],
    gain: [AtomicU32; 2],
    notch_hz: AtomicU32,
    notch_gain: AtomicU32,
}

/// The player's side of one voice's head stage.
pub(crate) struct HeadHandle(Arc<Targets>);

impl HeadHandle {
    pub(crate) fn set(&self, c: &Cues) {
        for i in 0..2 {
            self.0.delay[i].store(c.delay[i].to_bits(), Relaxed);
            self.0.treble[i].store(c.treble[i].to_bits(), Relaxed);
            self.0.gain[i].store(c.gain[i].to_bits(), Relaxed);
        }
        self.0.notch_hz.store(c.notch_hz.to_bits(), Relaxed);
        self.0.notch_gain.store(c.notch_gain.to_bits(), Relaxed);
    }
}

/// Builds a head stage starting at `cues` with a head of `radius` metres.
pub(crate) struct HeadBuilder {
    pub cues: Cues,
    pub radius: f32,
}

impl EffectBuilder for HeadBuilder {
    type Handle = HeadHandle;

    // kira takes effects as `Box<dyn Effect>`; this is the one heap object per voice track
    // (with its delay line inside), made off the audio thread.
    fn build(self) -> (Box<dyn Effect>, HeadHandle) {
        let bits = |v: f32| AtomicU32::new(v.to_bits());
        let c = self.cues;
        let targets = Arc::new(Targets {
            delay: [bits(c.delay[0]), bits(c.delay[1])],
            treble: [bits(c.treble[0]), bits(c.treble[1])],
            gain: [bits(c.gain[0]), bits(c.gain[1])],
            notch_hz: bits(c.notch_hz),
            notch_gain: bits(c.notch_gain),
        });
        let fx = HeadFx {
            // Shared: the handle writes, the effect reads.
            targets: Arc::clone(&targets),
            cues: c,
            radius: self.radius.clamp(RADIUS.0, RADIUS.1),
            rate: 0,
            glide_frames: 1.0,
            delay: [Ramp::at(0.0); 2],
            treble: [Ramp::at(c.treble[0]), Ramp::at(c.treble[1])],
            gain: [Ramp::at(c.gain[0]), Ramp::at(c.gain[1])],
            notch_g: Ramp::at(0.0),
            notch_gain: Ramp::at(c.notch_gain),
            notch: [0.0; 2],
            shelf_g: 0.0,
            shelf: [0.0; 2],
            line: [0.0; LINE],
            head: 0,
        };
        (Box::new(fx), HeadHandle(targets))
    }
}

/// A value moving linearly to a target over a fixed number of frames (as in `fx.rs`).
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
            self.now = if (self.step > 0.0 && n >= self.to) || (self.step < 0.0 && n <= self.to) {
                self.to
            } else {
                n
            };
        }
        self.now
    }
}

/// Coefficient `tan(pi * hz / rate)` of the filters (`libm`, the same bits everywhere).
fn coefficient(hz: f32, rate: u32) -> f32 {
    let r = (f64::from(hz) / f64::from(rate.max(1))).clamp(0.0001, 0.49);
    libm::tan(std::f64::consts::PI * r) as f32
}

/// The head stage of one voice: notch (both ears), then per ear a delay, the shadow shelf
/// and a gain. Two filters and a delay line: a few dozen operations per frame.
struct HeadFx {
    targets: Arc<Targets>,
    /// The targets as last applied (to retarget only on a change).
    cues: Cues,
    radius: f32,
    rate: u32,
    glide_frames: f32,
    /// Per ear, in frames.
    delay: [Ramp; 2],
    treble: [Ramp; 2],
    gain: [Ramp; 2],
    /// The notch: state-variable coefficient (glided) and its gain at the centre.
    notch_g: Ramp,
    notch_gain: Ramp,
    notch: [f32; 2],
    /// The shadow shelf's one-pole coefficient (fixed by the head's size) and state per ear.
    shelf_g: f32,
    shelf: [f32; 2],
    /// The notched sound, most recent at `head`.
    line: [f32; LINE],
    head: usize,
}

impl HeadFx {
    fn delay_frames(&self, seconds: f32) -> f32 {
        (seconds.clamp(0.0, MAX_DELAY) * self.rate as f32).min((LINE - 2) as f32)
    }

    /// The line `frames` back from the newest sample, between samples by a straight line.
    fn read(&self, frames: f32) -> f32 {
        let whole = frames as usize;
        let part = frames - whole as f32;
        let a = self.line[(self.head + LINE - whole) % LINE];
        let b = self.line[(self.head + LINE - whole - 1) % LINE];
        a + (b - a) * part
    }
}

impl Effect for HeadFx {
    fn init(&mut self, sample_rate: u32, _internal_buffer_size: usize) {
        self.on_change_sample_rate(sample_rate);
    }

    fn on_change_sample_rate(&mut self, sample_rate: u32) {
        self.rate = sample_rate;
        self.glide_frames = crate::fx::GLIDE_SECONDS * sample_rate as f32;
        // The shelf turns over at twice c / radius radians per second (Brown and Duda).
        let shelf_hz = 2.0 * SPEED_OF_SOUND / self.radius / (2.0 * std::f32::consts::PI);
        self.shelf_g = coefficient(shelf_hz, sample_rate);
        self.notch_g = Ramp::at(coefficient(self.cues.notch_hz, sample_rate));
        let c = self.cues;
        self.delay = [
            Ramp::at(self.delay_frames(c.delay[0])),
            Ramp::at(self.delay_frames(c.delay[1])),
        ];
    }

    fn on_start_processing(&mut self) {
        let load = |a: &AtomicU32| f32::from_bits(a.load(Relaxed));
        let f = self.glide_frames;
        for i in 0..2 {
            let d = load(&self.targets.delay[i]);
            if d != self.cues.delay[i] {
                self.cues.delay[i] = d;
                let frames = self.delay_frames(d);
                self.delay[i].retarget(frames, f);
            }
            self.treble[i].retarget(load(&self.targets.treble[i]), f);
            self.gain[i].retarget(load(&self.targets.gain[i]), f);
        }
        let hz = load(&self.targets.notch_hz);
        if hz != self.cues.notch_hz {
            self.cues.notch_hz = hz;
            self.notch_g.retarget(coefficient(hz, self.rate), f);
        }
        self.notch_gain.retarget(load(&self.targets.notch_gain), f);
    }

    fn process(&mut self, input: &mut [Frame], _dt: f64, _info: &Info) {
        let sg = self.shelf_g / (1.0 + self.shelf_g);
        for frame in input.iter_mut() {
            // kira leaves a centred sound as it is: both channels carry the source.
            let x = (frame.left + frame.right) * 0.5;
            // Elevation notch (state-variable band, k = NOTCH_K): y = x + (G - 1) k band.
            let g = self.notch_g.next();
            let a1 = 1.0 / (1.0 + g * (g + NOTCH_K));
            let a2 = g * a1;
            let a3 = g * a2;
            let [ic1, ic2] = self.notch;
            let v3 = x - ic2;
            let v1 = a1 * ic1 + a2 * v3;
            let v2 = ic2 + a2 * ic1 + a3 * v3;
            self.notch = [2.0 * v1 - ic1, 2.0 * v2 - ic2];
            let notched = x + (self.notch_gain.next() - 1.0) * NOTCH_K * v1;
            self.head = (self.head + 1) % LINE;
            self.line[self.head] = notched;
            let mut out = [0.0; 2];
            for (i, o) in out.iter_mut().enumerate() {
                let d = self.delay[i].next();
                let s = self.read(d);
                // Shadow shelf: low part plus `treble` times the high part.
                let v = (s - self.shelf[i]) * sg;
                let low = v + self.shelf[i];
                self.shelf[i] = low + v;
                *o = (low + self.treble[i].next() * (s - low)) * self.gain[i].next();
            }
            frame.left = out[0];
            frame.right = out[1];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ear() -> Ear {
        Ear {
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0; 3],
            volume: 1.0,
            scale: 1.0,
        }
    }

    #[test]
    fn the_far_ear_hears_later_and_darker() {
        let c = cues(&ear(), [-3.0, 0.0, 0.0], &SoundHead::default());
        // Left source: the right ear is late by about 0.66 ms (Woodworth, 8.75 cm head).
        assert_eq!(c.delay[0], 0.0);
        assert!((c.delay[1] - 0.000_656).abs() < 0.000_01, "{c:?}");
        assert!(c.treble[0] > 1.5 && c.treble[1] < 0.5, "{c:?}");
    }

    #[test]
    fn behind_is_darker_than_in_front_on_the_same_side() {
        let h = SoundHead::default();
        let front = cues(&ear(), [-1.5, 0.0, -2.6], &h);
        let back = cues(&ear(), [-1.5, 0.0, 2.6], &h);
        // Same time difference (the cone of confusion), less treble behind.
        assert!((front.delay[1] - back.delay[1]).abs() < 1e-7);
        assert!(back.treble[0] < front.treble[0] * 0.75, "{front:?} {back:?}");
    }

    #[test]
    fn the_notch_rises_with_the_source() {
        let h = SoundHead::default();
        let down = cues(&ear(), [0.0, -2.0, -2.0], &h);
        let up = cues(&ear(), [0.0, 2.0, -2.0], &h);
        // 45 degrees down and up: past both ends of the notch's travel.
        assert_eq!(down.notch_hz, NOTCH_LOW_HZ);
        assert_eq!(up.notch_hz, NOTCH_HIGH_HZ);
        assert!(down.notch_gain < up.notch_gain);
    }

    #[test]
    fn a_source_at_the_hand_is_louder_at_the_near_ear() {
        let h = SoundHead::default();
        let far = cues(&ear(), [2.0, 0.0, 0.0], &h);
        let hand = cues(&ear(), [0.3, 0.0, 0.0], &h);
        assert_eq!(far.gain, [1.0, 1.0]);
        assert!(hand.gain[1] > 1.5 && hand.gain[0] < 0.8, "{hand:?}");
    }

    #[test]
    fn a_turned_head_turns_the_cues() {
        // Turned 90 degrees to the left (about +Y): a source in front is now on the right.
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let turned = Ear {
            rotation: [0.0, s, 0.0, s],
            ..ear()
        };
        let c = cues(&turned, [0.0, 0.0, -3.0], &SoundHead::default());
        assert!(c.delay[0] > 0.0005 && c.delay[1] == 0.0, "{c:?}");
    }
}
