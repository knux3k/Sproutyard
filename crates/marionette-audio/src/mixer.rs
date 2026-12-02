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
//! Ownership: the `Mixer` owns its track handles and a copy of the last `AudioMix` it
//! applied (to see changes); the world's resource is only borrowed.

use crate::fx::{FxBuilder, FxHandle};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use kira::backend::Backend;
use kira::effect::reverb::ReverbBuilder;
use kira::sound::PlaybackState;
use kira::sound::static_sound::StaticSoundHandle;
use kira::track::{SendTrackBuilder, SendTrackHandle, TrackBuilder, TrackHandle};
use kira::{AudioManager, Decibels, Mix};
use std::collections::BTreeMap;

/// Most buses, `master` included (bounded; past it the rest play on `master`).
pub const MAX_BUSES: usize = 16;
/// Most unfollowed one-shots remembered for ducking (oldest forgotten first).
const MAX_OTHERS: usize = 128;
/// Sub-tracks one bus track may hold (one per voice on it).
const BUS_TRACKS: usize = 256;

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
    /// Pause and resume this bus with the game's pause (CORE-1; no effect until it exists).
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
}

struct BusTrack {
    name: String,
    parent: Option<usize>,
    track: TrackHandle,
    fx: FxHandle,
    send: Option<(SendTrackHandle, FxHandle)>,
    /// Duck level 0..1 (times the rule's decibels).
    duck: f32,
    level: BusLevel,
}

/// The player's buses (see the module docs).
#[derive(Default)]
pub(crate) struct Mixer {
    applied: Option<AudioMix>,
    buses: Vec<BusTrack>,
    user: BTreeMap<String, f32>,
    others: Vec<(usize, StaticSoundHandle)>,
}

impl Mixer {
    pub(crate) fn active(&self) -> bool {
        !self.buses.is_empty()
    }

    /// A player's own volume for a bus (presentation only; never seen by the simulation).
    pub(crate) fn set_user_volume(&mut self, bus: &str, volume: f32) {
        self.user.insert(bus.to_string(), volume.max(0.0));
    }

    /// The bus index a sound named for `bus` plays on (`master` for unknown or none).
    pub(crate) fn index(&self, bus: Option<&str>) -> usize {
        bus.and_then(|n| self.buses.iter().position(|b| b.name == n))
            .unwrap_or(0)
    }

    /// A sub-track for one voice on bus `i`.
    pub(crate) fn add_voice_track(&mut self, i: usize, b: TrackBuilder) -> Result<TrackHandle, String> {
        let bus = self.buses.get_mut(i).ok_or_else(|| format!("no bus {i}"))?;
        bus.track.add_sub_track(b).map_err(|e| e.to_string())
    }

    /// Remembers an unfollowed one-shot so it counts for ducking while it sounds.
    pub(crate) fn remember(&mut self, bus: usize, handle: StaticSoundHandle) {
        if self.others.len() >= MAX_OTHERS {
            self.others.remove(0);
        }
        self.others.push((bus, handle));
    }

    /// Makes tracks for buses not seen before (in list order, so parents come first).
    pub(crate) fn sync<B: Backend>(
        &mut self,
        manager: &mut AudioManager<B>,
        mix: Option<&AudioMix>,
        problems: &mut Vec<String>,
    ) {
        let Some(mix) = mix else { return };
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
        // Owned copy: compared next frame to see whether the resource changed.
        self.applied = Some(mix.clone());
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
            level: BusLevel {
                name: bus.name.clone(),
                gain: bus.volume,
                duck_db: 0.0,
                duck_db_max: 0.0,
            },
        });
        Ok(())
    }

    /// Moves every bus's gain, filters and duck toward what the resource and the sounding
    /// voices say. `voices` lists the bus of every followed voice still playing; `dt` is
    /// seconds since the last call.
    pub(crate) fn update(&mut self, voices: &[usize], dt: f32) {
        if !self.active() {
            return;
        }
        let Some(mix) = self.applied.as_ref() else { return };
        self.others.retain(|(_, h)| h.state() != PlaybackState::Stopped);
        // Sounding voices per bus, then summed up the tree (children come after parents).
        let mut sounding = vec![0usize; self.buses.len()];
        for &i in voices.iter().chain(self.others.iter().map(|(i, _)| i)) {
            if let Some(n) = sounding.get_mut(i) {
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
        for (t, trigger) in self.buses.iter_mut().zip(triggers) {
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
            let gain = own * user * libm::powf(10.0, -duck_db / 20.0);
            t.fx.set_gain(gain);
            t.fx.set_cutoff(bus.lowpass_hz);
            t.fx.set_highpass(bus.highpass_hz);
            if let Some((_, fx)) = &t.send {
                fx.set_gain(bus.reverb_send);
            }
            t.level.gain = gain;
            t.level.duck_db = duck_db;
            t.level.duck_db_max = t.level.duck_db_max.max(duck_db);
        }
    }

    pub(crate) fn levels(&self) -> Vec<BusLevel> {
        self.buses.iter().map(|t| t.level.clone()).collect()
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
}
