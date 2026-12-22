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
#[cfg(not(target_arch = "wasm32"))]
use kira::sound::{EndPosition, Region};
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
    Streamed {
        bytes: Arc<[u8]>,
        /// Frames the file really holds, and hertz.
        frames: usize,
        rate: u32,
    },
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
            Clip::Streamed { frames, rate, .. } => *frames as f64 / f64::from(*rate),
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
            Clip::Streamed { bytes, frames, .. } => {
                // A second refcounted pointer to the same bytes, not a copy of the file.
                let cursor = Cursor::new(SharedBytes(Arc::clone(bytes)));
                let mut data = StreamingSoundData::from_cursor(cursor)
                    .map_err(|e| cant(&e))?
                    // The decoder waits for ever for frames a header promises and a cut file
                    // lacks, so it is told the counted end.
                    .slice(Region {
                        start: PlaybackPosition::Samples(0),
                        end: EndPosition::Custom(PlaybackPosition::Samples(*frames)),
                    })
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

/// Refuses a sound that cannot play: looping no frames never ends, and a rate of 0 has no
/// length in seconds.
pub(crate) fn playable(frames: usize, rate: u32) -> Result<(), String> {
    match (frames, rate) {
        (0, _) => Err("the file holds no sound (0 frames)".into()),
        (_, 0) => Err("the file says 0 samples per second".into()),
        _ => Ok(()),
    }
}

/// What [`count_frames`] finds in a file.
#[cfg(not(target_arch = "wasm32"))]
struct Counted {
    frames: u64,
    rate: u32,
    /// Its time does not start at 0: a piece of a longer stream.
    late: bool,
}

/// Frames `bytes` really hold, and the sample rate, from walking the packets (nothing is
/// decoded). What a header or a last page promises is wrong for a file that was cut out of a
/// longer one, lost a part, or carries only an estimate.
#[cfg(not(target_arch = "wasm32"))]
fn count_frames(bytes: &Arc<[u8]>) -> Result<Counted, String> {
    use symphonia::core::codecs::{CodecParameters, audio::well_known::CODEC_ID_MP3};
    use symphonia::core::{formats::TrackType, io::MediaSourceStream};
    let source = Box::new(Cursor::new(SharedBytes(Arc::clone(bytes))));
    let mut reader = symphonia::default::get_probe()
        .probe(
            &Default::default(),
            MediaSourceStream::new(source, Default::default()),
            Default::default(),
            Default::default(),
        )
        .map_err(|e| e.to_string())?;
    let track = reader
        .default_track(TrackType::Audio)
        .ok_or("the file has no sound track")?;
    let (rate, mp3) = match track.codec_params.as_ref() {
        Some(CodecParameters::Audio(p)) => (p.sample_rate.unwrap_or(0), p.codec == CODEC_ID_MP3),
        _ => (0, false),
    };
    let (id, promised) = (track.id, track.num_frames.unwrap_or(u64::MAX));
    let mut frames = 0u64;
    let mut late = None;
    // A read error is where playing stops too: what came before it is the sound.
    while let Ok(Some(packet)) = reader.next_packet() {
        if packet.track_id == id {
            late.get_or_insert(packet.pts.get() > 0);
            // The decoder drops an encoder's padding. Only the MP3 reader leaves it in `dur`.
            let padding = match mp3 {
                true => packet.trim_start.get() + packet.trim_end.get(),
                false => 0,
            };
            frames += packet.dur.get().saturating_sub(padding);
        }
    }
    Ok(Counted {
        frames: frames.min(promised),
        rate,
        late: late.unwrap_or(false),
    })
}

/// Keeps `bytes` encoded and decoded while playing. The header is read once here, so a file
/// kira cannot decode is refused when loaded, not when it first plays; its packets are walked
/// once for the true length.
#[cfg(not(target_arch = "wasm32"))]
pub fn streamed(bytes: Vec<u8>, name: &str) -> Result<Clip, String> {
    let bytes: Arc<[u8]> = bytes.into();
    let cant = |e: String| format!("cannot load sound {name}: {e}");
    StreamingSoundData::from_cursor(Cursor::new(SharedBytes(Arc::clone(&bytes))))
        .map_err(|e| cant(e.to_string()))?;
    let Counted { frames, rate, late } = count_frames(&bytes).map_err(cant)?;
    let frames = usize::try_from(frames).map_err(|e| cant(e.to_string()))?;
    playable(frames, rate).map_err(cant)?;
    if late {
        // The streaming decoder would look for frame 0 for ever. Decoded whole, the frames
        // count from 0 whatever the file says.
        let data = StaticSoundData::from_cursor(Cursor::new(SharedBytes(bytes)));
        return data
            .map(|d| Clip::Decoded(Box::new(d)))
            .map_err(|e| cant(e.to_string()));
    }
    Ok(Clip::Streamed { bytes, frames, rate })
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use kira::backend::mock::{MockBackend, MockBackendSettings};
    use kira::{AudioManager, AudioManagerSettings};
    use std::time::{Duration, Instant};

    const MP3: &[u8] = include_bytes!("../tests/fixtures/tone.mp3");

    /// Plays `clip` until it stops; `None` when it still plays after five seconds.
    fn play_out(clip: &Clip) -> Option<()> {
        let mut manager = AudioManager::<MockBackend>::new(AudioManagerSettings {
            backend_settings: MockBackendSettings { sample_rate: 22_050 },
            ..Default::default()
        })
        .unwrap();
        let mut track = manager.add_sub_track(kira::track::TrackBuilder::new()).unwrap();
        let start = Start {
            panning: 0.0,
            rate: 1.0,
            looping: false,
            at: 0.0,
            when: None,
        };
        let ClipHandle::Streamed(handle) = clip.play(&mut track, &start, "tone").unwrap() else {
            panic!("the clip streams");
        };
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(5) {
            manager.backend_mut().on_start_processing();
            for _ in 0..200 {
                manager.backend_mut().process();
            }
            if handle.state() == PlaybackState::Stopped {
                return Some(());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        None
    }

    #[test]
    fn a_whole_streamed_file_keeps_its_length_and_ends() {
        let clip = streamed(MP3.to_vec(), "tone.mp3").unwrap();
        assert!((clip.seconds() - 0.25).abs() < 0.001, "{}", clip.seconds());
        assert_eq!(play_out(&clip), Some(()));
    }

    /// The count from the packets is what a full decode gives, in every format.
    #[test]
    fn counted_frames_are_the_decoded_ones() {
        let wav = crate::wav_bytes(&[0.1; 3000], 44_100);
        for (name, bytes) in [
            ("tone.mp3", MP3),
            ("tone.ogg", include_bytes!("../tests/fixtures/tone.ogg")),
            ("tone.flac", include_bytes!("../tests/fixtures/tone.flac")),
            ("tone.wav", &wav),
        ] {
            let decoded = StaticSoundData::from_cursor(Cursor::new(bytes.to_vec())).unwrap();
            let bytes: Arc<[u8]> = bytes.into();
            let counted = count_frames(&bytes).unwrap();
            assert!(!counted.late, "{name}");
            assert_eq!(counted.frames as usize, decoded.frames.len(), "{name}");
        }
    }

    /// The checksum of an Ogg page whose checksum field is zero.
    fn ogg_checksum(page: &[u8]) -> u32 {
        page.iter().fold(0, |sum, &byte| {
            (0..8).fold(sum ^ (u32::from(byte) << 24), |s, _| {
                (s << 1) ^ if s >> 31 == 1 { 0x04c1_1db7 } else { 0 }
            })
        })
    }

    /// Cut out of a longer stream, as a recording of one is: the last page counts from a start
    /// the file does not hold.
    #[test]
    fn an_ogg_that_counts_from_elsewhere_is_decoded_whole() {
        let mut ogg = include_bytes!("../tests/fixtures/tone.ogg").to_vec();
        let whole = streamed(ogg.clone(), "tone.ogg").unwrap().seconds();
        let last = (0..ogg.len() - 4).rfind(|&i| &ogg[i..i + 4] == b"OggS").unwrap();
        let page = &mut ogg[last..];
        let end = u64::from_le_bytes(page[6..14].try_into().unwrap()) + 100_000;
        page[6..14].copy_from_slice(&end.to_le_bytes());
        page[22..26].fill(0);
        let sum = ogg_checksum(page);
        page[22..26].copy_from_slice(&sum.to_le_bytes());
        let clip = streamed(ogg, "part.ogg").unwrap();
        assert!(clip.seconds() < whole + 0.1, "{} of {whole}", clip.seconds());
        assert!(matches!(clip, Clip::Decoded(_)), "streamed, it never ends");
    }

    /// Its header still promises the whole tone.
    #[test]
    fn a_streamed_mp3_that_was_cut_ends_where_its_data_does() {
        let clip = streamed(MP3[..MP3.len() / 2].to_vec(), "cut.mp3").unwrap();
        assert!(
            (clip.seconds() - 1775.0 / 22_050.0).abs() < 1e-6,
            "{}",
            clip.seconds()
        );
        assert_eq!(
            play_out(&clip),
            Some(()),
            "the decoder waits for frames that never come"
        );
    }

    #[test]
    fn a_sound_with_nothing_in_it_is_refused() {
        let empty = crate::wav_bytes(&[], 44_100);
        assert!(streamed(empty.clone(), "empty.wav").is_err());
        let dir = engine_host::temp_dir("empty-sound").unwrap();
        std::fs::write(dir.path().join("empty.wav"), empty).unwrap();
        assert!(crate::load_sound("empty.wav", dir.path()).is_err());
        assert!(
            crate::SoundBank::default()
                .insert("none", 44_100, Arc::from([]))
                .is_err()
        );
        assert!(playable(10, 0).is_err());
    }
}
