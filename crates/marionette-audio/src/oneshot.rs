//! One-shot sounds, cues and variations (decision 0498).
//!
//! A game asks for a sound by logging a `sound_request` event ([`play_sound`] from Rust,
//! `engine.playSound` from a script) and stops one with `sound_stop` ([`stop_sound`],
//! `engine.stopSound`). In [`marionette_core::module::Stage::Effects`] the audio module turns each request into
//! the same `sound` event an `AudioSource` trigger writes, so the player has one path and
//! headless runs see what played. Everything here is simulation: the pick of a variant draws
//! from the simulation's seeded RNG, so a replay sounds the same. What the machine does with
//! it (how many voices, which are stolen) stays in the player.
//!
//! Ownership: requests are plain owned structs copied out of the log before the world is
//! borrowed again; nothing here keeps a reference into the world.

use crate::{Ear, Heard, OPEN_HZ, SoundBus, SoundPitch, SoundSpatial, hear, place};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use marionette_core::active::Off;
use marionette_core::module::EventLog;
use marionette_core::rng::SimRng;
use marionette_core::scene::SceneId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Event kind of a request to start a sound.
pub const REQUEST: &str = "sound_request";
/// Event kind of a request to stop an entity's sounds.
pub const STOP: &str = "sound_stop";
/// Most cues of one `SoundCues` that are looked at (bounded work per tick).
pub const MAX_CUES: usize = 16;
/// Most requests served in one tick; the rest are counted in a `sound_request_dropped` event.
pub const MAX_REQUESTS_PER_TICK: usize = 256;

/// Picks a sound and shifts pitch and volume each time a sound starts on this entity: from
/// its `AudioSource` trigger, a [`SoundCues`] cue or an `engine.playSound` that follows it.
/// The simulation's RNG draws (index, then pitch, then volume), so the same seed picks the
/// same variants.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SoundVariants {
    /// Sounds to pick from (empty: keep the sound the trigger names).
    pub sounds: Vec<String>,
    /// Playback rate drawn between these two (1 = as recorded).
    pub pitch_range: [f32; 2],
    /// Linear gain multiplier drawn between these two.
    pub volume_range: [f32; 2],
}

impl Default for SoundVariants {
    fn default() -> Self {
        Self {
            sounds: Vec::new(),
            pitch_range: [1.0, 1.0],
            volume_range: [1.0, 1.0],
        }
    }
}

/// What a [`SoundCue`] waits for.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub enum SoundWhen {
    /// The tick this entity is destroyed (`engine.destroy`), heard where it stood.
    OnDestroy,
    /// A tick with an event of `kind` that names this entity (as `entity` or `other`), or,
    /// with `anywhere`, any event of that kind. At most once per tick per cue.
    OnEvent { kind: String, anywhere: bool },
}

/// One sound to play when something happens.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct SoundCue {
    pub when: SoundWhen,
    /// A file, `builtin:` or `bank:` name.
    pub sound: String,
    /// Linear gain.
    pub volume: f32,
}

/// Sounds an entity makes when something happens, so most sounds need no script. Uses the
/// entity's `SoundSpatial`, `SoundPitch`, `SoundBus` and `SoundVariants` when it has them.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct SoundCues {
    pub cues: Vec<SoundCue>,
}

/// A request to play one sound once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SoundRequest {
    /// A file, `builtin:` or `bank:` name.
    pub sound: String,
    /// Where it sounds (world space).
    #[serde(default)]
    pub at: Option<[f32; 3]>,
    /// An entity whose place, `SoundSpatial`, `SoundPitch`, `SoundBus` and `SoundVariants`
    /// apply, and (with `follow`) that the sound follows.
    #[serde(default)]
    pub entity: Option<u64>,
    #[serde(default = "yes")]
    pub follow: bool,
    /// Linear gain (default 1).
    #[serde(default)]
    pub volume: Option<f32>,
    /// Playback rate (default 1).
    #[serde(default)]
    pub pitch: Option<f32>,
    #[serde(default)]
    pub bus: Option<String>,
    /// Settings that would be read from `entity`, kept when the entity is already gone (a
    /// destroy cue).
    #[serde(default)]
    pub spatial: Option<SoundSpatial>,
    #[serde(default)]
    pub variants: Option<SoundVariants>,
}

fn yes() -> bool {
    true
}

impl SoundRequest {
    /// A request for `sound` heard at the listener, unspatialized.
    pub fn new(sound: &str) -> Self {
        Self {
            sound: sound.to_string(),
            at: None,
            entity: None,
            follow: false,
            volume: None,
            pitch: None,
            bus: None,
            spatial: None,
            variants: None,
        }
    }
}

/// Asks for a sound from Rust game code: the same as `engine.playSound`. Heard in this
/// tick's effects stage if called before it, else in the next.
pub fn play_sound(world: &mut World, request: &SoundRequest) {
    let tick = world
        .get_resource::<marionette_core::builtin::SimClock>()
        .map_or(0, |c| c.tick);
    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
        log.push(tick, REQUEST, None, None, json!(request));
    }
}

/// Stops the sounds playing from `entity` (scene id), fading out over `fade` seconds
/// (0: a short ramp so it does not click): the same as `engine.stopSound`.
pub fn stop_sound(world: &mut World, entity: u64, fade: f32) {
    let tick = world
        .get_resource::<marionette_core::builtin::SimClock>()
        .map_or(0, |c| c.tick);
    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
        log.push(tick, STOP, None, None, json!({ "entity": entity, "fade": fade }));
    }
}

/// Runs for an entity about to be destroyed: its `OnDestroy` cues become requests that keep
/// the place and settings the entity is about to lose.
pub(crate) fn destroy_cues(world: &World, e: Entity) -> Vec<(&'static str, Value)> {
    let Some(cues) = world.get::<SoundCues>(e) else {
        return Vec::new();
    };
    if world.get::<Off>(e).is_some() {
        return Vec::new();
    }
    let (at, _) = place(world, e);
    cues.cues
        .iter()
        .take(MAX_CUES)
        .filter(|c| c.when == SoundWhen::OnDestroy)
        .map(|c| {
            let mut r = SoundRequest::new(&c.sound);
            r.at = Some(at);
            r.volume = Some(c.volume);
            r.pitch = world.get::<SoundPitch>(e).map(|p| p.rate);
            r.bus = world.get::<SoundBus>(e).map(|b| b.bus.clone());
            r.spatial = world.get::<SoundSpatial>(e).copied();
            r.variants = world.get::<SoundVariants>(e).cloned();
            (REQUEST, json!(r))
        })
        .collect()
}

/// The events of this tick the audio systems read, copied out of the log before the world
/// is borrowed for anything else.
pub(crate) struct TickEvents {
    /// `(kind, entity, other)` of every event except sound requests.
    pub others: Vec<(String, Option<u64>, Option<u64>)>,
    pub requests: Vec<SoundRequest>,
    /// Requests past [`MAX_REQUESTS_PER_TICK`].
    pub dropped: usize,
}

impl TickEvents {
    /// `want_others` false skips the other events (nothing will look at them), so a quiet
    /// scene allocates nothing here.
    pub(crate) fn read(world: &World, tick: u64, want_others: bool) -> Self {
        let mut out = Self {
            others: Vec::new(),
            requests: Vec::new(),
            dropped: 0,
        };
        let Some(log) = world.get_resource::<EventLog>() else {
            return out;
        };
        for e in log.of_tick(tick) {
            if e.kind == REQUEST {
                if out.requests.len() >= MAX_REQUESTS_PER_TICK {
                    out.dropped += 1;
                } else if let Ok(r) = serde_json::from_value::<SoundRequest>(e.detail.clone()) {
                    // Copied out: the log is borrowed again below to write the answers.
                    out.requests.push(r);
                }
            } else if want_others && e.kind != STOP {
                out.others.push((e.kind.clone(), e.entity, e.other));
            }
        }
        out
    }

    /// True when an event of `kind` names scene id `id` (as `entity` or `other`).
    pub(crate) fn involves(&self, kind: &str, id: u64) -> bool {
        self.others
            .iter()
            .any(|(k, a, b)| k == kind && (*a == Some(id) || *b == Some(id)))
    }

    pub(crate) fn any(&self, kind: &str) -> bool {
        self.others.iter().any(|(k, _, _)| k == kind)
    }
}

/// What the cues and requests of one tick need to know about the world, read once.
pub(crate) struct Serve<'a> {
    pub tick: u64,
    pub ear: Option<&'a Ear>,
}

/// Turns the tick's cues and requests into `sound` events.
pub(crate) fn serve(world: &mut World, s: &Serve, events: &TickEvents, cued: Vec<(u64, SoundCues)>) {
    let mut wanted: Vec<SoundRequest> = Vec::new();
    cue_requests(events, cued, &mut wanted);
    wanted.extend(events.requests.iter().cloned());
    if events.dropped > 0 {
        let mut log = world.resource_mut::<EventLog>();
        log.push(
            s.tick,
            "sound_request_dropped",
            None,
            None,
            json!({ "count": events.dropped }),
        );
    }
    if wanted.is_empty() {
        return;
    }
    // Scene ids to entities, built once when a request names one.
    let ids: BTreeMap<u64, Entity> = if wanted.iter().any(|r| r.entity.is_some()) {
        let mut q = world.query_filtered::<(Entity, &SceneId), Without<Off>>();
        q.iter(world).map(|(e, id)| (id.0, e)).collect()
    } else {
        BTreeMap::new()
    };
    let mut played = Vec::new();
    for r in &wanted {
        played.push(start(world, s, &ids, r));
    }
    let mut log = world.resource_mut::<EventLog>();
    for (entity, detail) in played {
        log.push(s.tick, "sound", entity, None, detail);
    }
}

/// The query of entities with cues, kept between ticks by the caller.
pub(crate) type CueQuery = QueryState<(&'static SceneId, &'static SoundCues), Without<Off>>;

/// Entities with `SoundCues` that are on, in id order (owned copies: the world is borrowed
/// again when the cues are served).
pub(crate) fn cued(world: &mut World, q: &mut CueQuery) -> Vec<(u64, SoundCues)> {
    let mut cued: Vec<(u64, SoundCues)> = q.iter(world).map(|(id, c)| (id.0, c.clone())).collect();
    cued.sort_by_key(|(id, _)| *id);
    cued
}

/// `OnEvent` cues that fire this tick, in entity id order.
fn cue_requests(events: &TickEvents, cued: Vec<(u64, SoundCues)>, out: &mut Vec<SoundRequest>) {
    for (id, c) in cued {
        for cue in c.cues.iter().take(MAX_CUES) {
            let SoundWhen::OnEvent { kind, anywhere } = &cue.when else {
                continue;
            };
            if (*anywhere && events.any(kind)) || events.involves(kind, id) {
                let mut r = SoundRequest::new(&cue.sound);
                r.entity = Some(id);
                r.volume = Some(cue.volume);
                out.push(r);
            }
        }
    }
}

/// One request as the `sound` event(s) the player acts on. The entity (when it exists)
/// supplies place and settings; variants draw from the simulation RNG.
fn start(
    world: &mut World,
    s: &Serve,
    ids: &BTreeMap<u64, Entity>,
    r: &SoundRequest,
) -> (Option<u64>, Value) {
    let e = r.entity.and_then(|id| ids.get(&id).copied());
    let at = r.at.or_else(|| e.map(|e| place(world, e).0));
    let spatial = r
        .spatial
        .or_else(|| e.and_then(|e| world.get::<SoundSpatial>(e).copied()));
    let bus = r
        .bus
        .clone()
        .or_else(|| e.and_then(|e| world.get::<SoundBus>(e).map(|b| b.bus.clone())));
    let rate = r
        .pitch
        .or_else(|| e.and_then(|e| world.get::<SoundPitch>(e).map(|p| p.rate)));
    let variants = r
        .variants
        .clone()
        .or_else(|| e.and_then(|e| world.get::<SoundVariants>(e).cloned()));
    let mut sound = r.sound.clone();
    let mut volume = r.volume.unwrap_or(1.0).max(0.0);
    let mut pitch = rate.unwrap_or(1.0);
    if let (Some(v), Some(mut rng)) = (&variants, world.get_resource_mut::<SimRng>()) {
        let (pick, pitch_mul, volume_mul) = draw(v, &mut rng);
        if let Some(i) = pick {
            sound = v.sounds[i].clone();
        }
        pitch *= pitch_mul;
        volume *= volume_mul;
    }
    let h = match at {
        Some(p) => hear(s.ear, p, [0.0; 3], volume, spatial.as_ref()),
        None => Heard {
            gain: volume * s.ear.map_or(1.0, |e| e.volume),
            pan: 0.0,
            lowpass_hz: OPEN_HZ,
            pitch: 1.0,
        },
    };
    let mut detail = json!({
        "sound": sound,
        "gain": h.gain,
        "pan": h.pan,
        "looping": false,
        "request": true,
        "volume": volume,
    });
    if spatial.is_some() {
        detail["lowpass_hz"] = json!(h.lowpass_hz);
    }
    if pitch != 1.0 {
        detail["pitch"] = json!(pitch);
    }
    if let Some(b) = bus {
        detail["bus"] = json!(b);
    }
    // A sound that follows an entity that still exists is tied to its id.
    let follow = (r.follow && e.is_some()).then_some(r.entity).flatten();
    (follow, detail)
}

/// The variant pick and the multipliers for one start: `(index, pitch, volume)`. Draws in a
/// fixed order, and only for what varies, so a plain `SoundVariants` costs no randomness.
pub(crate) fn draw(v: &SoundVariants, rng: &mut SimRng) -> (Option<usize>, f32, f32) {
    let pick = match v.sounds.len() {
        0 => None,
        1 => Some(0),
        n => Some((rng.next_u64() % n as u64) as usize),
    };
    let mut between = |range: [f32; 2]| {
        let (lo, hi) = (range[0].max(0.0), range[1].max(0.0));
        if lo == hi {
            lo
        } else {
            lo + (hi - lo) * rng.next_f32()
        }
    };
    let pitch = between(v.pitch_range);
    let volume = between(v.volume_range);
    (pick, pitch, volume)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variants_draw_the_same_numbers_for_one_seed() {
        let v = SoundVariants {
            sounds: vec!["a".into(), "b".into(), "c".into()],
            pitch_range: [0.9, 1.1],
            volume_range: [0.5, 1.0],
        };
        let run = |seed| {
            let mut rng = SimRng::new(seed);
            (0..20).map(|_| draw(&v, &mut rng)).collect::<Vec<_>>()
        };
        assert_eq!(run(7), run(7));
        assert_ne!(run(7), run(8));
        for (pick, p, g) in run(7) {
            assert!(pick.is_some_and(|i| i < 3));
            assert!((0.9..=1.1).contains(&p) && (0.5..=1.0).contains(&g));
        }
    }

    #[test]
    fn a_plain_variants_component_draws_nothing() {
        let mut rng = SimRng::new(3);
        let before = rng.state();
        let v = SoundVariants {
            sounds: vec!["only".into()],
            ..SoundVariants::default()
        };
        assert_eq!(draw(&v, &mut rng), (Some(0), 1.0, 1.0));
        assert_eq!(rng.state(), before);
    }

    #[test]
    fn requests_round_trip_through_the_log() {
        let mut r = SoundRequest::new("builtin:beep");
        r.at = Some([1.0, 2.0, 3.0]);
        r.volume = Some(0.5);
        let back: SoundRequest = serde_json::from_value(json!(r)).unwrap();
        assert_eq!(back, r);
        // A script's request names an entity and follows it unless it says otherwise.
        let from_script: SoundRequest = serde_json::from_value(json!({ "sound": "x", "entity": 4 })).unwrap();
        assert!(from_script.follow);
    }
}
