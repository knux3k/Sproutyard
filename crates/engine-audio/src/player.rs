//! Windowed-mode playback through kira. The simulation decides what starts (the `sound`
//! log); the player keeps one voice per playing sound and, every frame, re-hears it from the
//! current listener (or a tracked head pose) so sounds follow moving sources and turning
//! heads between fixed ticks. Music stems start on one clock tick, so they stay in sync.
//!
//! Only what is heard is played (decision 0506): every frame the voices are ranked by how
//! loud they are at the listener; the loudest up to the limit are real kira voices, the rest
//! keep time silently and start mid-sound when they rank in (`voices.rs`).

use crate::clip::{self, Clip, ClipHandle, Start};
use crate::cues::MusicBar;
use crate::fx::{FxBuilder, FxHandle};
use crate::head::{Cues, HeadBuilder, HeadHandle, SoundDirection, SoundHead};
use crate::mixer::{AudioMix, BusLevel, Mixer, SoundBus};
use crate::music::Music;
use crate::space::{
    MAX_OCCLUSION_RAYS, OCCLUSION_GLIDE, SoundOcclusion, Space, SpaceSend, occlude, wall_between,
};
use crate::synth_host::SynthHost;
use crate::voices::{Candidate, FAR_EVERY, FAR_SHARE, Ranker, SoundCounts, SoundField, advance};
use crate::{
    AudioSource, Ear, Heard, HearingCell, OPEN_HZ, SoundBank, SoundPitch, SoundSpatial, SynthOutbox,
    head_cues, hear, listener_ear, load_clip, place,
};
use bevy_ecs::prelude::*;
use engine_core::builtin::Position;
use engine_core::frame::{CellPoint, CellPosition};
use engine_core::module::EventLog;
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use kira::backend::{Backend, DefaultBackend};
use kira::clock::{ClockHandle, ClockSpeed, ClockTime};
use kira::sound::PlaybackState;
use kira::sound::static_sound::StaticSoundData;
use kira::track::{TrackBuilder, TrackHandle};
use kira::{AudioManager, AudioManagerSettings, Capacities, Panning, PlaybackRate, StartTime, Tween};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Most real voices at once by default (bounded, MEMORY-AND-CRASHES.md). Past it the
/// quietest voices keep time silently (decision 0506); a point one-shot that ranks out
/// stops, as the steal of decision 0498 did.
pub const MAX_VOICES: usize = 48;
/// Most voices kept at all, real or silent (bounded): sounds past it are dropped.
pub const MAX_KEPT: usize = 65_536;
/// Most voices of one sound at once by default.
pub const MAX_PER_SOUND: usize = 12;
/// Sounds that get their own steal counts in [`VoiceStats`] (bounded).
const MAX_COUNTED_SOUNDS: usize = 32;
/// Most `Music` entities playing at once (kira has 8 clocks).
const MAX_MUSIC: usize = 4;
/// Sound names whose failure is remembered; past it the list starts again.
const MAX_FAILED: usize = 256;
/// Parameter changes glide over this long, so per-frame updates do not crackle.
const GLIDE: Duration = Duration::from_millis(30);
/// Tracks the player may hold: one per voice and per music stem (decision 0495).
const TRACKS: usize = 256;
/// Tracks of voices that went silent, kept to wake the next voice on the same bus without
/// making a track (decision 0506; making one is most of the cost of waking a voice).
const MAX_SPARES: usize = 32;

fn glide() -> Tween {
    Tween {
        duration: GLIDE,
        ..Default::default()
    }
}

/// Stops a sound once its track's gain has glided to zero over `seconds` (at least the usual
/// short glide): an instant stop after the fade, so kira never fades in decibels (see
/// `fx.rs`) and nothing clicks.
fn stop_after_fade(fx: &FxHandle, handle: &mut ClipHandle, seconds: f32) {
    let fade = Duration::from_secs_f32(seconds.clamp(0.0, 60.0)).max(GLIDE);
    fx.set_glide(fade.as_secs_f32());
    fx.set_gain(0.0);
    handle.stop(Tween {
        start_time: StartTime::Delayed(fade + Duration::from_millis(5)),
        duration: Duration::ZERO,
        ..Default::default()
    });
}

/// Counts a steal or a drop of `sound` (the first [`MAX_COUNTED_SOUNDS`] sounds only).
fn count_sound(per_sound: &mut BTreeMap<String, (u64, u64)>, sound: &str, stolen: bool) {
    if per_sound.len() >= MAX_COUNTED_SOUNDS && !per_sound.contains_key(sound) {
        return;
    }
    let c = per_sound.entry(sound.to_string()).or_default();
    if stolen {
        c.0 += 1;
    } else {
        c.1 += 1;
    }
}

/// What a followed voice reads of its entity each frame, with component ids resolved once
/// (a `world.get` per component looks its type up again; at 5,000 voices that is most of the
/// frame).
type FollowQuery = QueryState<(
    &'static SceneId,
    Has<engine_core::active::Off>,
    Option<&'static AudioSource>,
    Option<&'static Transform>,
    Option<&'static Position>,
    Option<&'static SoundSpatial>,
    Option<&'static SoundPitch>,
    Option<&'static SoundOcclusion>,
    Option<&'static CellPosition>,
)>;

/// A followed entity as read this frame (owned copies of a few numbers).
struct Followed {
    pos: [f32; 3],
    /// Its `AudioSource`'s volume, when it has one playing the voice's sound.
    volume: Option<f32>,
    spatial: Option<SoundSpatial>,
    /// Its `SoundPitch` rate (1 without one).
    rate: f32,
    occlusion: Option<SoundOcclusion>,
}

/// The entity voice `v` follows, if it is still there and on: the one it had, else the one
/// with its scene id (the scene is searched once per frame at most, through `ids`).
fn follow(
    q: &mut FollowQuery,
    world: &World,
    v: &mut Voice,
    ids: &mut Option<BTreeMap<u64, Entity>>,
) -> Option<Followed> {
    let id = v.id?;
    let mut read = |e: Entity| {
        let (sid, off, source, t, p, spatial, pitch, occlusion, cell) = q.get(world, e).ok()?;
        if sid.0 != id || off {
            return None;
        }
        let t = t.copied().unwrap_or_default();
        Some(Followed {
            // In the listener's cell, as `place` puts the first hearing (decision 0379).
            pos: crate::in_hearing_cell(
                world,
                cell.map_or([0; 3], CellPosition::cell),
                p.map_or([t.translation.x, t.translation.y, t.translation.z], |p| {
                    [p.x, p.y, p.z]
                }),
            ),
            volume: source.filter(|s| s.sound == v.sound).map(|s| s.volume),
            spatial: spatial.copied(),
            rate: pitch.map_or(1.0, |p| p.rate),
            occlusion: occlusion.copied(),
        })
    };
    if let Some(e) = v.entity
        && let Some(f) = read(e)
    {
        return Some(f);
    }
    let map = ids.get_or_insert_with(|| {
        world
            .try_query::<(Entity, &SceneId)>()
            .map(|mut q| q.iter(world).map(|(e, s)| (s.0, e)).collect())
            .unwrap_or_default()
    });
    let e = map.get(&id).copied()?;
    let f = read(e)?;
    v.entity = Some(e);
    Some(f)
}

/// The default output device's stream configuration with a fixed buffer of `frames` (clamped
/// to the device's range); `None` when there is no device to ask.
fn device_config(frames: u32) -> Option<kira::backend::cpal::cpal::StreamConfig> {
    use kira::backend::cpal::cpal::{
        self, SupportedBufferSize,
        traits::{DeviceTrait, HostTrait},
    };
    let device = cpal::default_host().default_output_device()?;
    let supported = device.default_output_config().ok()?;
    let frames = match supported.buffer_size() {
        SupportedBufferSize::Range { min, max } => frames.clamp(*min, *max),
        SupportedBufferSize::Unknown => frames,
    };
    let mut config = supported.config();
    config.buffer_size = cpal::BufferSize::Fixed(frames);
    Some(config)
}

/// The manager settings both backends share: room for a track per voice and stem.
pub(crate) fn settings<B: Backend>(backend_settings: B::Settings) -> AudioManagerSettings<B> {
    AudioManagerSettings {
        capacities: Capacities {
            sub_track_capacity: TRACKS,
            ..Capacities::default()
        },
        main_track_builder: Default::default(),
        internal_buffer_size: 128,
        backend_settings,
    }
}

/// A bank sound as kira data: each mono sample on both channels (one copy, at conversion).
pub(crate) fn bank_data(sound: &crate::BankSound) -> StaticSoundData {
    let frames: Arc<[kira::Frame]> = sound.samples.iter().map(|v| kira::Frame::from_mono(*v)).collect();
    StaticSoundData {
        sample_rate: sound.rate,
        frames,
        settings: Default::default(),
        slice: None,
    }
}

/// How a voice follows the world after it starts.
#[derive(Clone, Copy)]
enum Follow {
    /// It stays as it started (a point sound).
    Fixed,
    /// It follows its entity's `AudioSource` (gain, pan, filter, pitch each frame).
    Source,
    /// It follows an entity that `playSound` named: `volume` and `pitch` as requested.
    Request { volume: f32, pitch: f32 },
    /// It is the loop of the entity's `SoundField` (decision 0507).
    Field,
}

/// A voice's kira side, while it sounds.
struct Real {
    handle: ClipHandle,
    /// The voice's own track: gain, and a low-pass for sources with `SoundSpatial`.
    fx: FxHandle,
    track: TrackHandle,
    /// The head stage, on a track made for a voice placed round the head (decision 0508).
    head: Option<HeadHandle>,
    /// The track sends to the space's reverb (decision 0499).
    space: bool,
}

/// The track of a voice that went silent, free for another once its sound has faded out.
struct Spare {
    real: Real,
    bus: usize,
    filtered: bool,
    head: bool,
    /// Its track sends to the space's reverb (decision 0499).
    space: bool,
}

struct Voice {
    /// Scene id of the entity it belongs to, if any.
    id: Option<u64>,
    /// The entity it follows as last found; checked against `id` every frame, so the scene
    /// is searched only when it went (decision 0506).
    entity: Option<Entity>,
    follow: Follow,
    /// How it was last heard: gain (to rank voices), pan, low-pass and playback rate.
    gain: f32,
    pan: f32,
    lowpass_hz: f32,
    rate: f32,
    /// Start order (the oldest has the lowest).
    born: u64,
    sound: String,
    looping: bool,
    filtered: bool,
    /// Its mixer bus (meaningful while the mixer is active).
    bus: usize,
    last_position: Option<[f32; 3]>,
    /// Seconds of the sound at rate 1.
    length: f64,
    /// While silent: seconds into the sound.
    at: f64,
    /// Added this frame: its clock has not run yet, and it starts at full gain as before.
    fresh: bool,
    /// Silent and heard far below the quietest real voice: heard every `FAR_EVERY` frames.
    far: bool,
    /// Ranked in by the last ranking.
    ranked_in: bool,
    /// The count its `SoundField` stands for now (fields only).
    count: u32,
    /// Placed round the head this frame: its cues (decision 0508); `None` while panned.
    cues: Option<Cues>,
    /// Its source's occlusion, while it has a `SoundOcclusion` (decision 0500).
    occlusion: Option<Occluded>,
    /// `Some` while it sounds; `None` while it keeps time silently.
    real: Option<Real>,
}

impl Voice {
    /// Takes a new hearing, and passes it to kira while the voice sounds.
    fn hear(&mut self, h: Heard, rate: f32) {
        self.gain = h.gain;
        // Round the head the sound starts centred; the head stage makes the two ears.
        self.pan = if self.cues.is_some() { 0.0 } else { h.pan };
        self.lowpass_hz = h.lowpass_hz;
        self.rate = rate.clamp(0.05, 8.0);
        if let Some(r) = self.real.as_mut() {
            r.fx.set_gain(h.gain);
            r.handle.set_panning(Panning(self.pan), glide());
            r.handle
                .set_playback_rate(PlaybackRate(f64::from(self.rate)), glide());
            if self.filtered {
                r.fx.set_cutoff(h.lowpass_hz);
            }
            if let (Some(head), Some(c)) = (r.head.as_ref(), self.cues.as_ref()) {
                head.set(c);
            }
        }
    }

    /// Places the voice round the head (`Some` cues, centred) or pans it (`None`). A real
    /// voice whose track is of the other kind fades out here; the ranking starts it again on
    /// a track of the right kind, gliding in where its clock is.
    fn place(&mut self, cues: Option<Cues>) {
        if cues.is_some() {
            self.pan = 0.0;
        }
        self.cues = cues;
        let differs = self
            .real
            .as_ref()
            .is_some_and(|r| r.head.is_some() != cues.is_some());
        if differs && let Some(mut r) = self.real.take() {
            stop_after_fade(&r.fx, &mut r.handle, 0.0);
            self.fresh = false;
        }
    }

    /// Velocity from the last position, then remembers `pos`.
    fn velocity(&mut self, pos: [f32; 3], dt: f32) -> [f32; 3] {
        let v = match (self.last_position, dt > 0.0) {
            (Some(l), true) => [(pos[0] - l[0]) / dt, (pos[1] - l[1]) / dt, (pos[2] - l[2]) / dt],
            _ => [0.0; 3],
        };
        self.last_position = Some(pos);
        v
    }
}

/// A voice's occlusion (decision 0500): how far it is behind a wall now, and where the last
/// ray says it should go.
#[derive(Clone, Copy)]
struct Occluded {
    amount: f32,
    target: f32,
    /// A ray has answered (the first answer is taken at once, so nothing pops loud).
    known: bool,
}

/// This frame's occlusion rays (at most [`MAX_OCCLUSION_RAYS`]).
struct Rays {
    left: usize,
    /// Frames between rays of one settled voice, so half the cap serves every voice in turn
    /// and the other half is free for new ones.
    every: u64,
    frame: u64,
    cast: u64,
    occluded: usize,
    /// The listener's own body (looked past; empty while nothing is occluded).
    own: Vec<u64>,
}

impl Rays {
    /// Occlusion of voice `v` (scene id `id`, entity `e`, at `pos`) this frame: casts its ray
    /// when due and the budget allows, glides toward the answer, and returns `h` occluded.
    #[allow(clippy::too_many_arguments)]
    fn apply(
        &mut self,
        v: &mut Voice,
        o: Option<SoundOcclusion>,
        w: &World,
        e: Entity,
        pos: [f32; 3],
        ear: Option<&Ear>,
        dt: f32,
        h: Heard,
    ) -> Heard {
        let (Some(o), Some(ear), Some(id)) = (o, ear, v.id) else {
            v.occlusion = None;
            return h;
        };
        let st = v.occlusion.get_or_insert(Occluded {
            amount: 0.0,
            target: 0.0,
            known: false,
        });
        let due = !st.known || (v.born + self.frame).is_multiple_of(self.every);
        if due && self.left > 0 {
            self.left -= 1;
            self.cast += 1;
            // No ray caster (no physics): nothing is ever behind a wall.
            st.target = match wall_between(w, e, id, pos, ear, &self.own) {
                Some(true) => 1.0,
                _ => 0.0,
            };
            if !st.known {
                st.known = true;
                st.amount = st.target;
            }
        }
        let step = if OCCLUSION_GLIDE > 0.0 {
            dt.max(0.0) / OCCLUSION_GLIDE
        } else {
            1.0
        };
        st.amount = if st.amount < st.target {
            (st.amount + step).min(st.target)
        } else {
            (st.amount - step).max(st.target)
        };
        if st.amount > 0.0 {
            self.occluded += 1;
        }
        occlude(h, &o, st.amount)
    }
}

struct Stem {
    handle: ClipHandle,
    fx: FxHandle,
    _track: TrackHandle,
}

struct MusicVoice {
    sounds: Vec<String>,
    bus: usize,
    stems: Vec<Stem>,
    _clock: ClockHandle,
}

/// Plays `sound` events and `Music`: through the default audio device in windowed mode, or
/// into memory for an offline mixdown (`B` = [`crate::MemoryBackend`], decision 0495). One
/// type parameter rather than two players, so the mixdown runs exactly the device's code.
pub struct Player<B: Backend = DefaultBackend> {
    manager: AudioManager<B>,
    cache: clip::Cache,
    /// Sounds that failed to load, with the message: not read again every frame until a hot
    /// reload touches the file, the language or the bank changes (at most [`MAX_FAILED`]).
    failed: BTreeMap<String, String>,
    /// Sound files whose sidecar asks for it are decoded while they play (decision 0509).
    /// Off for the offline mixdown: kira decodes a streamed sound on a thread of its own,
    /// which a render faster than real time would outrun, so the output would vary.
    stream_files: bool,
    /// The `engine_host::files::language_serial` the cached files were read under.
    language_serial: u64,
    base_dir: PathBuf,
    seen: u64,
    voices: Vec<Voice>,
    music: BTreeMap<u64, MusicVoice>,
    head: Option<([f32; 3], [f32; 4])>,
    last_ear: Option<[f32; 3]>,
    /// The listener's cell on the last frame: places are measured from it.
    last_cell: Option<HearingCell>,
    /// The `SoundBank` buffers already converted (by `bank:` name), to convert each once.
    bank_seen: BTreeMap<String, Arc<[f32]>>,
    bank_version: Option<u64>,
    /// The synth started for the world's `SynthOutbox` (decision 0221).
    synth: Option<SynthHost>,
    /// Generation of the last asset reload batch followed (decision 0540).
    reload_generation: Option<u64>,
    /// Buses, once the world has an `AudioMix` (decision 0496).
    mixer: Mixer,
    limits: VoiceLimits,
    stats: VoiceStats,
    /// Steal and drop counts per sound (the first [`MAX_COUNTED_SOUNDS`] sounds).
    per_sound: BTreeMap<String, (u64, u64)>,
    born: u64,
    /// The player's `master` volume on the main track while there are no buses (a scene
    /// without `AudioMix`; decision 0611). With buses the master bus carries it instead.
    main_volume: f32,
    /// Ranking scratch, kept so a frame allocates nothing (decision 0506).
    ranker: Ranker,
    /// Frames followed (staggers the far voices' hearing).
    frames: u64,
    /// Tracks of silenced voices, to wake others on (at most [`MAX_SPARES`]).
    spares: Vec<Spare>,
    /// Made on the first frame (and again for another world).
    follow_query: Option<(bevy_ecs::world::WorldId, FollowQuery)>,
    /// Panning or round the head (a player setting; decision 0508).
    direction: SoundDirection,
    /// Radius of the listener's `SoundHead` as last seen (for new head tracks).
    head_radius: f32,
    /// The reverb of the listener's space, once the world has a `ReverbZone` (decision 0499).
    space: Option<SpaceSend>,
    /// Voices with a `SoundOcclusion` last frame (spreads their rays; decision 0500).
    occluding: usize,
}

/// How many voices may sound at once (decision 0498).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceLimits {
    /// Most voices of one sound.
    pub per_sound: usize,
    /// Most voices in all.
    pub total: usize,
}

impl Default for VoiceLimits {
    fn default() -> Self {
        Self {
            per_sound: MAX_PER_SOUND,
            total: MAX_VOICES,
        }
    }
}

/// What the player did about the voice limits since it started.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct VoiceStats {
    /// Voices sounding now (real).
    pub playing: usize,
    /// The most voices sounding at once since the player started.
    pub peak: usize,
    /// Sounds taken on, real at once or silent.
    pub started: u64,
    /// Voices stopped for good to make room for a louder or newer sound.
    pub stolen: u64,
    /// Sounds not taken on: quieter than every voice of the same sound they could replace.
    pub dropped: u64,
    /// Voices keeping time silently now (decision 0506).
    pub silent: usize,
    /// Real voices that went silent because louder ones ranked above them.
    pub silenced: u64,
    /// Silent voices that ranked in and started mid-sound.
    pub woken: u64,
    /// `SoundField`s playing now, real or silent (decision 0507).
    pub fields: usize,
    /// Sources those fields stand for now (the sum of their counts).
    pub grouped: u64,
    /// Voices behind a wall now, even partly (decision 0500).
    #[serde(skip_serializing_if = "is_zero_usize")]
    pub occluded: usize,
    /// Occlusion rays cast since the player started (at most [`MAX_OCCLUSION_RAYS`] a frame).
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub rays: u64,
    /// Steals and drops per sound, for the first sounds that met a limit.
    pub by_sound: Vec<SoundSteal>,
}

fn is_zero_usize(n: &usize) -> bool {
    *n == 0
}

fn is_zero_u64(n: &u64) -> bool {
    *n == 0
}

/// Steal counts of one sound.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct SoundSteal {
    pub sound: String,
    pub stolen: u64,
    pub dropped: u64,
}

impl Player<DefaultBackend> {
    pub fn new(base_dir: PathBuf) -> Result<Self, String> {
        Self::with_buffer(base_dir, None)
    }

    /// Opens the device asking for a buffer of `buffer` frames (the `audio.buffer` setting,
    /// decision 0502): smaller is quicker to answer, larger survives a busy machine. The
    /// request is clamped to what the device supports, and a device that refuses it opens
    /// with its own default instead. `None` is the device default.
    pub fn with_buffer(base_dir: PathBuf, buffer: Option<u32>) -> Result<Self, String> {
        let asked = buffer.and_then(device_config);
        if let Some(config) = asked {
            let backend = kira::backend::cpal::CpalBackendSettings {
                config: Some(config),
                ..Default::default()
            };
            if let Ok(manager) = AudioManager::<DefaultBackend>::new(settings(backend)) {
                let mut p = Self::with_manager(manager, base_dir);
                p.stream_files = true;
                return Ok(p);
            }
        }
        let manager = AudioManager::<DefaultBackend>::new(settings(Default::default()))
            .map_err(|e| format!("cannot open the audio device: {e}"))?;
        let mut p = Self::with_manager(manager, base_dir);
        p.stream_files = true;
        Ok(p)
    }
}

impl<B: Backend> Player<B> {
    /// A player on an output the caller supplies: any kira [`Backend`], for example a console's
    /// audio service, a headless sink or a test double (PLT-5, decision 0595). The backend
    /// type is the audio-device seam; the player's code does not change. The backend's
    /// settings are whatever its own `Backend::Settings` asks for.
    pub fn with_backend(base_dir: PathBuf, backend_settings: B::Settings) -> Result<Self, String>
    where
        B::Error: std::fmt::Debug,
    {
        let manager = AudioManager::<B>::new(settings(backend_settings))
            .map_err(|e| format!("cannot start the audio output: {e:?}"))?;
        Ok(Self::with_manager(manager, base_dir))
    }

    pub(crate) fn with_manager(manager: AudioManager<B>, base_dir: PathBuf) -> Self {
        Self {
            manager,
            cache: clip::Cache::new(clip::CACHE_BYTES),
            failed: BTreeMap::new(),
            stream_files: false,
            language_serial: engine_host::files::language_serial(),
            base_dir,
            seen: 0,
            voices: Vec::new(),
            music: BTreeMap::new(),
            head: None,
            last_ear: None,
            last_cell: None,
            bank_seen: BTreeMap::new(),
            bank_version: None,
            synth: None,
            reload_generation: None,
            mixer: Mixer::default(),
            limits: VoiceLimits::default(),
            stats: VoiceStats::default(),
            per_sound: BTreeMap::new(),
            born: 0,
            main_volume: 1.0,
            ranker: Ranker::default(),
            frames: 0,
            spares: Vec::new(),
            follow_query: None,
            direction: SoundDirection::Auto,
            head_radius: SoundHead::default().radius,
            space: None,
            occluding: 0,
        }
    }

    /// Chooses panning or sound round the head (the `audio.direction` setting, decision
    /// 0508). Round the head needs a `SoundHead` on the listener; `Auto` uses it only while
    /// a headset reports the head ([`Player::set_head`]). Playing voices follow on the next
    /// frame.
    pub fn set_direction(&mut self, direction: SoundDirection) {
        self.direction = direction;
    }

    /// The head model in use this frame, if any.
    fn head_model(&self, world: &mut World) -> Option<SoundHead> {
        match self.direction {
            SoundDirection::Pan => None,
            SoundDirection::Auto if self.head.is_none() => None,
            SoundDirection::Auto | SoundDirection::Head => crate::listener_head(world),
        }
    }

    /// Changes the voice limits (a settings menu, a low-end device). Takes effect for sounds
    /// started from now on.
    pub fn set_voice_limits(&mut self, limits: VoiceLimits) {
        self.limits = limits;
    }

    /// Voice limit counters: voices playing, started, stolen and dropped.
    pub fn voice_stats(&self) -> VoiceStats {
        let mut s = self.stats.clone();
        s.playing = self.real_voices();
        s.silent = self.voices.len() - s.playing;
        let fields = self.voices.iter().filter(|v| matches!(v.follow, Follow::Field));
        (s.fields, s.grouped) = fields.fold((0, 0), |(n, sum), v| (n + 1, sum + u64::from(v.count)));
        s.by_sound = self
            .per_sound
            .iter()
            .map(|(sound, (stolen, dropped))| SoundSteal {
                sound: sound.clone(),
                stolen: *stolen,
                dropped: *dropped,
            })
            .collect();
        s
    }

    fn count(&mut self, sound: &str, stolen: bool) {
        if stolen {
            self.stats.stolen += 1;
        } else {
            self.stats.dropped += 1;
        }
        count_sound(&mut self.per_sound, sound, stolen);
    }

    /// Makes room for a new one-shot of `sound` at `gain` under the per-sound limit: stops
    /// the oldest, quietest one-shot of that sound, or returns false when the new sound is
    /// quieter than every one it could replace (it is then dropped). The total limit is the
    /// ranking's (decision 0506).
    fn make_room(&mut self, sound: &str, gain: f32) -> bool {
        let per_sound = self.limits.per_sound.max(1);
        loop {
            let same = self.voices.iter().filter(|v| v.sound == sound).count();
            if same < per_sound && self.voices.len() < MAX_KEPT {
                return true;
            }
            let victim = self
                .voices
                .iter()
                .enumerate()
                .filter(|(_, v)| !v.looping && (same < per_sound || v.sound == sound))
                .min_by(|(_, a), (_, b)| a.gain.total_cmp(&b.gain).then(a.born.cmp(&b.born)))
                .map(|(i, v)| (i, v.gain));
            match victim {
                Some((i, g)) if g <= gain => {
                    let v = self.voices.remove(i);
                    if let Some(mut r) = v.real {
                        stop_after_fade(&r.fx, &mut r.handle, 0.0);
                    }
                    self.count(&v.sound, true);
                }
                _ => {
                    self.count(sound, false);
                    return false;
                }
            }
        }
    }

    /// Fades out and forgets every voice of entity `id`.
    fn stop_voices(&mut self, id: u64, fade: f32) {
        self.voices.retain_mut(|v| {
            if v.id != Some(id) || matches!(v.follow, Follow::Field) {
                return true;
            }
            if let Some(r) = v.real.as_mut() {
                stop_after_fade(&r.fx, &mut r.handle, fade);
            }
            false
        });
    }

    fn real_voices(&self) -> usize {
        self.voices.iter().filter(|v| v.real.is_some()).count()
    }

    /// A player's own volume for a bus (settings menu; decision 0497). It multiplies in the
    /// player only and never reaches the simulation or its hash.
    pub fn set_bus_volume(&mut self, bus: &str, volume: f32) {
        self.mixer.set_user_volume(bus, volume);
    }

    /// Puts the player's `master` volume on the main track when there are no buses, and takes
    /// it off once there are (the master bus then applies it), so it never counts twice.
    fn follow_main_volume(&mut self) {
        let want = if self.mixer.active() {
            1.0
        } else {
            self.mixer.user_volume("master")
        };
        if want != self.main_volume {
            self.main_volume = want;
            let db = if want <= 0.0 {
                kira::Decibels::SILENCE
            } else {
                kira::Decibels(20.0 * want.log10())
            };
            self.manager.main_track().set_volume(db, kira::Tween::default());
        }
    }

    /// Every bus as last applied: gain, and how far its duck rule lowers it.
    pub fn buses(&self) -> Vec<BusLevel> {
        self.mixer.levels()
    }

    /// A sub-track for one voice: under its bus while the mixer is active, else on main.
    fn voice_track(&mut self, bus: Option<&str>, b: TrackBuilder) -> Result<(TrackHandle, usize), String> {
        if self.mixer.active() {
            let i = self.mixer.index(bus);
            return self.mixer.add_voice_track(i, b).map(|t| (t, i));
        }
        self.manager
            .add_sub_track(b)
            .map(|t| (t, 0))
            .map_err(|e| e.to_string())
    }

    pub(crate) fn backend_mut(&mut self) -> &mut B {
        self.manager.backend_mut()
    }

    /// Hears only `sound` events logged from now on (an offline render of a running session).
    pub(crate) fn skip_logged(&mut self, log: &EventLog) {
        self.seen = log.end();
    }

    /// The tracked head pose in world space (position, rotation x y z w), set every frame by
    /// a headset module. While set it replaces the `AudioListener` entity's pose (its
    /// `volume` still applies). `None` goes back to the entity.
    pub fn set_head(&mut self, head: Option<([f32; 3], [f32; 4])>) {
        self.head = head;
    }

    /// Decode sound files marked `"streaming": true` while they play (decision 0509). On for
    /// the device player; off by default for any other backend, whose clock may run faster
    /// than kira's decoder thread.
    pub fn set_stream_files(&mut self, on: bool) {
        if on != self.stream_files {
            self.stream_files = on;
            self.cache.clear();
            self.failed.clear();
        }
    }

    pub(crate) fn manager_mut(&mut self) -> &mut AudioManager<B> {
        &mut self.manager
    }

    /// Voices sounding now (real; silent voices are in [`Player::voice_stats`]).
    pub fn voices(&self) -> usize {
        self.real_voices()
    }

    fn data(&mut self, sound: &str) -> Result<Clip, String> {
        // A new language reads sound files again for their own versions (decision 0683).
        let serial = engine_host::files::language_serial();
        if serial != self.language_serial {
            self.language_serial = serial;
            self.cache
                .retain(|k| !engine_host::files::per_language_kind(Path::new(k)));
            self.failed.clear();
        }
        if let Some(d) = self.cache.get(sound) {
            return Ok(d.clone());
        }
        if let Some(m) = self.failed.get(sound) {
            return Err(m.clone()); // the caller reports it; the map keeps its own
        }
        let d = match load_clip(sound, &self.base_dir, self.stream_files) {
            Ok(d) => d,
            Err(m) => {
                if self.failed.len() >= MAX_FAILED {
                    self.failed.clear();
                }
                self.failed.insert(sound.to_string(), m.clone()); // kept and returned
                return Err(m);
            }
        };
        // The cache and the caller each hold a reference to the same frames or bytes.
        self.cache.insert(sound.to_string(), d.clone());
        Ok(d)
    }

    /// Plays every `sound` event added since the last call (without moving existing voices;
    /// see [`Player::update`]) and acts on `sound_stop` events, in log order, then ranks the
    /// voices. Problems are returned, not fatal.
    pub fn play_new(&mut self, log: &EventLog) -> Vec<String> {
        let mut problems = self.take_new(log);
        self.rank(&mut problems);
        problems
    }

    /// Takes on the new `sound` events as silent voices (the ranking starts them) and acts on
    /// `sound_stop` events, in log order.
    fn take_new(&mut self, log: &EventLog) -> Vec<String> {
        let mut problems = Vec::new();
        let new: Vec<(String, Option<u64>, serde_json::Value)> = log
            .since(self.seen)
            .filter(|e| e.kind == "sound" || e.kind == crate::oneshot::STOP)
            .map(|e| (e.kind.clone(), e.entity, e.detail.clone()))
            .collect();
        self.seen = log.end();
        for (kind, entity, detail) in new {
            if kind == crate::oneshot::STOP {
                if let Some(id) = detail["entity"].as_u64() {
                    self.stop_voices(id, detail["fade"].as_f64().unwrap_or(0.0) as f32);
                }
                continue;
            }
            let Some(sound) = detail["sound"].as_str() else {
                continue;
            };
            let length = match self.data(sound) {
                Ok(d) => d.seconds(),
                Err(m) => {
                    problems.push(m);
                    continue;
                }
            };
            let looping = detail["looping"] == true;
            let heard = Heard {
                gain: detail["gain"].as_f64().unwrap_or(1.0) as f32,
                pan: detail["pan"].as_f64().unwrap_or(0.0) as f32,
                lowpass_hz: detail["lowpass_hz"].as_f64().unwrap_or(OPEN_HZ as f64) as f32,
                pitch: detail["pitch"].as_f64().unwrap_or(1.0).clamp(0.05, 8.0) as f32,
            };
            // Looping sounds are the game's to manage; only one-shots meet the per-sound limit.
            if !looping && !self.make_room(sound, heard.gain) {
                continue;
            }
            if self.voices.len() >= MAX_KEPT {
                self.count(sound, false);
                continue;
            }
            let follow = match entity {
                None => Follow::Fixed,
                Some(_) if detail["request"] == true => Follow::Request {
                    volume: detail["volume"].as_f64().unwrap_or(1.0) as f32,
                    pitch: heard.pitch,
                },
                Some(_) => Follow::Source,
            };
            let bus = if self.mixer.active() {
                self.mixer.index(detail["bus"].as_str())
            } else {
                0
            };
            self.born += 1;
            self.stats.started += 1;
            self.voices.push(Voice {
                id: entity,
                entity: None,
                follow,
                gain: heard.gain,
                pan: heard.pan,
                lowpass_hz: heard.lowpass_hz,
                rate: heard.pitch,
                born: self.born,
                sound: sound.to_string(),
                looping,
                filtered: detail.get("lowpass_hz").is_some(),
                bus,
                last_position: None,
                length,
                at: 0.0,
                fresh: true,
                far: false,
                ranked_in: false,
                count: 0,
                cues: None,
                occlusion: None,
                real: None,
            });
        }
        problems
    }

    /// Starts a silent voice's sound where its clock says. A voice added this frame starts at
    /// its gain, as before decision 0506; one that kept time glides in from silence.
    fn start(&mut self, v: &mut Voice) -> Result<(), String> {
        let clip = self.data(&v.sound)?;
        let how = Start {
            panning: v.pan,
            rate: f64::from(v.rate),
            looping: v.looping,
            at: v.at,
            when: None,
        };
        let glide_in = !v.fresh;
        if glide_in
            && let Some(i) = self.spares.iter().position(|s| {
                s.bus == v.bus
                    && s.filtered == v.filtered
                    && s.head == v.cues.is_some()
                    && s.space == (v.filtered && self.space.is_some())
                    && s.real.handle.state() == PlaybackState::Stopped
            })
        {
            // A spare's gain has faded to zero: the new sound glides in from there.
            let Real {
                fx,
                mut track,
                head,
                space,
                ..
            } = self.spares.swap_remove(i).real;
            fx.set_glide(crate::fx::GLIDE_SECONDS);
            if v.filtered {
                fx.set_cutoff(v.lowpass_hz);
            }
            if let (Some(h), Some(c)) = (head.as_ref(), v.cues.as_ref()) {
                h.set(c);
            }
            let handle = clip.play(&mut track, &how, &v.sound)?;
            fx.set_gain(v.gain);
            self.stats.woken += 1;
            v.real = Some(Real {
                handle,
                fx,
                track,
                head,
                space,
            });
            return Ok(());
        }
        // Gain lives on the voice's track (fx.rs); the sound itself stays at 0 dB.
        let fx = FxBuilder::voice(
            if glide_in { 0.0 } else { v.gain },
            v.filtered.then_some(v.lowpass_hz),
        );
        let mut b = TrackBuilder::new().persist_until_sounds_finish(true);
        // A spatial voice rings in the listener's space (decision 0499), after its own gain
        // and filter, so a far or occluded source sends less.
        let space = match self.space.as_ref() {
            Some(s) if v.filtered => {
                b = b.with_send(&s.track, kira::Decibels::IDENTITY);
                true
            }
            _ => false,
        };
        let fx = b.add_effect(fx);
        // After the gain stage: the head model splits the centred sound into two ears.
        let head = v.cues.map(|cues| {
            b.add_effect(HeadBuilder {
                cues,
                radius: self.head_radius,
            })
        });
        let mut track = if self.mixer.active() {
            self.mixer.add_voice_track(v.bus, b)?
        } else {
            self.manager.add_sub_track(b).map_err(|e| e.to_string())?
        };
        let handle = clip.play(&mut track, &how, &v.sound)?;
        if glide_in {
            fx.set_gain(v.gain);
            self.stats.woken += 1;
        }
        v.real = Some(Real {
            handle,
            fx,
            track,
            head,
            space,
        });
        Ok(())
    }

    /// Ranks every voice by how loud it is at the listener and its bus (decision 0506): the
    /// loudest up to the limit sound, the rest keep time silently. A point one-shot that ranks
    /// out stops for good: it can never get louder.
    fn rank(&mut self, problems: &mut Vec<String>) {
        let bus_gain: Vec<f32> = self.mixer.rank_gains();
        let gain_of = |bus: usize| bus_gain.get(bus).copied().unwrap_or(1.0);
        self.ranker.rank(
            self.voices.iter().map(|v| Candidate {
                loudness: v.gain * gain_of(v.bus),
                born: v.born,
                real: v.real.is_some(),
            }),
            self.limits.total,
        );
        let far_below = self.ranker.threshold * FAR_SHARE;
        let mut voices = std::mem::take(&mut self.voices);
        let mut i = 0;
        voices.retain_mut(|v| {
            let ranked_in = self.ranker.ranked_in.get(i).copied().unwrap_or(true);
            i += 1;
            v.ranked_in = ranked_in;
            v.far = !ranked_in && v.gain * gain_of(v.bus) < far_below;
            if ranked_in {
                return true;
            }
            if matches!(v.follow, Follow::Fixed) && !v.looping {
                if let Some(mut r) = v.real.take() {
                    stop_after_fade(&r.fx, &mut r.handle, 0.0);
                }
                self.stats.stolen += 1;
                count_sound(&mut self.per_sound, &v.sound, true);
                return false;
            }
            if let Some(mut r) = v.real.take() {
                stop_after_fade(&r.fx, &mut r.handle, 0.0);
                self.stats.silenced += 1;
                if self.spares.len() < MAX_SPARES {
                    self.spares.push(Spare {
                        head: r.head.is_some(),
                        space: r.space,
                        real: r,
                        bus: v.bus,
                        filtered: v.filtered,
                    });
                }
            }
            true
        });
        let mut failed = Vec::new();
        for (j, v) in voices.iter_mut().enumerate() {
            if v.ranked_in
                && v.real.is_none()
                && let Err(e) = self.start(v)
            {
                failed.push(j);
                let e = format!("cannot play {}: {e}", v.sound);
                if !problems.contains(&e) {
                    problems.push(e);
                }
            }
            v.fresh = false;
        }
        for j in failed.into_iter().rev() {
            voices.remove(j);
        }
        self.voices = voices;
        self.stats.peak = self.stats.peak.max(self.real_voices());
    }

    /// Follows the world: re-hears every voice from the listener (or tracked head) now,
    /// stops looping voices whose entity or `AudioSource` is gone, and plays `Music`.
    /// `dt` is the real seconds since the last call (for Doppler velocities).
    pub fn update(&mut self, world: &mut World, dt: f32) -> Vec<String> {
        let mut problems = Vec::new();
        // A streamed sound decodes on kira's thread; a broken file is reported here, once.
        for v in &mut self.voices {
            if let Some(m) = v.real.as_mut().and_then(|r| r.handle.take_error()) {
                problems.push(format!("cannot stream {}: {m}", v.sound));
            }
        }
        let mut ear = listener_ear(world);
        if let Some((position, rotation)) = self.head {
            let volume = ear.map_or(1.0, |e| e.volume);
            let scale = ear.map_or(1.0, |e| e.scale);
            ear = Some(Ear {
                position,
                rotation,
                velocity: [0.0; 3],
                volume,
                scale,
            });
        }
        self.follow_cell(world);
        if let Some(e) = ear.as_mut() {
            if let Some(last) = self.last_ear
                && dt > 0.0
            {
                e.velocity = [
                    (e.position[0] - last[0]) / dt,
                    (e.position[1] - last[1]) / dt,
                    (e.position[2] - last[2]) / dt,
                ];
            }
            self.last_ear = Some(e.position);
        }
        let head = self.head_model(world).filter(|_| ear.is_some());
        if let Some(h) = head {
            self.head_radius = h.radius;
        }
        self.follow_space(world, ear.as_ref(), &mut problems);
        self.frames += 1;
        let frame = self.frames;
        // Scene ids to entities, built only when a voice's entity is not where it was.
        let mut ids: Option<BTreeMap<u64, Entity>> = None;
        let id = world.id();
        let q = match self.follow_query.as_mut() {
            Some((w, q)) if *w == id => q,
            _ => &mut self.follow_query.insert((id, QueryState::new(world))).1,
        };
        let own = if self.occluding > 0 || self.voices.iter().any(|v| v.fresh) {
            crate::space::listener_body(world)
        } else {
            Vec::new()
        };
        let w: &World = world;
        let mut voices = std::mem::take(&mut self.voices);
        let mixer = &self.mixer;
        let mut rays = Rays {
            left: MAX_OCCLUSION_RAYS,
            every: self.occluding.div_ceil(MAX_OCCLUSION_RAYS / 2).max(1) as u64,
            frame,
            cast: 0,
            occluded: 0,
            own,
        };
        let mut occluding = 0;
        voices.retain_mut(|v| {
            if v.real
                .as_ref()
                .is_some_and(|r| r.handle.state() == PlaybackState::Stopped)
            {
                return false;
            }
            // Every voice keeps its own clock, real or silent: kira's reported position lags by
            // a device buffer, so a voice going silent could not take it from there. A held
            // bus (the game's pause) holds its voices' clocks too.
            if !v.fresh && !mixer.held(v.bus) {
                match advance(v.at, v.rate, dt, v.length, v.looping) {
                    Some(at) => v.at = at,
                    // A real one-shot ends when kira says so.
                    None if v.real.is_some() => v.at = v.length,
                    None => return false,
                }
            }
            // Far silent voices are heard again every few frames, staggered (decision 0506).
            if v.real.is_none() && v.far && !(v.born + frame).is_multiple_of(FAR_EVERY) {
                return true;
            }
            match v.follow {
                Follow::Fixed | Follow::Field => {}
                Follow::Request { volume, pitch } => {
                    // A one-shot whose entity is gone finishes where it was.
                    if let Some(f) = follow(q, w, v, &mut ids) {
                        let velocity = v.velocity(f.pos, dt);
                        let h = hear(ear.as_ref(), f.pos, velocity, volume, f.spatial.as_ref());
                        occluding += usize::from(f.occlusion.is_some());
                        let h = match v.entity {
                            Some(e) => rays.apply(v, f.occlusion, w, e, f.pos, ear.as_ref(), dt, h),
                            None => h,
                        };
                        v.place(head.zip(ear.as_ref()).map(|(sh, e)| head_cues(e, f.pos, &sh)));
                        v.hear(h, h.pitch * pitch);
                    }
                }
                Follow::Source => {
                    // A voice whose entity went off stops like one whose entity is gone
                    // (decision 0342), and so does one whose `AudioSource` changed sound.
                    let found = follow(q, w, v, &mut ids).and_then(|f| f.volume.map(|vol| (f, vol)));
                    let Some((f, volume)) = found else {
                        if v.looping {
                            if let Some(r) = v.real.as_mut() {
                                stop_after_fade(&r.fx, &mut r.handle, 0.0);
                            }
                            return false;
                        }
                        // One-shots finish where they were.
                        return true;
                    };
                    let velocity = v.velocity(f.pos, dt);
                    let h = hear(ear.as_ref(), f.pos, velocity, volume, f.spatial.as_ref());
                    occluding += usize::from(f.occlusion.is_some());
                    let h = match v.entity {
                        Some(e) => rays.apply(v, f.occlusion, w, e, f.pos, ear.as_ref(), dt, h),
                        None => h,
                    };
                    v.place(head.zip(ear.as_ref()).map(|(sh, e)| head_cues(e, f.pos, &sh)));
                    v.hear(h, h.pitch * f.rate);
                }
            }
            true
        });
        self.voices = voices;
        // Far silent voices skipped this frame keep their place in the count.
        self.occluding = occluding.max(self.voices.iter().filter(|v| v.occlusion.is_some()).count());
        self.stats.rays += rays.cast;
        self.stats.occluded = rays.occluded;
        self.update_fields(world, ear.as_ref(), &mut problems);
        self.leave_stale_buses();
        self.rank(&mut problems);
        self.update_music(world, &mut problems);
        let sounding: Vec<usize> = self
            .voices
            .iter()
            .filter(|v| v.real.is_some())
            .map(|v| v.bus)
            .chain(self.music.values().map(|m| m.bus))
            .collect();
        self.mixer
            .update(&sounding, dt, engine_core::time::paused_now(world));
        self.drop_silent_buses(dt);
        problems
    }

    /// Voices on a bus the current mix no longer names (a scene change, decision 0888) go to
    /// `master` of the new mix: a sounding one fades out on the old bus and the ranking starts
    /// it again on the new one where its clock is. Music keeps its bus until it stops (its
    /// stems share one clock and cannot start again mid-piece in step).
    fn leave_stale_buses(&mut self) {
        let mixer = &self.mixer;
        for v in &mut self.voices {
            if !mixer.stale(v.bus) {
                continue;
            }
            v.bus = 0;
            v.fresh = false;
            if let Some(mut r) = v.real.take() {
                stop_after_fade(&r.fx, &mut r.handle, 0.0);
            }
        }
        self.spares.retain(|s| !mixer.stale(s.bus));
    }

    /// Drops the stale buses that fell silent, and renumbers what plays on the others.
    fn drop_silent_buses(&mut self, dt: f32) {
        let users: Vec<usize> = self
            .voices
            .iter()
            .map(|v| v.bus)
            .chain(self.music.values().map(|m| m.bus))
            .collect();
        let Some(map) = self.mixer.prune(&users, dt) else {
            return;
        };
        let to = |i: usize| map.get(i).copied().flatten();
        for v in &mut self.voices {
            v.bus = to(v.bus).unwrap_or(0);
        }
        for m in self.music.values_mut() {
            m.bus = to(m.bus).unwrap_or(0);
        }
        self.spares.retain_mut(|s| match to(s.bus) {
            Some(j) => {
                s.bus = j;
                true
            }
            None => false,
        });
    }

    /// When the listener went into another cell, moves what is remembered of the last frame
    /// into it: measured from the old cell it would read as a jump of a whole cell, and be
    /// heard as one (Doppler).
    fn follow_cell(&mut self, world: &World) {
        let now = world.get_resource::<HearingCell>().copied();
        if let (Some(old), Some(new)) = (self.last_cell, now)
            && old != new
        {
            let moved = |p: [f32; 3]| {
                CellPoint::new(old.cell, p).minus(&CellPoint::new(new.cell, [0.0; 3]), new.cell_m)
            };
            self.last_ear = self.last_ear.map(moved);
            for v in &mut self.voices {
                v.last_position = v.last_position.map(moved);
            }
        }
        self.last_cell = now;
    }

    /// Makes the space's reverb the first time the world has a `ReverbZone` and steers it to
    /// the zones around the listener (decision 0499). Without zones nothing is made, so a
    /// scene without them renders the same bytes as before.
    fn follow_space(&mut self, world: &mut World, ear: Option<&Ear>, problems: &mut Vec<String>) {
        let Some(space) = crate::space::space_at(world, ear) else {
            if let Some(s) = self.space.as_mut() {
                s.follow(Space {
                    zones: 0,
                    wet: 0.0,
                    ..s.now
                });
            }
            return;
        };
        if self.space.is_none() {
            match SpaceSend::new(&mut self.manager) {
                Ok(s) => self.space = Some(s),
                Err(e) => {
                    let e = format!("cannot make the reverb of a ReverbZone: {e}");
                    if !problems.contains(&e) {
                        problems.push(e);
                    }
                    return;
                }
            }
        }
        if let Some(s) = self.space.as_mut() {
            s.follow(space);
        }
    }

    /// The listener's space as last applied (`None` before the world had a `ReverbZone`).
    pub fn space(&self) -> Option<Space> {
        self.space.as_ref().map(|s| s.now)
    }

    /// Keeps one looping voice per `SoundField` (decision 0507) and hears each from its count:
    /// adds the voices of new fields, forgets those whose field went, changed sound or is off.
    fn update_fields(&mut self, world: &mut World, ear: Option<&Ear>, problems: &mut Vec<String>) {
        let has_fields = self.voices.iter().any(|v| matches!(v.follow, Follow::Field));
        let mut q = world.query_filtered::<(
            Entity,
            &SceneId,
            &SoundField,
            Option<&SoundSpatial>,
            Option<&SoundBus>,
        ), Without<engine_core::active::Off>>();
        if !has_fields && q.iter(world).next().is_none() {
            return;
        }
        let counts = world.get_resource::<SoundCounts>();
        // Owned copies of the few fields: the voices are changed while they are used.
        #[allow(clippy::type_complexity)]
        let fields: BTreeMap<u64, (Entity, SoundField, Option<SoundSpatial>, Option<String>)> = q
            .iter(world)
            .map(|(e, id, f, sp, b)| (id.0, (e, f.clone(), sp.copied(), b.map(|b| b.bus.clone()))))
            .collect();
        let mut seen = Vec::with_capacity(fields.len());
        self.voices.retain_mut(|v| {
            if !matches!(v.follow, Follow::Field) {
                return true;
            }
            let found =
                v.id.and_then(|id| fields.get(&id))
                    .filter(|(_, f, _, _)| f.sound == v.sound);
            let Some((e, f, spatial, _)) = found else {
                if let Some(r) = v.real.as_mut() {
                    stop_after_fade(&r.fx, &mut r.handle, 0.0);
                }
                return false;
            };
            let (pos, _) = place(world, *e);
            v.count = crate::voices::field_count(counts, f, pos);
            let h = crate::voices::field_heard(ear, f, v.count, pos, spatial.as_ref());
            v.hear(h, h.pitch);
            seen.extend(v.id);
            true
        });
        for (id, (e, f, spatial, bus)) in &fields {
            if seen.contains(id) {
                continue;
            }
            let length = match self.data(&f.sound) {
                Ok(d) => d.seconds(),
                Err(m) => {
                    if !problems.contains(&m) {
                        problems.push(m);
                    }
                    continue;
                }
            };
            if self.voices.len() >= MAX_KEPT {
                continue;
            }
            let (pos, _) = place(world, *e);
            let count = crate::voices::field_count(counts, f, pos);
            let h = crate::voices::field_heard(ear, f, count, pos, spatial.as_ref());
            let bus = if self.mixer.active() {
                self.mixer.index(bus.as_deref())
            } else {
                0
            };
            self.born += 1;
            self.stats.started += 1;
            self.voices.push(Voice {
                id: Some(*id),
                entity: Some(*e),
                follow: Follow::Field,
                gain: h.gain,
                pan: h.pan,
                lowpass_hz: h.lowpass_hz,
                rate: h.pitch,
                born: self.born,
                sound: f.sound.clone(),
                looping: true,
                filtered: spatial.is_some(),
                bus,
                last_position: None,
                length,
                at: 0.0,
                fresh: true,
                far: false,
                ranked_in: false,
                count,
                cues: None,
                occlusion: None,
                real: None,
            });
        }
    }

    /// The whole per-frame job of a windowed runner: converts new `SoundBank` sounds, plays
    /// new `sound` events, follows playing voices and music, and forwards the world's
    /// `SynthOutbox` to a synth it starts on first use. Problems are returned, not fatal.
    pub fn frame(&mut self, world: &mut World, dt: f32) -> Vec<String> {
        self.sync_bank(world);
        let mut problems = self.follow_reloads(world);
        self.mixer
            .sync(&mut self.manager, world.get_resource::<AudioMix>(), &mut problems);
        self.follow_main_volume();
        if let Some(log) = world.get_resource::<EventLog>() {
            problems.extend(self.take_new(log));
        }
        problems.extend(self.update(world, dt));
        self.drain_outbox(world, &mut problems);
        problems
    }

    /// Asset hot reload (decision 0540): decoded sound files that changed are decoded again
    /// once per reload batch; a file that fails keeps the old sound. Voices already playing
    /// finish with the sound they started with.
    fn follow_reloads(&mut self, world: &World) -> Vec<String> {
        let Some(batch) = world.get_resource::<engine_core::reload::AssetReloads>() else {
            return Vec::new();
        };
        if self.reload_generation == Some(batch.generation) {
            return Vec::new();
        }
        self.reload_generation = Some(batch.generation);
        let changes = batch.changes();
        // A file that failed is tried again when it changes.
        self.failed.retain(|k, _| !changes.touches(k));
        let keys: Vec<String> = self
            .cache
            .names()
            .filter(|k| changes.touches(k))
            .cloned()
            .collect();
        let mut problems = Vec::new();
        for key in keys {
            match load_clip(&key, &self.base_dir, self.stream_files) {
                Ok(d) => {
                    self.cache.insert(key, d);
                }
                Err(m) => problems.push(format!("{m} (the old sound stays in use)")),
            }
        }
        problems
    }

    /// Converts `SoundBank` buffers the player has not seen into kira data (mono to stereo
    /// frames, once per buffer) and forgets names the bank no longer has.
    fn sync_bank(&mut self, world: &World) {
        let Some(bank) = world.get_resource::<SoundBank>() else {
            return;
        };
        if self.bank_version == Some(bank.version()) {
            return;
        }
        self.bank_version = Some(bank.version());
        self.failed.retain(|k, _| !k.starts_with("bank:"));
        let gone: Vec<String> = self
            .bank_seen
            .keys()
            .filter(|k| k.strip_prefix("bank:").is_none_or(|n| !bank.contains(n)))
            .cloned()
            .collect();
        for k in gone {
            self.bank_seen.remove(&k);
            self.cache.remove(&k);
        }
        for (name, sound) in bank.iter() {
            let key = format!("bank:{name}");
            if self
                .bank_seen
                .get(&key)
                .is_some_and(|a| Arc::ptr_eq(a, &sound.samples))
            {
                continue;
            }
            self.cache
                .insert(key.clone(), Clip::Decoded(Box::new(bank_data(sound))));
            self.bank_seen.insert(key, Arc::clone(&sound.samples));
        }
    }

    fn drain_outbox(&mut self, world: &mut World, problems: &mut Vec<String>) {
        let Some(mut out) = world.get_resource_mut::<SynthOutbox>() else {
            return;
        };
        if self.synth.is_none() && !out.is_empty() {
            match self.start_synth(out.voices.clamp(1, 256)) {
                Ok(host) => self.synth = Some(host),
                Err(e) => {
                    problems.push(e);
                    out.take();
                    return;
                }
            }
        }
        let Some(host) = self.synth.as_mut() else {
            return;
        };
        for c in out.take() {
            if !host.handle.send(c) {
                out.refused += 1;
            }
        }
        host.handle.free_trash();
        out.live = true;
        out.rate = host.handle.stats().rate();
        out.now = host.handle.now();
    }

    fn update_music(&mut self, world: &mut World, problems: &mut Vec<String>) {
        let dt = f64::from(
            world
                .get_resource::<engine_core::builtin::FixedStep>()
                .map_or(engine_core::builtin::DEFAULT_DT, |s| s.dt),
        );
        let mut q = world.query_filtered::<
            (&SceneId, &Music, Option<&SoundBus>, Option<&MusicBar>),
            Without<engine_core::active::Off>,
        >();
        // Owned copies: the player keeps them while the world is borrowed again below.
        let all: BTreeMap<u64, (Music, Option<String>, Option<u64>)> = q
            .iter(world)
            .map(|(id, m, b, bar)| (id.0, (m.clone(), b.map(|b| b.bus.clone()), bar.map(|b| b.tick))))
            .collect();
        // A piece whose entity is gone hands its stems to a new piece with the same stems on
        // the same bus (decision 0503: a scene change that names the same music).
        let gone: Vec<u64> = self
            .music
            .keys()
            .filter(|id| !all.contains_key(id))
            .copied()
            .collect();
        for id in gone {
            let heir = all.iter().find(|(new_id, (m, bus, _))| {
                !self.music.contains_key(new_id)
                    && (m.playing || m.layers.iter().any(|l| l.level > 0.0))
                    && self.music.get(&id).is_some_and(|mv| {
                        mv.bus == self.bus_of(bus.as_deref())
                            && mv.sounds.len() == m.layers.len()
                            && mv.sounds.iter().zip(&m.layers).all(|(s, l)| *s == l.sound)
                    })
            });
            if let Some((new_id, _)) = heir
                && let Some(mv) = self.music.remove(&id)
            {
                self.music.insert(*new_id, mv);
            }
        }
        // Stop music whose entity is gone, whose stems changed, or that fell silent.
        let ids: Vec<u64> = self.music.keys().copied().collect();
        for id in ids {
            let stop = match all.get(&id) {
                None => true,
                Some((m, _, _)) => {
                    let sounds: Vec<&String> = m.layers.iter().map(|l| &l.sound).collect();
                    sounds != self.music[&id].sounds.iter().collect::<Vec<_>>()
                        || (!m.playing && m.layers.iter().all(|l| l.level == 0.0))
                }
            };
            if stop && let Some(mut mv) = self.music.remove(&id) {
                for s in &mut mv.stems {
                    stop_after_fade(&s.fx, &mut s.handle, 0.0);
                }
            }
        }
        for (id, (m, bus, bar_tick)) in &all {
            if let Some(mv) = self.music.get_mut(id) {
                for (i, s) in mv.stems.iter().enumerate() {
                    s.fx.set_gain(m.gain(i));
                }
                continue;
            }
            if !m.playing || self.music.len() >= MAX_MUSIC {
                continue;
            }
            // A piece with a bar clock starts where the clock says (decision 0504): its stems
            // keep the bar lines the simulation counts, also after a load. The tick just
            // stepped is the one now being heard.
            let at = bar_tick.map(|t| t.saturating_sub(1) as f64 * dt + crate::cues::CLOCK_LEAD);
            match self.start_music(m, bus.as_deref(), at) {
                Ok(mv) => {
                    self.music.insert(*id, mv);
                }
                Err(e) => {
                    if !problems.contains(&e) {
                        problems.push(e);
                    }
                }
            }
        }
    }

    /// The bus index a music on `bus` plays through (0 without buses).
    fn bus_of(&self, bus: Option<&str>) -> usize {
        if self.mixer.active() {
            self.mixer.index(bus)
        } else {
            0
        }
    }

    /// Starts the stems of `m` together, `at` seconds in (each stem wraps at its own length).
    fn start_music(&mut self, m: &Music, bus: Option<&str>, at: Option<f64>) -> Result<MusicVoice, String> {
        // Every stem is loaded first: a stem that fails makes no clock and no tracks.
        let mut clips = Vec::with_capacity(m.layers.len());
        for l in &m.layers {
            clips.push(self.data(&l.sound)?);
        }
        let mut clock = self
            .manager
            .add_clock(ClockSpeed::TicksPerSecond(100.0))
            .map_err(|e| format!("cannot start music: {e}"))?;
        let start = StartTime::ClockTime(ClockTime {
            clock: clock.id(),
            ticks: 1,
            fraction: 0.0,
        });
        let mut stems = Vec::new();
        let mut on_bus = 0;
        for (i, (l, clip)) in m.layers.iter().zip(clips).enumerate() {
            let length = clip.seconds();
            let how = Start {
                panning: 0.0,
                rate: 1.0,
                looping: true,
                at: match at {
                    Some(at) if length > 0.0 => at % length,
                    _ => 0.0,
                },
                when: Some(start),
            };
            let mut b = TrackBuilder::new().persist_until_sounds_finish(true);
            let fx = b.add_effect(FxBuilder::voice(m.gain(i), None));
            let (mut track, at) = self
                .voice_track(bus, b)
                .map_err(|e| format!("cannot start music: {e}"))?;
            on_bus = at;
            let handle = clip.play(&mut track, &how, &l.sound)?;
            stems.push(Stem {
                handle,
                fx,
                _track: track,
            });
        }
        clock.start();
        Ok(MusicVoice {
            sounds: m.layers.iter().map(|l| l.sound.clone()).collect(),
            bus: on_bus,
            stems,
            _clock: clock,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MemoryBackend;
    use serde_json::json;

    fn log_of(sounds: &[(&str, f64)]) -> EventLog {
        let mut log = EventLog::default();
        for (name, gain) in sounds {
            log.push(
                0,
                "sound",
                None,
                None,
                json!({ "sound": name, "gain": gain, "pan": 0.0, "looping": false }),
            );
        }
        log
    }

    fn gains(p: &Player<MemoryBackend>) -> Vec<(String, f32)> {
        p.voices.iter().map(|v| (v.sound.clone(), v.gain)).collect()
    }

    /// A folder with `tone.ogg` (0.25 s, AUD-6 fixture) and, if given, its sidecar.
    /// The folder is removed when the returned guard drops.
    fn streaming_project(tag: &str, sidecar: Option<&str>) -> engine_host::TempDir {
        let dir = engine_host::temp_dir(tag).unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        std::fs::copy(fixtures.join("tone.ogg"), dir.path().join("tone.ogg")).unwrap();
        if let Some(text) = sidecar {
            std::fs::write(dir.path().join("tone.ogg.import.json"), text).unwrap();
        }
        dir
    }

    fn streamed_voices(p: &Player<MemoryBackend>) -> Vec<bool> {
        p.voices
            .iter()
            .filter_map(|v| v.real.as_ref().map(|r| r.handle.is_streamed()))
            .collect()
    }

    #[test]
    fn a_scene_without_a_mix_does_not_keep_the_last_scenes_volumes() {
        let dir = engine_host::temp_dir("mix-gone").unwrap();
        let mut p = Player::offline(dir.path().to_path_buf(), 48_000).unwrap();
        let mut music = crate::mixer::Bus::new("music", "");
        music.volume = 0.25;
        let mut master = crate::mixer::Bus::new("master", "");
        master.mute = true;
        let mut world = World::new();
        world.insert_resource(AudioMix {
            buses: vec![master, music],
        });
        p.frame(&mut world, 0.1);
        let gains: Vec<f32> = p.buses().iter().map(|b| b.gain).collect();
        assert_eq!(gains, vec![0.0, 0.25]);
        // The next scene has no mix: every bus is open again, as without buses.
        world.remove_resource::<AudioMix>();
        p.frame(&mut world, 0.1);
        let gains: Vec<f32> = p.buses().iter().map(|b| b.gain).collect();
        assert_eq!(gains, vec![1.0, 1.0]);
    }

    fn mix_of(names: &[&str]) -> AudioMix {
        AudioMix {
            buses: names.iter().map(|n| crate::mixer::Bus::new(n, "")).collect(),
        }
    }

    fn bus_names(p: &Player<MemoryBackend>) -> Vec<String> {
        p.buses().into_iter().map(|b| b.name).collect()
    }

    /// The name of the bus voice `i` plays on, and whether it sounds.
    fn voice_bus(p: &Player<MemoryBackend>, i: usize) -> (String, bool) {
        let v = &p.voices[i];
        (bus_names(p)[v.bus].clone(), v.real.is_some())
    }

    #[test]
    fn scene_changes_with_other_mixes_keep_the_bus_count_bounded() {
        let mut p = Player::offline(PathBuf::new(), 48_000).unwrap();
        let mut world = World::new();
        for level in 0..40 {
            let a = format!("a{level}");
            let b = format!("b{level}");
            world.insert_resource(mix_of(&["master", &a, &b]));
            for _ in 0..10 {
                assert_eq!(p.frame(&mut world, 0.05), Vec::<String>::new(), "level {level}");
            }
            let names = bus_names(&p);
            assert!(names.len() <= 5, "level {level}: {names:?}");
            assert!(
                names.contains(&a) && names.contains(&b),
                "level {level}: {names:?}"
            );
        }
    }

    #[test]
    fn a_sound_playing_through_a_scene_change_keeps_playing_on_the_right_bus() {
        let mut p = Player::offline(PathBuf::new(), 48_000).unwrap();
        let mut world = World::new();
        world.insert_resource(EventLog::default());
        world.insert_resource(mix_of(&["master", "sfx", "music"]));
        p.frame(&mut world, 0.01);
        for bus in ["sfx", "music"] {
            world.resource_mut::<EventLog>().push(
                0,
                "sound",
                None,
                None,
                json!({ "sound": "builtin:beep", "gain": 1.0, "pan": 0.0, "looping": true, "bus": bus }),
            );
        }
        p.frame(&mut world, 0.01);
        assert_eq!(voice_bus(&p, 0), ("sfx".to_string(), true));
        assert_eq!(voice_bus(&p, 1), ("music".to_string(), true));
        // The next scene has `music` and `ui`, no `sfx`: the `sfx` sound moves to `master`.
        world.insert_resource(mix_of(&["master", "ui", "music"]));
        for _ in 0..20 {
            p.frame(&mut world, 0.05);
        }
        assert_eq!(bus_names(&p), vec!["master", "music", "ui"]);
        assert_eq!(voice_bus(&p, 0), ("master".to_string(), true));
        assert_eq!(voice_bus(&p, 1), ("music".to_string(), true));
        assert_eq!(p.voices.len(), 2);
    }

    #[test]
    fn a_marked_file_streams_when_the_player_streams_and_keeps_its_length() {
        let dir = streaming_project("stream-mark", Some(r#"{"streaming": true}"#));
        let log = log_of(&[("tone.ogg", 1.0)]);
        // The offline mixdown decodes whole, sidecar or not.
        let mut p = Player::offline(dir.path().to_path_buf(), 48_000).unwrap();
        assert!(p.play_new(&log).is_empty());
        assert_eq!(streamed_voices(&p), vec![false]);
        let decoded = p.voices[0].length;
        // Asked to stream: the same file plays from its encoded bytes.
        let mut p = Player::offline(dir.path().to_path_buf(), 48_000).unwrap();
        p.set_stream_files(true);
        assert!(p.play_new(&log).is_empty());
        assert_eq!(streamed_voices(&p), vec![true]);
        assert!(
            (p.voices[0].length - decoded).abs() < 1e-3,
            "{} vs {decoded}",
            p.voices[0].length
        );
        assert!(p.cache.get("tone.ogg").is_some_and(Clip::is_streamed));
        // Without a sidecar the streaming player still decodes whole.
        let plain = streaming_project("stream-plain", None);
        let mut p = Player::offline(plain.path().to_path_buf(), 48_000).unwrap();
        p.set_stream_files(true);
        assert!(p.play_new(&log).is_empty());
        assert_eq!(streamed_voices(&p), vec![false]);
    }

    #[test]
    fn a_streamed_sound_is_heard() {
        let dir = streaming_project("stream-heard", Some(r#"{"streaming": true}"#));
        let mut p = Player::offline(dir.path().to_path_buf(), 48_000).unwrap();
        p.set_stream_files(true);
        assert!(p.play_new(&log_of(&[("tone.ogg", 1.0)])).is_empty());
        // kira decodes on its own thread: give it real time between small renders.
        let mut out = Vec::new();
        let mut loudest = 0.0f32;
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(10));
            out.clear();
            p.render_frames(256, &mut out).unwrap();
            loudest = out.iter().fold(loudest, |m, f| m.max(f[0].abs()).max(f[1].abs()));
            if loudest > 0.05 {
                break;
            }
        }
        assert!(loudest > 0.05, "the streamed tone was not heard ({loudest})");
    }

    #[test]
    fn a_broken_sidecar_is_a_problem_naming_it() {
        let dir = streaming_project("stream-bad", Some(r#"{"streaming": "yes"}"#));
        let mut p = Player::offline(dir.path().to_path_buf(), 48_000).unwrap();
        p.set_stream_files(true);
        let problems = p.play_new(&log_of(&[("tone.ogg", 1.0)]));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("tone.ogg.import.json"), "{}", problems[0]);
        assert!(problems[0].contains("streaming"), "{}", problems[0]);
        assert!(p.voices.is_empty());
    }

    #[test]
    fn a_full_sound_steals_its_quietest_and_drops_a_quieter_newcomer() {
        let mut p = Player::offline(PathBuf::from("."), 48_000).unwrap();
        p.set_voice_limits(VoiceLimits {
            per_sound: 2,
            total: 8,
        });
        let log = log_of(&[
            ("builtin:beep", 0.5),
            ("builtin:beep", 0.2),
            // Full: the 0.2 voice goes.
            ("builtin:beep", 0.9),
            // Quieter than both that remain: it is not started.
            ("builtin:beep", 0.1),
            // Another sound has its own room.
            ("builtin:thud", 0.1),
        ]);
        assert!(p.play_new(&log).is_empty());
        assert_eq!(
            gains(&p),
            vec![
                ("builtin:beep".into(), 0.5),
                ("builtin:beep".into(), 0.9),
                ("builtin:thud".into(), 0.1)
            ]
        );
        let s = p.voice_stats();
        assert_eq!(
            (s.started, s.stolen, s.dropped, s.playing, s.peak),
            (4, 1, 1, 3, 3),
            "{s:?}"
        );
        assert_eq!(s.by_sound.len(), 1);
        assert_eq!(s.by_sound[0].sound, "builtin:beep");
    }

    #[test]
    fn the_total_limit_keeps_the_newest_of_equal_gain_and_a_quieter_loop_goes_silent() {
        let mut p = Player::offline(PathBuf::from("."), 48_000).unwrap();
        p.set_voice_limits(VoiceLimits {
            per_sound: 8,
            total: 2,
        });
        let mut log = EventLog::default();
        log.push(
            0,
            "sound",
            None,
            None,
            json!({ "sound": "builtin:beep", "gain": 0.1, "pan": 0.0, "looping": true }),
        );
        for name in ["builtin:jump", "builtin:thud", "builtin:thud"] {
            log.push(
                0,
                "sound",
                None,
                None,
                json!({ "sound": name, "gain": 0.5, "pan": 0.0, "looping": false }),
            );
        }
        p.play_new(&log);
        // Of the equal one-shots the newest two sound and the oldest stopped for good; the
        // quieter loop keeps time silently (decision 0506).
        let names: Vec<(String, bool)> = p
            .voices
            .iter()
            .map(|v| (v.sound.clone(), v.real.is_some()))
            .collect();
        assert_eq!(
            names,
            [
                ("builtin:beep".into(), false),
                ("builtin:thud".into(), true),
                ("builtin:thud".into(), true)
            ]
        );
        let s = p.voice_stats();
        assert_eq!((s.stolen, s.peak, s.playing, s.silent), (1, 2, 2, 1), "{s:?}");
    }

    #[test]
    fn a_stop_event_removes_an_entitys_voices() {
        let mut p = Player::offline(PathBuf::from("."), 48_000).unwrap();
        let mut log = EventLog::default();
        log.push(
            0,
            "sound",
            Some(7),
            None,
            json!({ "sound": "builtin:thud", "gain": 1.0, "pan": 0.0, "looping": false, "request": true }),
        );
        log.push(
            0,
            "sound",
            None,
            None,
            json!({ "sound": "builtin:beep", "gain": 1.0, "pan": 0.0, "looping": false }),
        );
        log.push(
            0,
            crate::oneshot::STOP,
            None,
            None,
            json!({ "entity": 7, "fade": 0.25 }),
        );
        p.play_new(&log);
        assert_eq!(p.voices(), 1);
        assert_eq!(p.voices[0].sound, "builtin:beep");
    }

    /// A source one metre from the listener across a cell border, and both of them carried on
    /// into the next cell: it stays as loud as at the first hearing, with no Doppler jump.
    #[test]
    fn a_voice_across_a_cell_border_is_heard_from_where_it_is() {
        use engine_core::frame::CellFrame;
        let mut world = World::new();
        world.insert_resource(CellFrame {
            cell_m: 40.0,
            ..CellFrame::default()
        });
        world.insert_resource(EventLog::default());
        let at = |x: f32| Position { x, y: 0.0, z: 0.0 };
        let cell = |x: i32| CellPosition { x, y: 0, z: 0 };
        let ears = world
            .spawn((
                SceneId(1),
                crate::AudioListener { volume: 1.0 },
                at(39.5),
                cell(0),
            ))
            .id();
        let spatial = SoundSpatial {
            max_distance: 20.0,
            doppler: 1.0,
            ..SoundSpatial::default()
        };
        let source = AudioSource {
            sound: "builtin:beep".into(),
            volume: 1.0,
            looping: true,
            trigger: crate::SoundTrigger::OnJump,
        };
        world.spawn((SceneId(2), source, spatial, at(0.5), cell(1)));
        let mut p = Player::offline(PathBuf::new(), 48_000).unwrap();
        world.resource_mut::<EventLog>().push(
            0,
            "sound",
            Some(2),
            None,
            json!({ "sound": "builtin:beep", "gain": 1.0, "pan": 0.0, "looping": true, "lowpass_hz": 20000.0 }),
        );
        for frame in 0..4 {
            assert_eq!(p.frame(&mut world, 1.0 / 60.0), Vec::<String>::new());
            let v = &p.voices[0];
            assert!(v.gain > 0.9, "frame {frame}: gain {}", v.gain);
            assert!((v.rate - 1.0).abs() < 1e-3, "frame {frame}: rate {}", v.rate);
            if frame == 1 {
                // The same place, named from the next cell.
                world.entity_mut(ears).insert((at(-0.5), cell(1)));
            }
        }
    }
}
