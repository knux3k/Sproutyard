//! A sound file as the player keeps it: decoded whole, or kept as its encoded bytes and
//! decoded while it plays (`"streaming": true` in `<file>.import.json`, decision 0509).
//!
//! Ownership, for a C reader: a [`Clip`] is cheap to copy. `Decoded` holds kira's
//! `StaticSoundData`, whose frames live in one reference-counted array (`Arc<[Frame]>`, a
//! refcounted pointer); `Streamed` holds the file's bytes in an `Arc<[u8]>` the same way. Each
//! play of a streamed clip gives kira a cursor over that shared array (no copy of the file);
//! kira's decoder thread reads through it while the sound plays and drops its reference when
//! the sound ends. The player's cache owns one reference per file.
//!
//! On WebAssembly kira has no streaming (it needs a decoder thread): there every file is
//! decoded whole and the streamed variants do not exist.

#[cfg(not(target_arch = "wasm32"))]
use kira::sound::FromFileError;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
#[cfg(not(target_arch = "wasm32"))]
use kira::sound::streaming::{StreamingSoundData, StreamingSoundHandle};
use kira::sound::{PlaybackPosition, PlaybackState};
use kira::track::TrackHandle;
use kira::{Panning, PlaybackRate, StartTime, Tween};
#[cfg(not(target_arch = "wasm32"))]
use std::io::Cursor;
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;

/// The sidecar's file name suffix (the format is `engine_assets::import_settings`).
const SIDECAR: &str = ".import.json";
/// Largest sidecar read, as the asset loaders read it.
const SIDECAR_MAX: usize = 16 * 1024;

/// A loaded sound.
#[derive(Clone)]
pub enum Clip {
    /// Decoded before it plays: every frame in memory. Boxed: kira's settings make the
    /// value about 400 bytes, sixteen times the streamed variant.
    Decoded(Box<StaticSoundData>),
    /// Decoded while it plays, from the encoded file kept in memory.
    #[cfg(not(target_arch = "wasm32"))]
    Streamed { bytes: Arc<[u8]>, seconds: f64 },
}

/// How one play starts.
pub struct Start {
    pub panning: f32,
    pub rate: f64,
    pub looping: bool,
    /// Seconds into the sound (0 = its start).
    pub at: f64,
    /// When to start; `None` is at once.
    pub when: Option<StartTime>,
}

/// A playing clip.
pub enum ClipHandle {
    Decoded(StaticSoundHandle),
    #[cfg(not(target_arch = "wasm32"))]
    Streamed(StreamingSoundHandle<FromFileError>),
}

impl Clip {
    /// Length in seconds at rate 1.
    pub fn seconds(&self) -> f64 {
        match self {
            Clip::Decoded(d) => d.duration().as_secs_f64(),
            #[cfg(not(target_arch = "wasm32"))]
            Clip::Streamed { seconds, .. } => *seconds,
        }
    }

    pub fn is_streamed(&self) -> bool {
        match self {
            Clip::Decoded(_) => false,
            #[cfg(not(target_arch = "wasm32"))]
            Clip::Streamed { .. } => true,
        }
    }

    /// Starts the clip on `track`.
    pub fn play(&self, track: &mut TrackHandle, s: &Start, name: &str) -> Result<ClipHandle, String> {
        let cant = |e: &dyn std::fmt::Display| format!("cannot play {name}: {e}");
        match self {
            Clip::Decoded(d) => {
                // Copies the settings and one refcounted pointer to the frames.
                let mut data = StaticSoundData::clone(d)
                    .panning(Panning(s.panning))
                    .playback_rate(PlaybackRate(s.rate));
                if s.looping {
                    data = data.loop_region(..);
                }
                if s.at > 0.0 {
                    data = data.start_position(PlaybackPosition::Seconds(s.at));
                }
                if let Some(t) = s.when {
                    data = data.start_time(t);
                }
                track.play(data).map(ClipHandle::Decoded).map_err(|e| cant(&e))
            }
            #[cfg(not(target_arch = "wasm32"))]
            Clip::Streamed { bytes, .. } => {
                // A second refcounted pointer to the same bytes, not a copy of the file.
                let cursor = Cursor::new(SharedBytes(Arc::clone(bytes)));
                let mut data = StreamingSoundData::from_cursor(cursor)
                    .map_err(|e| cant(&e))?
                    .panning(Panning(s.panning))
                    .playback_rate(PlaybackRate(s.rate));
                if s.looping {
                    data = data.loop_region(..);
                }
                if s.at > 0.0 {
                    data = data.start_position(PlaybackPosition::Seconds(s.at));
                }
                if let Some(t) = s.when {
                    data = data.start_time(t);
                }
                track.play(data).map(ClipHandle::Streamed).map_err(|e| cant(&e))
            }
        }
    }
}

/// `Arc<[u8]>` as the `AsRef<[u8]>` a cursor reads.
#[cfg(not(target_arch = "wasm32"))]
struct SharedBytes(Arc<[u8]>);

#[cfg(not(target_arch = "wasm32"))]
impl AsRef<[u8]> for SharedBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl ClipHandle {
    pub fn set_panning(&mut self, p: Panning, t: Tween) {
        match self {
            ClipHandle::Decoded(h) => h.set_panning(p, t),
            #[cfg(not(target_arch = "wasm32"))]
            ClipHandle::Streamed(h) => h.set_panning(p, t),
        }
    }

    pub fn set_playback_rate(&mut self, r: PlaybackRate, t: Tween) {
        match self {
            ClipHandle::Decoded(h) => h.set_playback_rate(r, t),
            #[cfg(not(target_arch = "wasm32"))]
            ClipHandle::Streamed(h) => h.set_playback_rate(r, t),
        }
    }

    pub fn stop(&mut self, t: Tween) {
        match self {
            ClipHandle::Decoded(h) => h.stop(t),
            #[cfg(not(target_arch = "wasm32"))]
            ClipHandle::Streamed(h) => h.stop(t),
        }
    }

    pub fn state(&self) -> PlaybackState {
        match self {
            ClipHandle::Decoded(h) => h.state(),
            #[cfg(not(target_arch = "wasm32"))]
            ClipHandle::Streamed(h) => h.state(),
        }
    }

    pub fn is_streamed(&self) -> bool {
        match self {
            ClipHandle::Decoded(_) => false,
            #[cfg(not(target_arch = "wasm32"))]
            ClipHandle::Streamed(_) => true,
        }
    }

    /// A decode error the streaming thread met since the last call, if any.
    pub fn take_error(&mut self) -> Option<String> {
        match self {
            ClipHandle::Decoded(_) => None,
            #[cfg(not(target_arch = "wasm32"))]
            ClipHandle::Streamed(h) => h.pop_error().map(|e| e.to_string()),
        }
    }
}

/// Whether `<file>.import.json` asks for streaming. No sidecar is `false`; a sidecar that
/// cannot be read, or whose `streaming` is not a boolean, is an error naming it. Only this
/// field is read here: `asset_check` checks the whole file (decision 0551), and the audio
/// module stays free of the image and model loaders that own the full format.
pub fn wants_streaming(file: &Path) -> Result<bool, String> {
    let mut name = file.as_os_str().to_os_string();
    name.push(SIDECAR);
    let side = Path::new(&name);
    if !engine_host::files::exists(side) {
        return Ok(false);
    }
    let bytes = engine_host::files::read(side).map_err(|e| format!("cannot read {}: {e}", side.display()))?;
    if bytes.len() > SIDECAR_MAX {
        return Err(format!("{} is larger than {SIDECAR_MAX} bytes", side.display()));
    }
    let v: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("import settings {}: {e}", side.display()))?;
    match v.get("streaming") {
        None | Some(serde_json::Value::Null) => Ok(false),
        Some(serde_json::Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!(
            "import settings {}: `streaming` must be true or false",
            side.display()
        )),
    }
}

/// Keeps `bytes` encoded and decoded while playing. The header is read once here, so a file
/// kira cannot decode is refused when loaded, not when it first plays.
#[cfg(not(target_arch = "wasm32"))]
pub fn streamed(bytes: Vec<u8>, name: &str) -> Result<Clip, String> {
    let bytes: Arc<[u8]> = bytes.into();
    let probe = StreamingSoundData::from_cursor(Cursor::new(SharedBytes(Arc::clone(&bytes))))
        .map_err(|e| format!("cannot load sound {name}: {e}"))?;
    let seconds = probe.duration().as_secs_f64();
    Ok(Clip::Streamed { bytes, seconds })
}
