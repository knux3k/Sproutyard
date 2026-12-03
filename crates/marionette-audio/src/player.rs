//! Windowed-mode playback through kira. The simulation decides what starts (the `sound`
//! log); the player keeps one voice per playing sound and, every frame, re-hears it from the
//! current listener (or a tracked head pose) so sounds follow moving sources and turning
//! heads between fixed ticks. Music stems start on one clock tick, so they stay in sync.

use crate::fx::{FxBuilder, FxHandle};
use crate::mixer::{AudioMix, BusLevel, Mixer, SoundBus};
use crate::music::Music;
use crate::synth_host::SynthHost;
use crate::{
    AudioSource, Ear, Heard, OPEN_HZ, SoundBank, SoundPitch, SoundSpatial, SynthOutbox, hear, listener_ear,
    load_sound, place,
};
use bevy_ecs::prelude::*;
use kira::backend::{Backend, DefaultBackend};
use kira::clock::{ClockHandle, ClockSpeed, ClockTime};
use kira::sound::PlaybackState;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use kira::track::{TrackBuilder, TrackHandle};
use kira::{AudioManager, AudioManagerSettings, Capacities, Panning, PlaybackRate, StartTime, Tween};
use marionette_core::module::EventLog;
use marionette_core::scene::SceneId;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Most voices at once by default (bounded, MEMORY-AND-CRASHES.md). A new one-shot past it
/// takes the place of the oldest, quietest one-shot, or is dropped if it is quieter still
/// (decision 0498). Looping sounds are never stolen.
pub const MAX_VOICES: usize = 48;
/// Most voices of one sound at once by default.
pub const MAX_PER_SOUND: usize = 12;
/// Sounds that get their own steal counts in [`VoiceStats`] (bounded).
const MAX_COUNTED_SOUNDS: usize = 32;
/// Most `Music` entities playing at once (kira has 8 clocks).
const MAX_MUSIC: usize = 4;
/// Parameter changes glide over this long, so per-frame updates do not crackle.
const GLIDE: Duration = Duration::from_millis(30);
/// Tracks the player may hold: one per voice and per music stem (decision 0495).
const TRACKS: usize = 256;

fn glide() -> Tween {
    Tween {
        duration: GLIDE,
        ..Default::default()
    }
}

/// Stops a sound once its track's gain has glided to zero over `seconds` (at least the usual
/// short glide): an instant stop after the fade, so kira never fades in decibels (see
/// `fx.rs`) and nothing clicks.
fn stop_after_fade(fx: &FxHandle, handle: &mut StaticSoundHandle, seconds: f32) {
    let fade = Duration::from_secs_f32(seconds.clamp(0.0, 60.0)).max(GLIDE);
    fx.set_glide(fade.as_secs_f32());
    fx.set_gain(0.0);
    handle.stop(Tween {
        start_time: StartTime::Delayed(fade + Duration::from_millis(5)),
        duration: Duration::ZERO,
        ..Default::default()
    });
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
}

struct Voice {
    /// Scene id of the entity it belongs to, if any.
    id: Option<u64>,
    follow: Follow,
    /// Gain as last heard (to find the quietest voice).
    gain: f32,
    /// Start order (the oldest has the lowest).
    born: u64,
    sound: String,
    looping: bool,
    handle: StaticSoundHandle,
    /// The voice's own track: gain, and a low-pass for sources with `SoundSpatial`.
    fx: FxHandle,
    _track: TrackHandle,
    filtered: bool,
    /// Its mixer bus (meaningful while the mixer is active).
    bus: usize,
    last_position: Option<[f32; 3]>,
}

struct Stem {
    handle: StaticSoundHandle,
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
    cache: BTreeMap<String, StaticSoundData>,
    base_dir: PathBuf,
    seen: u64,
    voices: Vec<Voice>,
    music: BTreeMap<u64, MusicVoice>,
    head: Option<([f32; 3], [f32; 4])>,
    last_ear: Option<[f32; 3]>,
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
    /// Voices sounding now.
    pub playing: usize,
    /// The most voices sounding at once since the player started.
    pub peak: usize,
    /// Sounds started.
    pub started: u64,
    /// Voices stopped to make room for a louder or newer sound.
    pub stolen: u64,
    /// Sounds not started because they were quieter than every voice they could replace.
    pub dropped: u64,
    /// Steals and drops per sound, for the first sounds that met a limit.
    pub by_sound: Vec<SoundSteal>,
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
        let manager = AudioManager::<DefaultBackend>::new(settings(Default::default()))
            .map_err(|e| format!("cannot open the audio device: {e}"))?;
        Ok(Self::with_manager(manager, base_dir))
    }
}

impl<B: Backend> Player<B> {
    pub(crate) fn with_manager(manager: AudioManager<B>, base_dir: PathBuf) -> Self {
        Self {
            manager,
            cache: BTreeMap::new(),
            base_dir,
            seen: 0,
            voices: Vec::new(),
            music: BTreeMap::new(),
            head: None,
            last_ear: None,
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
        s.playing = self.voices.len();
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
        if self.per_sound.len() >= MAX_COUNTED_SOUNDS && !self.per_sound.contains_key(sound) {
            return;
        }
        let c = self.per_sound.entry(sound.to_string()).or_default();
        if stolen {
            c.0 += 1;
        } else {
            c.1 += 1;
        }
    }

    /// Makes room for a new one-shot of `sound` at `gain`: stops the oldest, quietest
    /// one-shot while a limit is reached, or returns false when the new sound is quieter than
    /// every voice it could replace (it is then dropped).
    fn make_room(&mut self, sound: &str, gain: f32) -> bool {
        let per_sound = self.limits.per_sound.max(1);
        let total = self.limits.total.max(1);
        loop {
            let same = self.voices.iter().filter(|v| v.sound == sound).count();
            let same_full = same >= per_sound;
            if !same_full && self.voices.len() < total {
                return true;
            }
            // The sound's own limit takes only its own voices; the total takes any.
            let victim = self
                .voices
                .iter()
                .enumerate()
                .filter(|(_, v)| !v.looping && (!same_full || v.sound == sound))
                .min_by(|(_, a), (_, b)| a.gain.total_cmp(&b.gain).then(a.born.cmp(&b.born)))
                .map(|(i, v)| (i, v.gain));
            match victim {
                Some((i, g)) if g <= gain => {
                    let mut v = self.voices.remove(i);
                    stop_after_fade(&v.fx, &mut v.handle, 0.0);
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
        let (gone, kept): (Vec<Voice>, Vec<Voice>) = std::mem::take(&mut self.voices)
            .into_iter()
            .partition(|v| v.id == Some(id));
        self.voices = kept;
        for mut v in gone {
            stop_after_fade(&v.fx, &mut v.handle, fade);
        }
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

    pub(crate) fn manager_mut(&mut self) -> &mut AudioManager<B> {
        &mut self.manager
    }

    /// Voices sounding now.
    pub fn voices(&self) -> usize {
        self.voices.len()
    }

    fn data(&mut self, sound: &str) -> Result<StaticSoundData, String> {
        if let Some(d) = self.cache.get(sound) {
            return Ok(d.clone());
        }
        let d = load_sound(sound, &self.base_dir)?;
        self.cache.insert(sound.to_string(), d.clone());
        Ok(d)
    }

    /// Plays every `sound` event added since the last call (without moving existing voices;
    /// see [`Player::update`]) and acts on `sound_stop` events, in log order. Problems are
    /// returned, not fatal.
    pub fn play_new(&mut self, log: &EventLog) -> Vec<String> {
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
            let base = match self.data(sound) {
                Ok(d) => d,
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
            // Looping sounds are the game's to manage; only one-shots meet the limits.
            if !looping && !self.make_room(sound, heard.gain) {
                continue;
            }
            // Gain lives on the voice's track (fx.rs); the sound itself stays at 0 dB.
            let mut data = base
                .panning(Panning(heard.pan))
                .playback_rate(PlaybackRate(heard.pitch as f64));
            if looping {
                data = data.loop_region(..);
            }
            let follow = match entity {
                None => Follow::Fixed,
                Some(_) if detail["request"] == true => Follow::Request {
                    volume: detail["volume"].as_f64().unwrap_or(1.0) as f32,
                    pitch: heard.pitch,
                },
                Some(_) => Follow::Source,
            };
            let filtered = detail.get("lowpass_hz").is_some();
            let fx = FxBuilder::voice(heard.gain, filtered.then_some(heard.lowpass_hz));
            let mut b = TrackBuilder::new().persist_until_sounds_finish(true);
            let fx = b.add_effect(fx);
            let result = self
                .voice_track(detail["bus"].as_str(), b)
                .and_then(|(mut track, bus)| {
                    track
                        .play(data)
                        .map(|h| (h, track, bus))
                        .map_err(|e| e.to_string())
                });
            match result {
                Ok((handle, track, bus)) => {
                    self.born += 1;
                    self.stats.started += 1;
                    self.voices.push(Voice {
                        id: entity,
                        follow,
                        gain: heard.gain,
                        born: self.born,
                        sound: sound.to_string(),
                        looping,
                        handle,
                        fx,
                        _track: track,
                        filtered,
                        bus,
                        last_position: None,
                    });
                    self.stats.peak = self.stats.peak.max(self.voices.len());
                }
                Err(err) => problems.push(format!("cannot play {sound}: {err}")),
            }
        }
        problems
    }

    /// Follows the world: re-hears every voice from the listener (or tracked head) now,
    /// stops looping voices whose entity or `AudioSource` is gone, and plays `Music`.
    /// `dt` is the real seconds since the last call (for Doppler velocities).
    pub fn update(&mut self, world: &mut World, dt: f32) -> Vec<String> {
        let mut problems = Vec::new();
        let mut ear = listener_ear(world);
        if let Some((position, rotation)) = self.head {
            let volume = ear.map_or(1.0, |e| e.volume);
            ear = Some(Ear {
                position,
                rotation,
                velocity: [0.0; 3],
                volume,
            });
        }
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
        // A voice whose entity went off stops like one whose entity is gone (decision 0342).
        let mut q = world.query_filtered::<(
            Entity,
            &SceneId,
            &AudioSource,
            Option<&SoundSpatial>,
            Option<&SoundPitch>,
        ), Without<marionette_core::active::Off>>();
        #[allow(clippy::type_complexity)]
        let sources: BTreeMap<u64, (Entity, AudioSource, Option<SoundSpatial>, f32)> = q
            .iter(world)
            // Owned copies: the world is read again (places) while these are used.
            .map(|(e, id, s, sp, pi)| (id.0, (e, s.clone(), sp.copied(), pi.map_or(1.0, |p| p.rate))))
            .collect();
        // Entities that `playSound` follows: place and `SoundSpatial`, read once per frame.
        let follows: BTreeMap<u64, (Entity, Option<SoundSpatial>)> = if self
            .voices
            .iter()
            .any(|v| matches!(v.follow, Follow::Request { .. }))
        {
            let mut fq = world.query_filtered::<
                    (Entity, &SceneId, Option<&SoundSpatial>),
                    Without<marionette_core::active::Off>,
                >();
            fq.iter(world)
                .map(|(e, id, sp)| (id.0, (e, sp.copied())))
                .collect()
        } else {
            BTreeMap::new()
        };
        let mut keep = Vec::with_capacity(self.voices.len());
        for mut v in std::mem::take(&mut self.voices) {
            if v.handle.state() == PlaybackState::Stopped {
                continue;
            }
            match v.follow {
                Follow::Fixed => {}
                Follow::Request { volume, pitch } => {
                    // A one-shot whose entity is gone finishes where it was.
                    if let Some((entity, spatial)) = v.id.and_then(|id| follows.get(&id)) {
                        let (pos, _) = place(world, *entity);
                        let velocity = match (v.last_position, dt > 0.0) {
                            (Some(l), true) => {
                                [(pos[0] - l[0]) / dt, (pos[1] - l[1]) / dt, (pos[2] - l[2]) / dt]
                            }
                            _ => [0.0; 3],
                        };
                        v.last_position = Some(pos);
                        let h = hear(ear.as_ref(), pos, velocity, volume, spatial.as_ref());
                        v.gain = h.gain;
                        v.fx.set_gain(h.gain);
                        v.handle.set_panning(Panning(h.pan), glide());
                        v.handle.set_playback_rate(
                            PlaybackRate((h.pitch * pitch).clamp(0.05, 8.0) as f64),
                            glide(),
                        );
                        if v.filtered {
                            v.fx.set_cutoff(h.lowpass_hz);
                        }
                    }
                }
                Follow::Source => {
                    let found =
                        v.id.and_then(|id| sources.get(&id))
                            .filter(|(_, s, _, _)| s.sound == v.sound);
                    let Some((entity, source, spatial, rate)) = found else {
                        if v.looping {
                            stop_after_fade(&v.fx, &mut v.handle, 0.0);
                            continue;
                        }
                        // One-shots finish where they were.
                        keep.push(v);
                        continue;
                    };
                    let (pos, _) = place(world, *entity);
                    let velocity = match (v.last_position, dt > 0.0) {
                        (Some(l), true) => [(pos[0] - l[0]) / dt, (pos[1] - l[1]) / dt, (pos[2] - l[2]) / dt],
                        _ => [0.0; 3],
                    };
                    v.last_position = Some(pos);
                    let h = hear(ear.as_ref(), pos, velocity, source.volume, spatial.as_ref());
                    v.gain = h.gain;
                    v.fx.set_gain(h.gain);
                    v.handle.set_panning(Panning(h.pan), glide());
                    v.handle
                        .set_playback_rate(PlaybackRate((h.pitch * rate).clamp(0.05, 8.0) as f64), glide());
                    if v.filtered {
                        v.fx.set_cutoff(h.lowpass_hz);
                    }
                }
            }
            keep.push(v);
        }
        self.voices = keep;
        self.update_music(world, &mut problems);
        let sounding: Vec<usize> = self
            .voices
            .iter()
            .map(|v| v.bus)
            .chain(self.music.values().map(|m| m.bus))
            .collect();
        self.mixer
            .update(&sounding, dt, marionette_core::time::paused_now(world));
        problems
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
            problems.extend(self.play_new(log));
        }
        problems.extend(self.update(world, dt));
        self.drain_outbox(world, &mut problems);
        problems
    }

    /// Asset hot reload (decision 0540): decoded sound files that changed are decoded again
    /// once per reload batch; a file that fails keeps the old sound. Voices already playing
    /// finish with the sound they started with.
    fn follow_reloads(&mut self, world: &World) -> Vec<String> {
        let Some(batch) = world.get_resource::<marionette_core::reload::AssetReloads>() else {
            return Vec::new();
        };
        if self.reload_generation == Some(batch.generation) {
            return Vec::new();
        }
        self.reload_generation = Some(batch.generation);
        let changes = batch.changes();
        let keys: Vec<String> = self
            .cache
            .keys()
            .filter(|k| changes.touches(k))
            .cloned()
            .collect();
        let mut problems = Vec::new();
        for key in keys {
            match load_sound(&key, &self.base_dir) {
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
            self.cache.insert(key.clone(), bank_data(sound));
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
        let mut q = world
            .query_filtered::<(&SceneId, &Music, Option<&SoundBus>), Without<marionette_core::active::Off>>();
        // Owned copies: the player keeps them while the world is borrowed again below.
        let all: BTreeMap<u64, (Music, Option<String>)> = q
            .iter(world)
            .map(|(id, m, b)| (id.0, (m.clone(), b.map(|b| b.bus.clone()))))
            .collect();
        // Stop music whose entity is gone, whose stems changed, or that fell silent.
        let ids: Vec<u64> = self.music.keys().copied().collect();
        for id in ids {
            let stop = match all.get(&id) {
                None => true,
                Some((m, _)) => {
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
        for (id, (m, bus)) in &all {
            if let Some(mv) = self.music.get_mut(id) {
                for (i, s) in mv.stems.iter().enumerate() {
                    s.fx.set_gain(m.gain(i));
                }
                continue;
            }
            if !m.playing || self.music.len() >= MAX_MUSIC {
                continue;
            }
            match self.start_music(m, bus.as_deref()) {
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

    fn start_music(&mut self, m: &Music, bus: Option<&str>) -> Result<MusicVoice, String> {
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
        for (i, l) in m.layers.iter().enumerate() {
            let data = self.data(&l.sound)?.loop_region(..).start_time(start);
            let mut b = TrackBuilder::new().persist_until_sounds_finish(true);
            let fx = b.add_effect(FxBuilder::voice(m.gain(i), None));
            let (mut track, at) = self
                .voice_track(bus, b)
                .map_err(|e| format!("cannot start music: {e}"))?;
            on_bus = at;
            let handle = track
                .play(data)
                .map_err(|e| format!("cannot play {}: {e}", l.sound))?;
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
    fn the_total_limit_takes_the_oldest_of_equal_gain_and_never_a_loop() {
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
        // The loop stays; of the equal one-shots the oldest went each time.
        let names: Vec<String> = p.voices.iter().map(|v| v.sound.clone()).collect();
        assert_eq!(names, ["builtin:beep", "builtin:thud"]);
        assert_eq!(p.voice_stats().stolen, 2);
        assert_eq!(p.voice_stats().peak, 2);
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
}
