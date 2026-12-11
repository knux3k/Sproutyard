//! Offline mixdown (decision 0495): hear a scene as numbers. An agent cannot listen and CI has
//! no sound card, so the windowed [`Player`] runs unchanged against a kira backend that
//! renders into memory. The simulation steps one tick, the player follows the world as it
//! does after every windowed frame, then exactly one tick of audio is rendered. Nothing reads
//! a clock or a thread, and the sound path uses `libm` (see `fx.rs`), so the same scene, seed,
//! ticks and input give the same bytes on every platform.
//!
//! Ownership: [`render`] owns the output buffer (`Vec<[f32; 2]>`, bounded by
//! [`MAX_RENDER_SECONDS`]) and the player; it only borrows the `Sim`.

use crate::player::{Player, settings};
use engine_core::Sim;
use engine_core::builtin::{DEFAULT_DT, FixedStep};
use engine_core::module::{EventLog, SceneDir};
use kira::AudioManager;
use kira::backend::{Backend, Renderer};
use serde::Serialize;
use std::path::PathBuf;

/// Longest render (memory bound: 2 minutes of 48 kHz stereo `f32` is 46 MB).
pub const MAX_RENDER_SECONDS: f64 = 120.0;
/// Most distinct problems kept from a render.
const MAX_PROBLEMS: usize = 20;

/// A kira backend with no device: [`MemoryBackend::render`] pulls frames on the caller's
/// thread. The renderer is owned here, so no lock is needed.
pub struct MemoryBackend {
    renderer: Option<Renderer>,
    /// Interleaved scratch for one call (reused, so a render allocates once per size).
    scratch: Vec<f32>,
}

impl Backend for MemoryBackend {
    /// The sample rate.
    type Settings = u32;
    type Error = String;

    fn setup(rate: u32, _internal_buffer_size: usize) -> Result<(Self, u32), String> {
        Ok((
            Self {
                renderer: None,
                scratch: Vec::new(),
            },
            rate,
        ))
    }

    fn start(&mut self, renderer: Renderer) -> Result<(), String> {
        self.renderer = Some(renderer);
        Ok(())
    }
}

impl MemoryBackend {
    /// Renders `frames` stereo frames and appends them to `out`, as one device callback would.
    pub fn render(&mut self, frames: usize, out: &mut Vec<[f32; 2]>) -> Result<(), String> {
        let renderer = self
            .renderer
            .as_mut()
            .ok_or_else(|| "the mixdown backend was never started".to_string())?;
        self.scratch.clear();
        self.scratch.resize(frames * 2, 0.0);
        renderer.on_start_processing();
        renderer.process(&mut self.scratch, 2);
        out.extend_from_slice(self.scratch.as_chunks::<2>().0);
        Ok(())
    }
}

impl Player<MemoryBackend> {
    /// A player that renders into memory at `rate` hertz instead of opening a device.
    pub fn offline(base_dir: PathBuf, rate: u32) -> Result<Self, String> {
        let manager = AudioManager::<MemoryBackend>::new(settings(rate))
            .map_err(|e| format!("cannot start the mixdown: {e}"))?;
        Ok(Self::with_manager(manager, base_dir))
    }

    /// Renders the next `frames` stereo frames into `out`, for a caller that steps the world
    /// and calls [`Player::frame`] itself (a timing budget, a host's own offline loop).
    pub fn render_frames(&mut self, frames: usize, out: &mut Vec<[f32; 2]>) -> Result<(), String> {
        self.backend_mut().render(frames, out)
    }
}

/// The rendered audio of `ticks` ticks.
pub struct Mixdown {
    pub frames: Vec<[f32; 2]>,
    pub rate: u32,
    /// Seconds per tick (the scene's fixed step).
    pub dt: f32,
    /// Problems the player reported (missing files and the like), at most 20 distinct.
    pub problems: Vec<String>,
    /// The mixer's buses at the end (empty without an `AudioMix`; decision 0496).
    pub buses: Vec<crate::BusLevel>,
    /// How the voice limits acted: voices started, stolen and dropped (decision 0498).
    pub voices: crate::VoiceStats,
    /// The listener's space at the end (`None` without a `ReverbZone`; decision 0499).
    pub space: Option<crate::Space>,
}

/// Steps `sim` for `ticks` and renders what the player plays, one tick of audio after each
/// tick. Sounds logged before the call are not replayed (a running session is heard from
/// now on). Fails past [`MAX_RENDER_SECONDS`].
pub fn render(sim: &mut Sim, ticks: u64, rate: u32) -> Result<Mixdown, String> {
    render_with(sim, ticks, rate, &[], crate::SoundDirection::Auto)
}

/// [`render`] with a player's own volume per bus (a settings file; decision 0611) and its
/// choice of panning or sound round the head (decision 0508; with no headset in a mixdown,
/// `Auto` pans).
pub fn render_with(
    sim: &mut Sim,
    ticks: u64,
    rate: u32,
    volumes: &[(String, f32)],
    direction: crate::SoundDirection,
) -> Result<Mixdown, String> {
    let dt = sim.world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt);
    let seconds = ticks as f64 * f64::from(dt);
    if seconds > MAX_RENDER_SECONDS {
        return Err(format!(
            "{ticks} ticks is {seconds:.1} s of audio; a mixdown renders at most {MAX_RENDER_SECONDS} s"
        ));
    }
    let base = sim
        .world
        .get_resource::<SceneDir>()
        // Owned: the player keeps its base folder while the world changes.
        .map(|d| d.0.clone())
        .unwrap_or_default();
    let mut player = Player::offline(base, rate)?;
    for (bus, volume) in volumes {
        player.set_bus_volume(bus, *volume);
    }
    player.set_direction(direction);
    if let Some(log) = sim.world.get_resource::<EventLog>() {
        player.skip_logged(log);
    }
    // Frame where tick `t` ends, from integers and one product, so it never drifts.
    let end_of = |t: u64| (t as f64 * f64::from(dt) * f64::from(rate)).round() as usize;
    let mut frames = Vec::with_capacity(end_of(ticks));
    let mut problems: Vec<String> = Vec::new();
    for t in 0..ticks {
        sim.step();
        for p in player.frame(&mut sim.world, dt) {
            if problems.len() < MAX_PROBLEMS && !problems.contains(&p) {
                problems.push(p);
            }
        }
        let n = end_of(t + 1) - frames.len();
        player.backend_mut().render(n, &mut frames)?;
    }
    Ok(Mixdown {
        frames,
        rate,
        dt,
        problems,
        buses: player.buses(),
        voices: player.voice_stats(),
        space: player.space(),
    })
}

/// Peak and RMS of one channel.
#[derive(Serialize, Debug, Clone, Copy, PartialEq)]
pub struct Channel {
    pub peak: f32,
    pub rms: f32,
}

/// RMS of the mono mix within a frequency band (estimated from averaged spectra; the band
/// RMS values squared add up to the total mean square, less DC).
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Band {
    pub name: &'static str,
    pub from_hz: f32,
    pub to_hz: f32,
    pub rms: f32,
}

/// Where a sound starts: a 10 ms window at least 6 dB louder than the one before.
#[derive(Serialize, Debug, Clone, Copy, PartialEq)]
pub struct Onset {
    /// Tick the onset falls in (frame / frames per tick).
    pub tick: u64,
    pub seconds: f64,
    /// Peak of the window.
    pub level: f32,
}

/// What a mixdown contains, as numbers.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct MixReport {
    pub frames: usize,
    pub rate: u32,
    pub seconds: f64,
    pub left: Channel,
    pub right: Channel,
    pub bands: Vec<Band>,
    /// Samples at or beyond full scale.
    pub clipped: usize,
    /// Breaks in a smooth signal: jumps above 0.1 and 6 times the slope on both sides.
    pub clicks: usize,
    /// Largest jump between neighbouring samples on one channel.
    pub max_step: f32,
    /// The first onsets, at most the `limit` given.
    pub onsets: Vec<Onset>,
    /// Onsets left out by the limit.
    pub more_onsets: usize,
}

const BANDS: [(&str, f32, f32); 4] = [
    ("low", 20.0, 250.0),
    ("low_mid", 250.0, 2_000.0),
    ("high_mid", 2_000.0, 6_000.0),
    ("high", 6_000.0, 20_000.0),
];

/// Analyzes stereo frames rendered at `rate` with ticks of `dt` seconds; keeps at most
/// `onset_limit` onsets. Bounded work: at most 64 spectra.
pub fn analyze_mix(frames: &[[f32; 2]], rate: u32, dt: f32, onset_limit: usize) -> MixReport {
    let mut chan = [Channel { peak: 0.0, rms: 0.0 }; 2];
    let mut sq = [0.0f64; 2];
    let mut clipped = 0;
    for f in frames {
        for c in 0..2 {
            let x = f[c];
            chan[c].peak = chan[c].peak.max(x.abs());
            sq[c] += f64::from(x) * f64::from(x);
            if x.abs() >= 1.0 {
                clipped += 1;
            }
        }
    }
    let (clicks, max_step) = clicks(frames);
    let n = frames.len().max(1) as f64;
    for c in 0..2 {
        chan[c].rms = (sq[c] / n).sqrt() as f32;
    }
    let (onsets, more_onsets) = find_onsets(frames, rate, dt, onset_limit);
    MixReport {
        frames: frames.len(),
        rate,
        seconds: frames.len() as f64 / f64::from(rate.max(1)),
        left: chan[0],
        right: chan[1],
        bands: bands(frames, rate),
        clipped,
        clicks,
        max_step,
        onsets,
        more_onsets,
    }
}

/// A click is a jump between neighbouring samples above 0.1 that is 6 times larger than the
/// mean jump of the 32 frames before it and of the 32 after it: a break in a smooth signal.
/// Noise (a hi-hat) has large jumps on both sides and does not count.
fn clicks(frames: &[[f32; 2]]) -> (usize, f32) {
    const SIDE: usize = 32;
    let mut count = 0;
    let mut max_step = 0.0f32;
    let mut steps = vec![0.0f32; frames.len()];
    // Prefix sums of the steps, in f64 so long renders do not lose precision.
    let mut sums = vec![0.0f64; frames.len() + 1];
    for c in 0..2 {
        for (i, step) in steps.iter_mut().enumerate().skip(1) {
            *step = (frames[i][c] - frames[i - 1][c]).abs();
            max_step = max_step.max(*step);
        }
        for (i, step) in steps.iter().enumerate() {
            sums[i + 1] = sums[i] + f64::from(*step);
        }
        let mean = |a: usize, b: usize| {
            if b > a {
                (sums[b] - sums[a]) / (b - a) as f64
            } else {
                0.0
            }
        };
        for (i, &s) in steps.iter().enumerate().skip(1) {
            if s <= 0.1 {
                continue;
            }
            let before = mean(i.saturating_sub(SIDE), i);
            let after = mean(i + 1, (i + 1 + SIDE).min(frames.len()));
            if f64::from(s) > 6.0 * before.max(after) {
                count += 1;
            }
        }
    }
    (count, max_step)
}

fn bands(frames: &[[f32; 2]], rate: u32) -> Vec<Band> {
    const SIZE: usize = 4096;
    const MAX_WINDOWS: usize = 64;
    let mono: Vec<f32> = frames.iter().map(|f| (f[0] + f[1]) * 0.5).collect();
    let mean_sq = mono.iter().map(|x| f64::from(*x) * f64::from(*x)).sum::<f64>() / mono.len().max(1) as f64;
    let windows = (mono.len() / SIZE).clamp(1, MAX_WINDOWS);
    // Evenly spread windows over the whole render.
    let stride = (mono.len().saturating_sub(SIZE) / windows.max(1)).max(1);
    let mut energy = [0.0f64; 4];
    for w in 0..windows {
        let sp = engine_synth::spectrum(&mono, w * stride, SIZE);
        for (k, m) in sp.iter().enumerate().skip(1) {
            let hz = k as f32 * rate as f32 / SIZE as f32;
            if let Some(b) = BANDS.iter().position(|(_, lo, hi)| hz >= *lo && hz < *hi) {
                energy[b] += f64::from(*m) * f64::from(*m);
            }
        }
    }
    let total: f64 = energy.iter().sum();
    BANDS
        .iter()
        .zip(energy)
        .map(|((name, from_hz, to_hz), e)| Band {
            name,
            from_hz: *from_hz,
            to_hz: *to_hz,
            rms: if total > 0.0 {
                (mean_sq * e / total).sqrt() as f32
            } else {
                0.0
            },
        })
        .collect()
}

fn find_onsets(frames: &[[f32; 2]], rate: u32, dt: f32, limit: usize) -> (Vec<Onset>, usize) {
    let hop = (rate as usize / 100).max(1);
    let per_tick = f64::from(dt) * f64::from(rate);
    let mut onsets = Vec::new();
    let mut more = 0;
    let mut prev = 0.0f32;
    let mut last: Option<usize> = None;
    for (w, chunk) in frames.chunks(hop).enumerate() {
        let ms = chunk.iter().map(|f| f[0] * f[0] + f[1] * f[1]).sum::<f32>() / (2 * chunk.len()) as f32;
        let rms = ms.sqrt();
        let start = w * hop;
        // Above -40 dBFS, 6 dB above the window before, and 50 ms after the last onset.
        if rms > 0.01 && rms > 2.0 * prev && last.is_none_or(|l| start >= l + 5 * hop) {
            let peak = chunk
                .iter()
                .map(|f| f[0].abs().max(f[1].abs()))
                .fold(0.0, f32::max);
            let first = chunk
                .iter()
                .position(|f| f[0].abs().max(f[1].abs()) >= 0.5 * peak)
                .unwrap_or(0);
            let frame = start + first;
            if onsets.len() < limit {
                onsets.push(Onset {
                    tick: if per_tick > 0.0 {
                        (frame as f64 / per_tick) as u64
                    } else {
                        0
                    },
                    seconds: frame as f64 / f64::from(rate.max(1)),
                    level: peak,
                });
            } else {
                more += 1;
            }
            last = Some(start);
        }
        prev = rms;
    }
    (onsets, more)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, seconds: f32, rate: u32, left: f32, right: f32) -> Vec<[f32; 2]> {
        (0..(seconds * rate as f32) as usize)
            .map(|i| {
                let s = (std::f32::consts::TAU * hz * i as f32 / rate as f32).sin();
                [s * left, s * right]
            })
            .collect()
    }

    #[test]
    fn channels_bands_and_onsets() {
        let mut f = vec![[0.0; 2]; 4800];
        f.extend(tone(100.0, 1.0, 48_000, 0.5, 0.1));
        let r = analyze_mix(&f, 48_000, 1.0 / 60.0, 8);
        assert!(r.left.rms > 4.0 * r.right.rms, "{r:?}");
        assert!(r.bands[0].rms > 10.0 * r.bands[2].rms, "{:?}", r.bands);
        assert_eq!(r.onsets.len(), 1);
        // The tone starts at 0.1 s, tick 6.
        assert_eq!(r.onsets[0].tick, 6);
        assert_eq!(r.clicks, 0);
        assert_eq!(r.clipped, 0);
    }

    #[test]
    fn a_jump_counts_as_a_click() {
        let mut f = tone(200.0, 0.1, 48_000, 0.2, 0.2);
        f[2400] = [0.9, 0.9];
        let r = analyze_mix(&f, 48_000, 1.0 / 60.0, 8);
        assert!(r.clicks >= 1, "{r:?}");
    }
}
