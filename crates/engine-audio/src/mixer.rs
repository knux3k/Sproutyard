//! Mixer buses (decisions 0496, 0497): what the game says about groups of sounds (music,
//! effects, voice) and what the player does with them.
//!
//! Simulation side: the [`AudioMix`] resource lists buses (volume, mute, filters, reverb
//! send, a duck rule) and the [`SoundBus`] component puts an `AudioSource` or `Music` on one.
//! Both are hashed scene data like any other. Absent `AudioMix`, nothing changes: voices go
//! straight to kira's main track as before, and old scenes render the same bytes.
//!
//! Player side ([`Mixer`]): one kira track per bus, nested like the buses, each with the
//! `fx.rs` stage (gain, low-pass, high-pass; the limiter on `master`). Voices play on a
//! sub-track of their bus. Ducking depends on which voices are actually sounding, which only
//! the player knows, so the duck amount is presentation: the player moves it each frame and
//! `audio_render` reports it. A player's own volume per bus also multiplies in here only.
//!
//! Pause (decision 0505): a bus with `pause_with_game` fades out over [`PAUSE_FADE`] seconds
//! from the first paused tick (`TickPause`, CORE-1), then its kira track pauses, which holds
//! every voice on it and on the buses under it where it is. From the first running tick the
//! track resumes and fades back in, so sounds carry on from where they stopped. Voices on a
//! held bus do not trigger ducking. Without `TimeControl` nothing is ever paused here.
//!
//! Scene changes (decision 0888): a bus the new mix does not name takes no new sounds; its
//! voices move to `master` and it is dropped once silent, so buses stay those of the current
//! mix plus a few still sounding.
//!
//! Ownership: the `Mixer` owns its track handles and a copy of the last `AudioMix` it
//! applied (to see changes); the world's resource is only borrowed.

use crate::fx::{FxBuilder, FxHandle};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use kira::backend::Backend;
use kira::effect::reverb::ReverbBuilder;
use kira::track::{SendTrackBuilder, SendTrackHandle, TrackBuilder, TrackHandle};
use kira::{AudioManager, Decibels, Mix, StartTime, Tween};
use std::collections::BTreeMap;
use std::time::Duration;

/// Most buses, `master` included (bounded; past it the rest play on `master`).
pub const MAX_BUSES: usize = 16;
/// Sub-tracks one bus track may hold (one per voice on it).
const BUS_TRACKS: usize = 256;
/// Seconds a `pause_with_game` bus fades out before its track pauses, and fades in after it
/// resumes (long enough not to click, short enough to feel immediate).
pub const PAUSE_FADE: f32 = 0.1;
/// Seconds a bus the current mix no longer names must go without sounds before it is
/// dropped (decision 0888): past the longest fade a scene change starts (`PAUSE_FADE`).
pub const DROP_AFTER: f32 = 0.25;

/// Lower this bus while another bus (or any bus under it) has a sound playing.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct Duck {
    /// The bus whose sounds trigger it (for example `voice`).
    pub when: String,
    /// How far to lower, in decibels (positive: 6 halves the level).
    pub db: f32,
    /// Seconds to reach the full amount once a sound starts.
    pub attack: f32,
    /// Seconds to come back once the last sound ends.
    pub release: f32,
}

/// One mixer bus. `master` is the root; any other bus without a known `parent` goes under it.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct Bus {
    pub name: String,
    /// Parent bus name (empty or `master` for the root's children).
    pub parent: String,
    /// Linear gain (1 = unchanged).
    pub volume: f32,
    pub mute: bool,
    /// Low-pass cutoff in hertz; 20000 or more is open.
    pub lowpass_hz: f32,
    /// High-pass cutoff in hertz; 0 is open.
    pub highpass_hz: f32,
    /// Level sent to this bus's own reverb, 0..1. A send exists only when it is above 0 the
    /// first time the player sees the bus.
    pub reverb_send: f32,
    /// Pause and resume this bus, and the buses under it, with the game's pause
    /// (`TimeControl.paused`, decision 0505): sounds on it hold and carry on afterwards.
    pub pause_with_game: bool,
    pub duck: Option<Duck>,
}

impl Bus {
    /// An open bus at full volume under `parent`.
    pub fn new(name: &str, parent: &str) -> Self {
        Self {
            name: name.to_string(),
            parent: parent.to_string(),
            volume: 1.0,
            mute: false,
            lowpass_hz: crate::OPEN_HZ,
            highpass_hz: 0.0,
            reverb_send: 0.0,
            pause_with_game: false,
            duck: None,
        }
    }
}

/// The mixer: buses by name. Without this resource every sound plays on one master, as
/// before decision 0496.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct AudioMix {
    pub buses: Vec<Bus>,
}

impl AudioMix {
    pub fn bus(&self, name: &str) -> Option<&Bus> {
        self.buses.iter().find(|b| b.name == name)
    }

    /// The gain a bus applies with its parents (volumes, mutes), before ducking and before a
    /// player's own volumes. Unknown names are heard on `master`.
    pub fn chain_gain(&self, name: &str) -> f32 {
        let mut gain = 1.0;
        let mut at = if self.bus(name).is_some() { name } else { "master" };
        // Bounded walk: a cycle stops after MAX_BUSES steps.
        for _ in 0..MAX_BUSES {
            let Some(b) = self.bus(at) else { break };
            gain *= if b.mute { 0.0 } else { b.volume };
            if at == "master" {
                break;
            }
            at = if b.parent.is_empty() { "master" } else { &b.parent };
        }
        gain
    }

    /// Whether the game's pause holds this bus: it or a parent has `pause_with_game`.
    /// Unknown names are `master`.
    pub fn held_by_pause(&self, name: &str) -> bool {
        let mut at = if self.bus(name).is_some() { name } else { "master" };
        // Bounded walk, as in `chain_gain`.
        for _ in 0..MAX_BUSES {
            let Some(b) = self.bus(at) else { break };
            if b.pause_with_game {
                return true;
            }
            if at == "master" {
                break;
            }
            at = if b.parent.is_empty() { "master" } else { &b.parent };
        }
        false
    }
}

/// Puts the `AudioSource` or `Music` on this entity on a bus of the [`AudioMix`].
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct SoundBus {
    pub bus: String,
}

/// A bus as the player last applied it.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct BusLevel {
    pub name: String,
    /// Gain this bus applies now (its own volume, mute, player volume and duck; parents
    /// multiply on top).
    pub gain: f32,
    /// Decibels the duck rule lowers it by now.
    pub duck_db: f32,
    /// The most it was lowered since the player started.
    pub duck_db_max: f32,
    /// Held by the game's pause now (its own `pause_with_game`; buses under it hold too).
    pub paused: bool,
}

struct BusTrack {
    name: String,
    parent: Option<usize>,
    track: TrackHandle,
    fx: FxHandle,
    send: Option<(SendTrackHandle, FxHandle)>,
    /// Duck level 0..1 (times the rule's decibels).
    duck: f32,
    /// A pause has been sent to the track (and no resume since).
    paused: bool,
    /// Seconds until the pause fade ends and changes glide at the usual speed again.
    fade_left: f32,
    /// Not named by the applied mix (never `master`): dropped once silent (decision 0888).
    stale: bool,
    /// Seconds a stale bus has gone without sounds and child buses.
    idle: f32,
    level: BusLevel,
}

/// The player's buses (see the module docs).
#[derive(Default)]
pub(crate) struct Mixer {
    applied: Option<AudioMix>,
    buses: Vec<BusTrack>,
    user: BTreeMap<String, f32>,
    /// Per bus: held by the game's pause at the last update (it or a parent).
    held: Vec<bool>,
}

impl Mixer {
    pub(crate) fn active(&self) -> bool {
        !self.buses.is_empty()
    }

    /// A player's own volume for a bus (presentation only; never seen by the simulation).
    pub(crate) fn set_user_volume(&mut self, bus: &str, volume: f32) {
        self.user.insert(bus.to_string(), volume.max(0.0));
    }

    /// A player's own volume for a bus (1 when never set).
    pub(crate) fn user_volume(&self, bus: &str) -> f32 {
        self.user.get(bus).copied().unwrap_or(1.0)
    }

    /// The bus index a sound named for `bus` plays on (`master` for unknown or none).
    /// A stale bus (decision 0888) takes no new sounds.
    pub(crate) fn index(&self, bus: Option<&str>) -> usize {
        bus.and_then(|n| self.buses.iter().position(|b| b.name == n && !b.stale))
            .unwrap_or(0)
    }

    /// Whether bus `i` was held by the game's pause at the last update (decision 0506: a held
    /// voice's clock stands still).
    pub(crate) fn held(&self, i: usize) -> bool {
        self.held.get(i).copied().unwrap_or(false)
    }

    /// Each bus's gain for ranking voices (decision 0506), by bus index: volume and mute
    /// through the parents, as the game set them. Empty without buses (every voice then
    /// counts at 1).
    pub(crate) fn rank_gains(&self) -> Vec<f32> {
        let Some(mix) = self.applied.as_ref() else {
            return Vec::new();
        };
        self.buses.iter().map(|t| mix.chain_gain(&t.name)).collect()
    }

    /// A sub-track for one voice on bus `i`.
    pub(crate) fn add_voice_track(&mut self, i: usize, b: TrackBuilder) -> Result<TrackHandle, String> {
        let bus = self.buses.get_mut(i).ok_or_else(|| format!("no bus {i}"))?;
        bus.track.add_sub_track(b).map_err(|e| e.to_string())
    }

    /// Makes tracks for buses not seen before (in list order, so parents come first). Once
    /// there are buses, a world without `AudioMix` (a scene change to a scene that has none)
    /// is the empty mix: every bus open at full volume, not the last scene's settings.
    pub(crate) fn sync<B: Backend>(
        &mut self,
        manager: &mut AudioManager<B>,
        mix: Option<&AudioMix>,
        problems: &mut Vec<String>,
    ) {
        let none = AudioMix::default();
        let mix = match mix {
            Some(m) => m,
            None if self.active() => &none,
            None => return,
        };
        if self.applied.as_ref() == Some(mix) {
            return;
        }
        let master = mix
            .bus("master")
            .cloned()
            .unwrap_or_else(|| Bus::new("master", ""));
        let wanted = std::iter::once(&master).chain(mix.buses.iter().filter(|b| b.name != "master"));
        for bus in wanted {
            if self.buses.iter().any(|t| t.name == bus.name) {
                continue;
            }
            if self.buses.len() >= MAX_BUSES {
                problems.push(format!("bus `{}` left out: at most {MAX_BUSES} buses", bus.name));
                continue;
            }
            if let Err(e) = self.add_bus(manager, bus) {
                problems.push(format!("cannot add bus `{}`: {e}", bus.name));
            }
        }
        for (i, t) in self.buses.iter_mut().enumerate() {
            t.stale = i > 0 && mix.bus(&t.name).is_none();
            t.idle = 0.0;
        }
        // Owned copy: compared next frame to see whether the resource changed.
        self.applied = Some(mix.clone());
    }

    /// Whether bus `i` is one the applied mix no longer names (decision 0888).
    pub(crate) fn stale(&self, i: usize) -> bool {
        self.buses.get(i).is_some_and(|t| t.stale)
    }

    /// Drops the stale buses that went `DROP_AFTER` seconds without a sound (`users` lists
    /// the bus of every voice and piece of music) or a bus under them. Returns, when one was
    /// dropped, each old index's new one (`None` for a dropped bus); the caller renumbers.
    pub(crate) fn prune(&mut self, users: &[usize], dt: f32) -> Option<Vec<Option<usize>>> {
        if !self.buses.iter().any(|t| t.stale) {
            return None;
        }
        let mut used = vec![false; self.buses.len()];
        for &i in users {
            if let Some(u) = used.get_mut(i) {
                *u = true;
            }
        }
        for t in &self.buses {
            if let Some(p) = t.parent {
                used[p] = true;
            }
        }
        let mut any = false;
        for (t, used) in self.buses.iter_mut().zip(used) {
            if !t.stale {
                continue;
            }
            t.idle = if used { 0.0 } else { t.idle + dt };
            any |= t.idle >= DROP_AFTER;
        }
        if !any {
            return None;
        }
        let mut map = Vec::with_capacity(self.buses.len());
        let mut next = 0;
        for t in &self.buses {
            if t.stale && t.idle >= DROP_AFTER {
                map.push(None);
            } else {
                map.push(Some(next));
                next += 1;
            }
        }
        let old = std::mem::take(&mut self.buses);
        // Dropping a `BusTrack` drops its kira track (and its send): nothing sounds on it.
        for (mut t, to) in old.into_iter().zip(&map) {
            if to.is_some() {
                // A parent is never dropped (it counts as used), so it has a new index.
                t.parent = t.parent.and_then(|p| map[p]);
                self.buses.push(t);
            }
        }
        let mut held = vec![false; self.buses.len()];
        for (h, to) in self.held.iter().zip(&map) {
            if let Some(j) = to {
                held[*j] = *h;
            }
        }
        self.held = held;
        Some(map)
    }

    fn add_bus<B: Backend>(&mut self, manager: &mut AudioManager<B>, bus: &Bus) -> Result<(), String> {
        let parent = if self.buses.is_empty() {
            None
        } else {
            Some(self.buses.iter().position(|t| t.name == bus.parent).unwrap_or(0))
        };
        let send = if bus.reverb_send > 0.0 {
            let mut sb = SendTrackBuilder::new();
            let fx = sb.add_effect(FxBuilder::voice(bus.reverb_send, None));
            sb.add_effect(ReverbBuilder::new().mix(Mix::WET));
            Some((manager.add_send_track(sb).map_err(|e| e.to_string())?, fx))
        } else {
            None
        };
        let mut b = TrackBuilder::new().sub_track_capacity(BUS_TRACKS);
        if let Some((s, _)) = &send {
            b = b.with_send(s, Decibels::IDENTITY);
        }
        let fx = b.add_effect(FxBuilder::bus(bus, parent.is_none()));
        let track = match parent {
            None => manager.add_sub_track(b),
            Some(p) => self.buses[p].track.add_sub_track(b),
        }
        .map_err(|e| e.to_string())?;
        self.buses.push(BusTrack {
            name: bus.name.clone(),
            parent,
            track,
            fx,
            send,
            duck: 0.0,
            paused: false,
            fade_left: 0.0,
            stale: false,
            idle: 0.0,
            level: BusLevel {
                name: bus.name.clone(),
                gain: bus.volume,
                duck_db: 0.0,
                duck_db_max: 0.0,
                paused: false,
            },
        });
        Ok(())
    }

    /// Moves every bus's gain, filters and duck toward what the resource and the sounding
    /// voices say. `voices` lists the bus of every followed voice still playing; `dt` is
    /// seconds since the last call; `game_paused` is whether the current tick is paused.
    pub(crate) fn update(&mut self, voices: &[usize], dt: f32, game_paused: bool) {
        if !self.active() {
            return;
        }
        let Some(mix) = self.applied.as_ref() else { return };
        // Buses the pause holds: their own flag, or a held parent (parents come first).
        let own_pause: Vec<bool> = self
            .buses
            .iter()
            .map(|t| game_paused && mix.bus(&t.name).is_some_and(|b| b.pause_with_game))
            .collect();
        let mut held = own_pause.clone();
        for i in 1..self.buses.len() {
            if let Some(p) = self.buses[i].parent {
                held[i] = held[i] || held[p];
            }
        }
        self.held.clone_from(&held);
        // Sounding voices per bus (none on a held bus: they are silent), then summed up the
        // tree (children come after parents).
        let mut sounding = vec![0usize; self.buses.len()];
        for &i in voices {
            if let Some(n) = sounding.get_mut(i)
                && !held[i]
            {
                *n += 1;
            }
        }
        for i in (1..self.buses.len()).rev() {
            if let Some(p) = self.buses[i].parent {
                sounding[p] += sounding[i];
            }
        }
        let by_name = |n: &str| self.buses.iter().position(|t| t.name == n);
        let triggers: Vec<bool> = self
            .buses
            .iter()
            .map(|t| {
                mix.bus(&t.name)
                    .and_then(|b| b.duck.as_ref())
                    .and_then(|d| by_name(&d.when))
                    .is_some_and(|j| sounding[j] > 0)
            })
            .collect();
        for ((t, trigger), pause) in self.buses.iter_mut().zip(triggers).zip(own_pause) {
            follow_pause(t, pause, dt);
            let master;
            let bus = match mix.bus(&t.name) {
                Some(b) => b,
                None => {
                    master = Bus::new("master", "");
                    &master
                }
            };
            let (db, attack, release) = bus
                .duck
                .as_ref()
                .map_or((0.0, 0.0, 0.0), |d| (d.db.max(0.0), d.attack, d.release));
            let (target, time) = if trigger { (1.0, attack) } else { (0.0, release) };
            t.duck = if time <= 0.0 {
                target
            } else if t.duck < target {
                (t.duck + dt / time).min(target)
            } else {
                (t.duck - dt / time).max(target)
            };
            let duck_db = db * t.duck;
            let user = self.user.get(&t.name).copied().unwrap_or(1.0);
            let own = if bus.mute { 0.0 } else { bus.volume.max(0.0) };
            let hold = if pause { 0.0 } else { 1.0 };
            let gain = own * user * hold * libm::powf(10.0, -duck_db / 20.0);
            t.fx.set_gain(gain);
            t.fx.set_cutoff(bus.lowpass_hz);
            t.fx.set_highpass(bus.highpass_hz);
            if let Some((_, fx)) = &t.send {
                fx.set_gain(bus.reverb_send);
            }
            t.level.gain = gain;
            t.level.duck_db = duck_db;
            t.level.duck_db_max = t.level.duck_db_max.max(duck_db);
            t.level.paused = pause;
        }
    }

    pub(crate) fn levels(&self) -> Vec<BusLevel> {
        self.buses.iter().map(|t| t.level.clone()).collect()
    }
}

/// Sends a pause or resume to a bus track when the game's pause changes. kira's own fade is
/// in decibels (platform `powf`, decision 0495), so the fade is our gain stage's linear glide
/// and kira gets instant changes: the pause lands once the fade has reached silence.
fn follow_pause(t: &mut BusTrack, pause: bool, dt: f32) {
    if t.fade_left > 0.0 {
        t.fade_left -= dt;
        if t.fade_left <= 0.0 {
            t.fx.set_glide(crate::fx::GLIDE_SECONDS);
        }
    }
    if pause == t.paused {
        return;
    }
    t.paused = pause;
    t.fade_left = PAUSE_FADE;
    t.fx.set_glide(PAUSE_FADE);
    let fade = Duration::from_secs_f32(PAUSE_FADE);
    if pause {
        t.track.pause(Tween {
            start_time: StartTime::Delayed(fade + Duration::from_millis(5)),
            duration: Duration::ZERO,
            ..Default::default()
        });
    } else {
        // Instant on kira's side; the gain glides back up from silence.
        t.track.resume(Tween {
            duration: Duration::ZERO,
            ..Default::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_gain_multiplies_parents_and_mutes() {
        let mut music = Bus::new("music", "");
        music.volume = 0.5;
        let mut stems = Bus::new("stems", "music");
        stems.volume = 0.5;
        let mut master = Bus::new("master", "");
        master.volume = 0.8;
        let mut mix = AudioMix {
            buses: vec![master, music, stems],
        };
        assert!((mix.chain_gain("stems") - 0.2).abs() < 1e-6);
        assert!((mix.chain_gain("nope") - 0.8).abs() < 1e-6);
        mix.buses[1].mute = true;
        assert_eq!(mix.chain_gain("stems"), 0.0);
    }

    #[test]
    fn the_pause_holds_a_bus_and_everything_under_it() {
        let mut music = Bus::new("music", "");
        music.pause_with_game = true;
        let mix = AudioMix {
            buses: vec![
                Bus::new("master", ""),
                music,
                Bus::new("stems", "music"),
                Bus::new("ui", ""),
            ],
        };
        assert!(mix.held_by_pause("music"));
        assert!(mix.held_by_pause("stems"));
        assert!(!mix.held_by_pause("ui"));
        assert!(!mix.held_by_pause("nope"));
    }
}
