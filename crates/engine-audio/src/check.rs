//! Checking a sound file as numbers (AUD-6, decision 0502): peak, loudness, silence at the
//! ends, a click at the loop point and a suggested gain. Nobody has to listen to find a
//! clipped file or a loop that clicks.
//!
//! Ownership: [`check_sound`] borrows the file's bytes, decodes them into a kira
//! `StaticSoundData` (which owns the frames as one `Arc<[Frame]>`) and returns an owned
//! [`SoundCheck`] of plain numbers; nothing of the decoded audio outlives the call. Every
//! number is deterministic (f64 maths through `libm`, no device).

use kira::sound::static_sound::StaticSoundData;
use serde::Serialize;

/// Loudness a suggested gain aims for when the caller names none (LUFS; a common game
/// target for music and effects alike).
pub const TARGET_LUFS: f64 = -16.0;
/// The peak a suggested gain never passes (dBFS), so a boost cannot clip.
pub const PEAK_CEILING_DB: f64 = -1.0;
/// Below this level (dBFS) a frame counts as silence at the ends.
const SILENCE_DB: f64 = -60.0;
/// Leading or trailing silence longer than this (seconds) is flagged.
const SILENCE_FLAG_S: f64 = 0.1;
/// Samples at or above this magnitude are at full scale.
const FULL_SCALE: f32 = 0.9995;
/// A loop point jump counts as a click when it is both this large (full scale = 1) and this
/// many times the file's usual step between neighbouring samples.
const CLICK_JUMP: f64 = 0.02;
const CLICK_RATIO: f64 = 6.0;

/// The file formats the player decodes (kira with symphonia).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SoundFormat {
    Wav,
    Ogg,
    Flac,
    Mp3,
}

impl SoundFormat {
    /// Names the format by its first bytes (not its extension), `None` for anything else.
    pub fn sniff(bytes: &[u8]) -> Option<Self> {
        match bytes {
            [b'R', b'I', b'F', b'F', ..] => Some(Self::Wav),
            [b'O', b'g', b'g', b'S', ..] => Some(Self::Ogg),
            [b'f', b'L', b'a', b'C', ..] => Some(Self::Flac),
            [b'I', b'D', b'3', ..] => Some(Self::Mp3),
            [0xFF, b, ..] if b & 0xE0 == 0xE0 => Some(Self::Mp3),
            _ => None,
        }
    }
}

/// What [`check_sound`] found. Levels are in dB relative to full scale; `lufs` is `None` for
/// a file with no sound above the gate.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SoundCheck {
    pub format: SoundFormat,
    pub sample_rate: u32,
    /// 1 when both channels carry the same samples (a mono file), else 2.
    pub channels: u8,
    pub frames: usize,
    pub seconds: f64,
    /// Loudest sample, dBFS (`None` for pure silence).
    pub peak_db: Option<f64>,
    /// Samples at full scale.
    pub clipped: usize,
    /// Integrated loudness (ITU-R BS.1770 K-weighting, gated), LUFS. A mono file counts as
    /// one channel.
    pub lufs: Option<f64>,
    pub lead_silence_s: f64,
    pub tail_silence_s: f64,
    /// Jump between the last and first sample over the file's usual step (1 = as smooth as
    /// the rest of the file).
    pub loop_ratio: f64,
    /// Gain in dB that brings the file to the target loudness without its peak passing
    /// [`PEAK_CEILING_DB`]; `None` for silence.
    pub gain_db: Option<f64>,
    /// `loudness` or `peak`: what set `gain_db`.
    pub gain_limit: Option<&'static str>,
    /// Stable problem codes: `clipped`, `peak_hot`, `silence_lead`, `silence_tail`,
    /// `loop_click` (only when `looping`), `silent`, `short_loop` (a loop under 0.1 s).
    pub flags: Vec<&'static str>,
}

fn db(x: f64) -> f64 {
    20.0 * libm::log10(x)
}

fn round(x: f64, places: i32) -> f64 {
    let k = libm::pow(10.0, f64::from(places));
    libm::round(x * k) / k
}

/// A second-order filter section (direct form I, f64 state).
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl Biquad {
    fn step(&mut self, v: f64) -> f64 {
        let out = self.b[0] * v + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [v, self.x[0]];
        self.y = [out, self.y[0]];
        out
    }
}

/// The two K-weighting stages of BS.1770 for `rate` (a high shelf and a high pass).
fn k_weighting(rate: f64) -> [Biquad; 2] {
    let (f0, gain, q) = (
        1_681.974_450_955_533,
        3.999_843_853_973_347,
        0.707_175_236_955_419_6,
    );
    let k = libm::tan(std::f64::consts::PI * f0 / rate);
    let vh = libm::pow(10.0, gain / 20.0);
    let vb = libm::pow(vh, 0.499_666_774_154_541_6);
    let a0 = 1.0 + k / q + k * k;
    let shelf = Biquad {
        b: [
            (vh + vb * k / q + k * k) / a0,
            2.0 * (k * k - vh) / a0,
            (vh - vb * k / q + k * k) / a0,
        ],
        a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        x: [0.0; 2],
        y: [0.0; 2],
    };
    let (f0, q) = (38.135_470_876_024_44, 0.500_327_037_323_877_3);
    let k = libm::tan(std::f64::consts::PI * f0 / rate);
    let a0 = 1.0 + k / q + k * k;
    let high_pass = Biquad {
        b: [1.0, -2.0, 1.0],
        a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        x: [0.0; 2],
        y: [0.0; 2],
    };
    [shelf, high_pass]
}

/// Gated integrated loudness in LUFS of one or two channels: 400 ms blocks every 100 ms, an
/// absolute gate at -70 LUFS, then a relative gate 10 LU under what remains. A file shorter
/// than one block is measured as a single block.
fn loudness(channels: &[Vec<f32>], rate: u32) -> Option<f64> {
    let len = channels.first()?.len();
    // Mean square of each K-weighted channel, summed per sample.
    let mut power = Vec::with_capacity(len);
    let mut filters: Vec<[Biquad; 2]> = channels.iter().map(|_| k_weighting(f64::from(rate))).collect();
    for i in 0..len {
        let mut sum = 0.0;
        for (c, f) in channels.iter().zip(filters.iter_mut()) {
            let shelved = f[0].step(f64::from(c[i]));
            let y = f[1].step(shelved);
            sum += y * y;
        }
        power.push(sum);
    }
    // Prefix sums make every block a subtraction.
    let mut prefix = Vec::with_capacity(len + 1);
    prefix.push(0.0);
    for p in &power {
        prefix.push(prefix.last().copied().unwrap_or(0.0) + p);
    }
    let block = ((f64::from(rate) * 0.4) as usize).max(1);
    let step = ((f64::from(rate) * 0.1) as usize).max(1);
    let mut blocks = Vec::new();
    if len <= block {
        blocks.push(prefix[len] / len.max(1) as f64);
    } else {
        let mut at = 0;
        while at + block <= len {
            blocks.push((prefix[at + block] - prefix[at]) / block as f64);
            at += step;
        }
    }
    let lufs = |ms: f64| -0.691 + 10.0 * libm::log10(ms);
    let kept: Vec<f64> = blocks
        .iter()
        .copied()
        .filter(|&m| m > 0.0 && lufs(m) > -70.0)
        .collect();
    if kept.is_empty() {
        return None;
    }
    let relative = lufs(kept.iter().sum::<f64>() / kept.len() as f64) - 10.0;
    let kept: Vec<f64> = kept.into_iter().filter(|&m| lufs(m) > relative).collect();
    if kept.is_empty() {
        return None;
    }
    Some(lufs(kept.iter().sum::<f64>() / kept.len() as f64))
}

/// Measures a sound file. `looping`: the file is meant to repeat, so a click where its end
/// meets its start is a problem. `target_lufs`: the loudness the suggested gain aims at
/// ([`TARGET_LUFS`] when `None`). Err when the bytes are not a sound the player can decode.
pub fn check_sound(bytes: &[u8], looping: bool, target_lufs: Option<f64>) -> Result<SoundCheck, String> {
    let format = SoundFormat::sniff(bytes).ok_or("not a WAV, OGG, FLAC or MP3 file")?;
    // One copy of the bytes for the decoder, which takes ownership of its reader.
    let data = StaticSoundData::from_cursor(std::io::Cursor::new(bytes.to_vec()))
        .map_err(|e| format!("cannot decode the {format:?} file: {e}"))?;
    let rate = data.sample_rate;
    let frames = &data.frames;
    let mono = frames.iter().all(|f| f.left == f.right);
    let left: Vec<f32> = frames.iter().map(|f| f.left).collect();
    let mut channels = vec![left];
    if !mono {
        channels.push(frames.iter().map(|f| f.right).collect());
    }

    let peak = frames
        .iter()
        .map(|f| f.left.abs().max(f.right.abs()))
        .fold(0.0_f32, f32::max);
    let clipped = channels
        .iter()
        .map(|c| c.iter().filter(|s| s.abs() >= FULL_SCALE).count())
        .sum();
    let silent_level = libm::pow(10.0, SILENCE_DB / 20.0) as f32;
    let loud = |i: usize| frames[i].left.abs().max(frames[i].right.abs()) >= silent_level;
    let n = frames.len();
    let lead = (0..n).find(|&i| loud(i)).unwrap_or(n);
    let tail = (0..n).rev().find(|&i| loud(i)).map_or(n, |i| n - 1 - i);
    let per_s = f64::from(rate).max(1.0);

    // The step between neighbours, its rms over the file, against the jump at the wrap.
    let step_rms = if n > 1 {
        let sum: f64 = channels
            .iter()
            .map(|c| {
                c.windows(2)
                    .map(|w| {
                        let d = f64::from(w[1] - w[0]);
                        d * d
                    })
                    .sum::<f64>()
            })
            .sum();
        libm::sqrt(sum / (channels.len() * (n - 1)) as f64)
    } else {
        0.0
    };
    let jump = channels
        .iter()
        .map(|c| match (c.first(), c.last()) {
            (Some(a), Some(b)) => f64::from((a - b).abs()),
            _ => 0.0,
        })
        .fold(0.0, f64::max);
    let loop_ratio = jump / step_rms.max(1e-4);

    let lufs = loudness(&channels, rate);
    let peak_db = (peak > 0.0).then(|| db(f64::from(peak)));
    let (gain_db, gain_limit) = match (lufs, peak_db) {
        (Some(l), Some(p)) => {
            let by_loudness = target_lufs.unwrap_or(TARGET_LUFS) - l;
            let by_peak = PEAK_CEILING_DB - p;
            if by_peak < by_loudness {
                (Some(by_peak), Some("peak"))
            } else {
                (Some(by_loudness), Some("loudness"))
            }
        }
        _ => (None, None),
    };

    let seconds = n as f64 / per_s;
    let mut flags = Vec::new();
    if peak == 0.0 {
        flags.push("silent");
    } else {
        if clipped >= 3 {
            flags.push("clipped");
        } else if peak_db.is_some_and(|p| p > PEAK_CEILING_DB) {
            flags.push("peak_hot");
        }
        if lead as f64 / per_s > SILENCE_FLAG_S {
            flags.push("silence_lead");
        }
        if tail as f64 / per_s > SILENCE_FLAG_S {
            flags.push("silence_tail");
        }
        if looping {
            if seconds < 0.1 {
                flags.push("short_loop");
            }
            if jump > CLICK_JUMP && loop_ratio > CLICK_RATIO {
                flags.push("loop_click");
            }
        }
    }
    Ok(SoundCheck {
        format,
        sample_rate: rate,
        channels: if mono { 1 } else { 2 },
        frames: n,
        seconds: round(seconds, 4),
        peak_db: peak_db.map(|v| round(v, 2)),
        clipped,
        lufs: lufs.map(|v| round(v, 2)),
        lead_silence_s: round(lead as f64 / per_s, 4),
        tail_silence_s: round(tail as f64 / per_s, 4),
        loop_ratio: round(loop_ratio, 2),
        gain_db: gain_db.map(|v| round(v, 2)),
        gain_limit,
        flags,
    })
}
