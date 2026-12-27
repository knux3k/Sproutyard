//! Sproutyard audio.
//!
//! The simulation never touches a sound card. In [`Stage::Effects`] it decides which sounds
//! start this tick (from `AudioSource` triggers) and writes a `sound` event to the
//! `EventLog` with the gain and stereo pan heard by the `AudioListener`. Headless runs stop
//! there, so tests can assert on what played and when. In windowed mode a [`Player`] reads
//! new `sound` events after each frame and plays them with kira (WAV/OGG files or built-in
//! sounds).
//!
//! Decision 0075 adds, all opt-in so existing scenes hear and hash the same:
//! - [`SoundSpatial`] on a source: distance curve, muffling behind the listener's head and
//!   Doppler pitch. [`hear`] is the one formula, used by the tick (for the log) and by the
//!   player every frame, so voices follow moving sources and a tracked head between ticks.
//! - [`music::Music`]: stems that start together and fade in and out by an intensity value.
//!   Decision 0504 adds [`MusicCues`] (tempo, sections and stingers on the bar line) and
//!   decision 0503 music that goes on across a scene change (see `cues.rs`).
//! - The player keeps a voice per playing sound and stops looping sounds whose entity or
//!   `AudioSource` is gone.
//!
//! Decision 0221 adds sounds made in game code ([`SoundBank`], played as `bank:<name>`), synth
//! commands from game systems ([`SynthOutbox`]), [`SoundPitch`] on a source and a `pitch` in a
//! `sound` event's detail, and [`Player::frame`], the one call a windowed runner makes.
//!
//! Decisions 0506 and 0507 (roadmap AUD-8): the player plays only the loudest voices and
//! keeps time for the rest; [`SoundField`] is one emitter for many sources, its level from
//! counts per cell in [`SoundCounts`].
//!
//! Decision 0508 (roadmap AUD-9): [`SoundHead`] on the listener places sound round a model
//! head (delay between the ears, head shadow, elevation notch, near field) when the player's
//! [`SoundDirection`] allows: by default while a headset reports the head.
//!
//! Decisions 0499 and 0500 (roadmap AUD-4): [`ReverbZone`] boxes blend into one reverb for
//! the listener's space, and [`SoundOcclusion`] on a spatial source lowers and darkens it
//! while a wall stands between it and the listener (rays through the core's ray hook).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

use bevy_ecs::change_detection::{DetectChanges, Tick};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::Registry;
use engine_core::actions::ActionState;
use engine_core::active::{Off, OffChanges};
use engine_core::builtin::{Position, SimClock};
use engine_core::module::{EventLog, Module};
use engine_core::rng::SimRng;
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use serde_json::json;
use std::collections::BTreeSet;
use std::path::Path;

mod bank;
pub mod check;
pub mod clip;
pub mod cues;
mod debug;
mod fx;
mod head;
mod mixdown;
pub mod mixer;
pub mod music;
mod oneshot;
mod player;
mod space;
mod synth_host;
mod voices;

pub use bank::{BANK_SAMPLES, BankSound, OUTBOX, SoundBank, SynthOutbox};
pub use check::{SoundCheck, SoundFormat, check_sound};
pub use cues::{MusicBar, MusicCues, MusicSection, MusicStinger};
pub use engine_synth as synth;
pub use head::{Cues, SoundDirection, SoundHead, cues as head_cues};
pub use mixdown::{
    Band, Channel, MAX_RENDER_SECONDS, MemoryBackend, MixReport, Mixdown, Onset, analyze_mix, render,
    render_with,
};
pub use mixer::{AudioMix, Bus, BusLevel, Duck, MAX_BUSES, SoundBus};
pub use music::{Music, MusicLayer};
pub use oneshot::{
    MAX_CUES, MAX_REQUESTS_PER_TICK, SoundCue, SoundCues, SoundRequest, SoundVariants, SoundWhen, play_sound,
    stop_sound,
};
pub use player::{MAX_KEPT, MAX_VOICES, Player, SoundSteal, VoiceLimits, VoiceStats};
pub use space::{
    DECAY_RANGE, MAX_BODY, MAX_OCCLUSION_RAYS, OCCLUSION_GLIDE, ReverbZone, SoundOcclusion, Space, blocked,
    feedback_for, listener_body, occlude, space_at, wall_between, zone_weight,
};
pub use synth_host::SynthHost;
pub use voices::{CountCell, CountLayer, SoundCounts, SoundField, field_count, field_heard};

/// When an `AudioSource` plays.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub enum SoundTrigger {
    /// On the first tick (tick 0), and on the tick the entity comes back on after being
    /// switched off (`Inactive`, decision 0342).
    OnStart,
    /// When this entity starts touching another (needs physics).
    OnCollision,
    /// When this entity's character controller jumps.
    OnJump,
    /// When an input action is pressed.
    OnAction { action: String },
}

/// A sound attached to an entity. `sound` is a WAV/OGG file relative to the scene or a
/// built-in sound (`builtin:beep`, `builtin:jump`, `builtin:thud`; music stems in `Music`).
/// Add `SoundSpatial` for 3D distance, rear muffling and Doppler.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct AudioSource {
    pub sound: String,
    /// Linear gain (1.0 = as recorded).
    pub volume: f32,
    pub looping: bool,
    pub trigger: SoundTrigger,
}

/// Where sounds are heard from (usually on the camera, or the head in VR). Pan follows the
/// listener's right (+X) axis; front is its -Z axis. Without a `SoundSpatial` on the source,
/// gain falls off as `1 / (1 + distance)`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct AudioListener {
    /// Master gain.
    pub volume: f32,
}

/// How gain falls with distance (between `min_distance` and `max_distance`).
#[derive(Reflect, Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Rolloff {
    /// `min_distance / distance`: natural falloff; held at its `max_distance` value beyond.
    Inverse,
    /// Straight line from full gain at `min_distance` to silence at `max_distance`.
    Linear,
    /// No distance falloff (only direction).
    Constant,
}

/// 3D settings for the `AudioSource` on the same entity.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SoundSpatial {
    /// Full gain inside this distance (meters); also where panning reaches full width.
    pub min_distance: f32,
    /// See [`Rolloff`].
    pub max_distance: f32,
    pub rolloff: Rolloff,
    /// 0..1: low-pass when the sound is behind the listener (1 = down to 4 kHz straight
    /// behind). Stereo panning alone cannot tell front from back; this can.
    pub rear_muffle: f32,
    /// Doppler pitch shift: 0 off, 1 real speed of sound. Player only (needs velocities).
    pub doppler: f32,
}

impl Default for SoundSpatial {
    fn default() -> Self {
        Self {
            min_distance: 1.0,
            max_distance: 50.0,
            rolloff: Rolloff::Inverse,
            rear_muffle: 0.5,
            doppler: 0.0,
        }
    }
}

/// Playback rate of the `AudioSource` on the same entity (1 = as recorded, 2 = an octave up),
/// multiplied with any Doppler shift. Changed every tick, a looping sound follows it.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct SoundPitch {
    pub rate: f32,
}

impl Default for SoundPitch {
    fn default() -> Self {
        Self { rate: 1.0 }
    }
}

/// The listener as the formula needs it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ear {
    pub position: [f32; 3],
    /// Rotation quaternion (x, y, z, w).
    pub rotation: [f32; 4],
    /// Meters per second (Doppler only).
    pub velocity: [f32; 3],
    /// Master gain.
    pub volume: f32,
    /// The listener's `ViewScale` (decision 0447): distances are heard divided by it, so a
    /// viewer ten times larger hears a sound 10 m away as if it were 1 m away. 1 is as
    /// before.
    pub scale: f32,
}

/// How one source sounds to the listener.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heard {
    pub gain: f32,
    /// -1 left .. 1 right.
    pub pan: f32,
    /// Low-pass cutoff in hertz (20000 = open).
    pub lowpass_hz: f32,
    /// Playback rate (1 = as recorded).
    pub pitch: f32,
}

/// Cutoff meaning "no filtering".
pub const OPEN_HZ: f32 = 20_000.0;
/// Speed of sound, meters per second.
pub const SPEED_OF_SOUND: f32 = 343.0;

pub(crate) fn rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let [x, y, z, w] = q;
    let [vx, vy, vz] = v;
    // v + 2w(q×v) + 2 q×(q×v), with + - * only.
    let t = [
        2.0 * (y * vz - z * vy),
        2.0 * (z * vx - x * vz),
        2.0 * (x * vy - y * vx),
    ];
    [
        vx + w * t[0] + (y * t[2] - z * t[1]),
        vy + w * t[1] + (z * t[0] - x * t[2]),
        vz + w * t[2] + (x * t[1] - y * t[0]),
    ]
}

pub(crate) fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// How a source at `source` (moving at `source_velocity`) with gain `volume` sounds to `ear`.
/// Without `spatial` this is the original rule: `1 / (1 + distance)` and pan only.
pub fn hear(
    ear: Option<&Ear>,
    source: [f32; 3],
    source_velocity: [f32; 3],
    volume: f32,
    spatial: Option<&SoundSpatial>,
) -> Heard {
    let open = Heard {
        gain: volume,
        pan: 0.0,
        lowpass_hz: OPEN_HZ,
        pitch: 1.0,
    };
    let Some(ear) = ear else {
        return open;
    };
    let mut d = [
        source[0] - ear.position[0],
        source[1] - ear.position[1],
        source[2] - ear.position[2],
    ];
    if ear.scale != 1.0 && ear.scale.is_finite() && ear.scale > 0.0 {
        d = d.map(|v| v / ear.scale);
    }
    let dist = dot(d, d).sqrt();
    let Some(sp) = spatial else {
        let gain = volume * ear.volume / (1.0 + dist);
        if dist < 1e-6 {
            return Heard { gain, ..open };
        }
        let pan = (dot(d, right_axis(ear.rotation)) / dist).clamp(-1.0, 1.0);
        return Heard { gain, pan, ..open };
    };
    let min = sp.min_distance.max(1e-3);
    let max = sp.max_distance.max(min);
    let clamped = dist.clamp(min, max);
    let falloff = match sp.rolloff {
        Rolloff::Inverse => min / clamped,
        Rolloff::Linear => {
            if max > min {
                1.0 - (clamped - min) / (max - min)
            } else {
                1.0
            }
        }
        Rolloff::Constant => 1.0,
    };
    let gain = volume * ear.volume * falloff;
    if dist < 1e-6 {
        return Heard { gain, ..open };
    }
    let u = [d[0] / dist, d[1] / dist, d[2] / dist];
    // Narrow the stereo image inside min_distance so a sound at the head does not jump sides.
    let width = (dist / min).min(1.0);
    let pan = (dot(u, rotate(ear.rotation, [1.0, 0.0, 0.0])) * width).clamp(-1.0, 1.0);
    let behind = (-dot(u, rotate(ear.rotation, [0.0, 0.0, -1.0]))).max(0.0);
    let lowpass_hz = OPEN_HZ / (1.0 + 4.0 * sp.rear_muffle.clamp(0.0, 1.0) * behind);
    let pitch = if sp.doppler > 0.0 {
        let c = SPEED_OF_SOUND;
        let k = sp.doppler;
        // Positive when moving toward the other.
        let listener_in = dot(ear.velocity, u) * k;
        let source_in = -dot(source_velocity, u) * k;
        ((c + listener_in) / (c - source_in).max(1.0)).clamp(0.5, 2.0)
    } else {
        1.0
    };
    Heard {
        gain,
        pan,
        lowpass_hz,
        pitch,
    }
}

pub struct AudioModule;

impl Module for AudioModule {
    fn name(&self) -> &'static str {
        "audio"
    }
    fn register(&self, r: &mut Registry) {
        r.register_component::<AudioSource>();
        r.register_component::<AudioListener>();
        r.register_component::<SoundSpatial>();
        r.register_component::<SoundPitch>();
        r.register_component::<Music>();
        r.register_component::<MusicCues>();
        r.register_component::<MusicBar>();
        r.set_check("MusicCues", cues::check_cues);
        r.register_component::<SoundBus>();
        r.register_component::<SoundVariants>();
        r.register_component::<SoundCues>();
        r.register_component::<SoundField>();
        r.register_component::<SoundHead>();
        r.register_component::<ReverbZone>();
        r.register_component::<SoundOcclusion>();
        r.register_resource::<AudioMix>();
        r.register_resource::<SoundCounts>();
    }
    fn init(&self, world: &mut World) -> engine_core::error::Result<()> {
        debug::install(world);
        // A destroyed entity's `OnDestroy` cues are read while it still exists.
        engine_core::module::DestroyHooks::add(world, oneshot::destroy_cues);
        // The entities just loaded are not newcomers; whatever is added from here on is.
        let since = world.increment_change_tick();
        world.insert_resource(Newcomers {
            since,
            waiting: BTreeSet::new(),
        });
        Ok(())
    }
    /// The `OnStart` sources that wait for their first tick, when a scene change, an add or a
    /// spawn between two ticks left some: without them a restored run would not start them.
    fn save(&self, world: &World) -> Option<Vec<u8>> {
        let n = world.get_resource::<Newcomers>()?;
        let mut waiting = n.waiting.clone();
        let mut q = world.try_query::<(&SceneId, Ref<AudioSource>)>()?;
        waiting.extend(n.added(q.iter(world), world.read_change_tick()));
        if waiting.is_empty() {
            return None;
        }
        serde_json::to_vec(&waiting).ok()
    }
    fn load(&self, world: &mut World, bytes: &[u8]) -> engine_core::error::Result<()> {
        // Written by `save` above; a damaged list only leaves those sounds out.
        if let (Ok(waiting), Some(mut n)) = (
            serde_json::from_slice(bytes),
            world.get_resource_mut::<Newcomers>(),
        ) {
            n.waiting = waiting;
        }
        Ok(())
    }
    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(
            (play_sounds, music::advance_music)
                .chain()
                .in_set(engine_core::sets::EffectsSet::Audio),
        );
    }
    fn carry_over(&self, old: &mut World, new: &mut World) {
        cues::carry(old, new);
        // Everything in the new scene starts now, though the tick counter goes on.
        let mut q = new.query::<(&SceneId, &AudioSource)>();
        let all: BTreeSet<u64> = q
            .iter(new)
            .filter(|(_, s)| s.trigger == SoundTrigger::OnStart)
            .map(|(id, _)| id.0)
            .collect();
        if let Some(mut n) = new.get_resource_mut::<Newcomers>() {
            n.waiting = all;
        }
    }
}

/// `OnStart` sources that came into a running game (a scene change, `SceneAdd`, a spawn, a
/// world cell) and have not started yet (decision 0777). Not scene state: [`AudioModule`]
/// saves what waits.
#[derive(Resource)]
struct Newcomers {
    /// Sources added after this change tick are not known yet.
    since: Tick,
    /// Scene ids. One that is off, or in a cell that is not live, waits until it is on.
    waiting: BTreeSet<u64>,
}

impl Newcomers {
    /// Those of `sources` added since the last look that start by themselves.
    fn added<'a>(
        &self,
        sources: impl Iterator<Item = (&'a SceneId, Ref<'a, AudioSource>)>,
        now: Tick,
    ) -> Vec<u64> {
        sources
            .filter(|(_, s)| s.trigger == SoundTrigger::OnStart && s.added().is_newer_than(self.since, now))
            .map(|(id, _)| id.0)
            .collect()
    }
}

pub(crate) fn place(world: &World, e: Entity) -> ([f32; 3], [f32; 4]) {
    let t = world.get::<Transform>(e).copied().unwrap_or_default();
    let p = world
        .get::<Position>(e)
        .map_or([t.translation.x, t.translation.y, t.translation.z], |p| {
            [p.x, p.y, p.z]
        });
    // With cell positions every place is heard in the listener's cell (decision 0379).
    let p = in_hearing_cell(world, engine_core::frame::cell_of(world, e), p);
    (p, [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w])
}

/// The place `p` of cell `cell`, measured from the listener's cell when there is one.
pub(crate) fn in_hearing_cell(world: &World, cell: [i32; 3], p: [f32; 3]) -> [f32; 3] {
    use engine_core::frame::CellPoint;
    match world.get_resource::<HearingCell>() {
        Some(h) => CellPoint::new(cell, p).minus(&CellPoint::new(h.cell, [0.0; 3]), h.cell_m),
        None => p,
    }
}

/// The listener's cell, when the world has cell positions (decision 0379): every place is
/// heard relative to it, so sounds next to a listener 5,000 km out are placed exactly. Put in
/// the world by [`listener_ear`]; not simulation state.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct HearingCell {
    pub cell: [i32; 3],
    pub cell_m: f32,
}

/// Rotates (1, 0, 0) by quaternion q (x, y, z, w), using only + - *.
fn right_axis(q: [f32; 4]) -> [f32; 3] {
    let [x, y, z, w] = q;
    [
        1.0 - 2.0 * (y * y + z * z),
        2.0 * (x * y + w * z),
        2.0 * (x * z - w * y),
    ]
}

/// A listener: (position, rotation quaternion) and master gain.
pub type Listener = (([f32; 3], [f32; 4]), f32);

/// Gain and pan of a source heard by a listener (the original rule; see [`hear`]).
pub fn spatialize(listener: Option<Listener>, source: [f32; 3], volume: f32) -> (f32, f32) {
    let ear = listener.map(|((position, rotation), volume)| Ear {
        position,
        rotation,
        velocity: [0.0; 3],
        volume,
        scale: 1.0,
    });
    let h = hear(ear.as_ref(), source, [0.0; 3], volume, None);
    (h.gain, h.pan)
}

/// The `SoundHead` of the listener of `world` (the same entity [`listener_ear`] picks).
pub fn listener_head(world: &mut World) -> Option<SoundHead> {
    let mut lq =
        world.query_filtered::<(&SceneId, Option<&SoundHead>), (With<AudioListener>, Without<Off>)>();
    lq.iter(world)
        .min_by_key(|(id, _)| id.0)
        .and_then(|(_, h)| h.copied())
}

/// The listener of `world` (lowest scene id with an `AudioListener`), from its entity pose.
pub fn listener_ear(world: &mut World) -> Option<Ear> {
    let mut lq = world.query_filtered::<(Entity, &SceneId, &AudioListener), Without<Off>>();
    let (e, l) = lq
        .iter(world)
        .min_by_key(|(_, id, _)| id.0)
        .map(|(e, _, l)| (e, l.volume))?;
    match engine_core::frame::cell_m(world) {
        Some(cell_m) => {
            let cell = engine_core::frame::cell_of(world, e);
            if world
                .get_resource::<HearingCell>()
                .is_none_or(|h| h.cell != cell || h.cell_m != cell_m)
            {
                world.insert_resource(HearingCell { cell, cell_m });
            }
        }
        None => {
            if world.contains_resource::<HearingCell>() {
                world.remove_resource::<HearingCell>();
            }
        }
    }
    let (position, rotation) = place(world, e);
    Some(Ear {
        position,
        rotation,
        velocity: [0.0; 3],
        volume: l,
        scale: engine_core::frame::view_scale(world, e),
    })
}

type SourceQuery = QueryState<
    (
        Entity,
        &'static SceneId,
        &'static AudioSource,
        Option<&'static SoundSpatial>,
        Option<&'static SoundPitch>,
        Option<&'static SoundBus>,
        Option<&'static SoundVariants>,
    ),
    Without<Off>,
>;

type AddedQuery = QueryState<(&'static SceneId, Ref<'static, AudioSource>)>;

/// Puts the `OnStart` sources added since the last tick on the waiting list, and takes those
/// off it that are gone.
fn meet_newcomers(world: &mut World, q: &mut AddedQuery) {
    let now = world.increment_change_tick();
    let Some(mut n) = world.remove_resource::<Newcomers>() else {
        return;
    };
    let added = n.added(q.iter(world), now);
    n.waiting.extend(added);
    n.since = now;
    if !n.waiting.is_empty() {
        let here: BTreeSet<u64> = q.iter(world).map(|(id, _)| id.0).collect();
        n.waiting.retain(|id| here.contains(id));
    }
    world.insert_resource(n);
}

/// `Local` query states, kept between ticks: a scene with no sounds pays no allocation per
/// tick (the script budgets count them, decision 0363).
fn play_sounds(
    world: &mut World,
    mut source_query: Local<SourceQuery>,
    mut cue_query: Local<oneshot::CueQuery>,
    mut added_query: Local<AddedQuery>,
) {
    let tick = world.resource::<SimClock>().tick;
    meet_newcomers(world, &mut added_query);
    #[allow(clippy::type_complexity)]
    let sources: Vec<(
        u64,
        Entity,
        AudioSource,
        Option<SoundSpatial>,
        Option<SoundPitch>,
        Option<String>,
        Option<SoundVariants>,
    )> = source_query
        .iter(world)
        // Owned copies: the world is borrowed again below to read places and the log.
        .map(|(e, id, s, sp, pi, b, v)| {
            (
                id.0,
                e,
                s.clone(),
                sp.copied(),
                pi.copied(),
                b.map(|b| b.bus.clone()),
                v.cloned(),
            )
        })
        .collect();
    let cued = oneshot::cued(world, &mut cue_query);
    let events = oneshot::TickEvents::read(world, tick, !sources.is_empty() || !cued.is_empty());
    if sources.is_empty() && cued.is_empty() && events.requests.is_empty() {
        return;
    }
    let ear = listener_ear(world);
    play_sources(world, tick, ear.as_ref(), &events, sources);
    oneshot::serve(
        world,
        &oneshot::Serve {
            tick,
            ear: ear.as_ref(),
        },
        &events,
        cued,
    );
}

/// The `AudioSource` triggers of this tick.
#[allow(clippy::type_complexity)]
fn play_sources(
    world: &mut World,
    tick: u64,
    ear: Option<&Ear>,
    events: &oneshot::TickEvents,
    mut sources: Vec<(
        u64,
        Entity,
        AudioSource,
        Option<SoundSpatial>,
        Option<SoundPitch>,
        Option<String>,
        Option<SoundVariants>,
    )>,
) {
    if sources.is_empty() {
        return;
    }
    sources.sort_by_key(|s| s.0);
    let actions = world.get_resource::<ActionState>().cloned().unwrap_or_default();
    // An entity switched back on this tick starts again (decision 0342).
    let came_on = |id: u64| world.get_resource::<OffChanges>().is_some_and(|c| c.came_on(id));
    let new = |id: u64| {
        world
            .get_resource::<Newcomers>()
            .is_some_and(|n| n.waiting.contains(&id))
    };
    let mut fired = Vec::new();
    for (id, e, s, spatial, pitch, bus, variants) in &sources {
        let fire = match &s.trigger {
            SoundTrigger::OnStart => tick == 0 || came_on(*id) || new(*id),
            SoundTrigger::OnCollision => events.involves("collision_started", *id),
            SoundTrigger::OnJump => events.involves("jump", *id),
            SoundTrigger::OnAction { action } => actions.just_pressed(action),
        };
        if fire {
            fired.push((*id, *e, s, spatial, pitch, bus, variants));
        }
    }
    if let Some(mut n) = world.get_resource_mut::<Newcomers>()
        && !n.waiting.is_empty()
    {
        for (id, ..) in &fired {
            n.waiting.remove(id);
        }
    }
    let mut played = Vec::new();
    for (id, e, s, spatial, pitch, bus, variants) in fired {
        let (pos, _) = place(world, e);
        let mut sound = s.sound.clone();
        let mut volume = s.volume;
        let mut rate = pitch.map(|p| p.rate);
        if let (Some(v), Some(mut rng)) = (variants, world.get_resource_mut::<SimRng>()) {
            let (pick, pitch_mul, volume_mul) = oneshot::draw(v, &mut rng);
            if let Some(i) = pick {
                sound = v.sounds[i].clone();
            }
            // A variant's pitch multiplies the entity's `SoundPitch`.
            rate = Some(rate.unwrap_or(1.0) * pitch_mul);
            volume *= volume_mul;
        }
        let h = hear(ear, pos, [0.0; 3], volume, spatial.as_ref());
        let mut detail = json!({ "sound": sound, "gain": h.gain, "pan": h.pan, "looping": s.looping });
        if spatial.is_some() {
            detail["lowpass_hz"] = json!(h.lowpass_hz);
        }
        if let Some(r) = rate {
            detail["pitch"] = json!(r);
        }
        if let Some(b) = bus {
            detail["bus"] = json!(b);
        }
        played.push((id, detail));
    }
    let mut log = world.resource_mut::<EventLog>();
    for (id, detail) in played {
        log.push(tick, "sound", Some(id), None, detail);
    }
}

/// Built-in sounds as mono samples at 44.1 kHz (generated, so no files are needed). `libm`
/// math, so they are the same bits on every platform and a mixdown hash can be pinned.
pub fn builtin_samples(name: &str) -> Option<Vec<f32>> {
    const RATE: f32 = 44_100.0;
    let n = |secs: f32| (secs * RATE) as usize;
    let tau = std::f32::consts::TAU;
    Some(match name {
        "beep" => (0..n(0.15))
            .map(|i| libm::sinf(tau * 880.0 * i as f32 / RATE) * 0.4 * (1.0 - i as f32 / n(0.15) as f32))
            .collect(),
        "jump" => (0..n(0.25))
            .map(|i| {
                let t = i as f32 / RATE;
                libm::sinf(tau * (300.0 * t + 1200.0 * t * t)) * 0.35 * (1.0 - t / 0.25)
            })
            .collect(),
        "thud" => {
            let mut s: u32 = 0x1234_5678;
            (0..n(0.2))
                .map(|i| {
                    s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let noise = (s >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
                    let t = i as f32 / RATE;
                    (noise * 0.3 + libm::sinf(tau * 70.0 * t) * 0.5) * libm::expf(-t * 25.0)
                })
                .collect()
        }
        _ => return None,
    })
}

/// Encodes mono samples as a 16-bit PCM WAV file.
pub fn wav_bytes(samples: &[f32], rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    b
}

/// Loads a sound for the player: decoded whole, or, when `stream` is on and the file's
/// sidecar says `"streaming": true`, kept encoded and decoded while it plays (decision 0509).
pub fn load_clip(sound: &str, base_dir: &Path, stream: bool) -> Result<clip::Clip, String> {
    let is_file = !sound.starts_with("builtin:") && !sound.starts_with("bank:");
    // No decoder thread on WebAssembly: every file is decoded whole there.
    #[cfg(not(target_arch = "wasm32"))]
    if stream && is_file {
        let path = base_dir.join(sound);
        if clip::wants_streaming(&path).map_err(|e| format!("cannot load sound {sound}: {e}"))? {
            let bytes =
                engine_host::files::read(&path).map_err(|e| format!("cannot load sound {sound}: {e}"))?;
            return clip::streamed(bytes, sound);
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (stream, is_file);
    load_sound(sound, base_dir).map(|d| clip::Clip::Decoded(Box::new(d)))
}

/// Loads a sound as kira data (no audio device needed): a `builtin:` name or a WAV/OGG file.
pub fn load_sound(
    sound: &str,
    base_dir: &Path,
) -> Result<kira::sound::static_sound::StaticSoundData, String> {
    use kira::sound::static_sound::StaticSoundData;
    if let Some(name) = sound.strip_prefix("bank:") {
        return Err(format!("no sound `{name}` in the game's SoundBank"));
    }
    if let Some(name) = sound.strip_prefix("builtin:") {
        let samples = builtin_samples(name)
            .or_else(|| music::builtin_stem(name))
            .ok_or_else(|| {
                format!(
                    "unknown built-in sound `{name}`; built-ins are beep, jump, thud, music_pad, \
                 music_bass, music_drums, music_lead"
                )
            })?;
        return StaticSoundData::from_cursor(std::io::Cursor::new(wav_bytes(&samples, 44_100)))
            .map_err(|e| format!("cannot decode built-in sound: {e}"));
    }
    // Read through the game file layer (decision 0563), then decoded as `from_file` does.
    let bytes = engine_host::files::read(&base_dir.join(sound))
        .map_err(|e| format!("cannot load sound {sound}: {e}"))?;
    #[cfg(not(target_arch = "wasm32"))]
    let data = clip::decoded(bytes, clip::MAX_DECODED_FRAMES);
    #[cfg(target_arch = "wasm32")]
    let data = StaticSoundData::from_cursor(std::io::Cursor::new(bytes)).map_err(|e| e.to_string());
    let data = data.map_err(|e| format!("cannot load sound {sound}: {e}"))?;
    clip::playable(data.frames.len(), data.sample_rate)
        .map_err(|e| format!("cannot load sound {sound}: {e}"))?;
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_ecs::system::RunSystemOnce;

    #[test]
    fn builtin_sounds_decode_through_kira_without_a_device() {
        for name in ["beep", "jump", "thud"] {
            let data = load_sound(&format!("builtin:{name}"), Path::new(".")).unwrap();
            assert_eq!(data.sample_rate, 44_100);
            assert!(data.frames.len() > 1000);
        }
    }

    #[test]
    fn wav_files_decode() {
        let dir = std::env::temp_dir().join(format!("sproutyard-audio-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("t.wav"),
            wav_bytes(&builtin_samples("beep").unwrap(), 44_100),
        )
        .unwrap();
        let data = load_sound("t.wav", &dir).unwrap();
        assert_eq!(data.frames.len(), builtin_samples("beep").unwrap().len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn panning_follows_the_listener() {
        let listener = Some((([0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]), 1.0));
        let (g, p) = spatialize(listener, [3.0, 0.0, 0.0], 1.0);
        assert_eq!((g, p), (0.25, 1.0));
        let (_, p) = spatialize(listener, [-2.0, 0.0, 0.0], 1.0);
        assert_eq!(p, -1.0);
        let (_, p) = spatialize(listener, [0.0, 0.0, -5.0], 1.0);
        assert_eq!(p, 0.0);
    }

    fn ear(rotation: [f32; 4]) -> Ear {
        Ear {
            position: [0.0; 3],
            rotation,
            velocity: [0.0; 3],
            volume: 1.0,
            scale: 1.0,
        }
    }

    #[test]
    fn a_larger_listener_hears_distances_shorter() {
        let mut big = ear([0.0, 0.0, 0.0, 1.0]);
        big.scale = 10.0;
        let near = hear(
            Some(&ear([0.0, 0.0, 0.0, 1.0])),
            [1.0, 0.0, 0.0],
            [0.0; 3],
            1.0,
            None,
        );
        let far = hear(Some(&big), [10.0, 0.0, 0.0], [0.0; 3], 1.0, None);
        assert_eq!(near, far);
    }

    #[test]
    fn distance_curves() {
        let e = ear([0.0, 0.0, 0.0, 1.0]);
        let sp = SoundSpatial {
            min_distance: 2.0,
            max_distance: 10.0,
            rolloff: Rolloff::Inverse,
            rear_muffle: 0.0,
            doppler: 0.0,
        };
        let g = |d: f32, sp: &SoundSpatial| hear(Some(&e), [0.0, 0.0, -d], [0.0; 3], 1.0, Some(sp)).gain;
        assert_eq!(g(1.0, &sp), 1.0);
        assert_eq!(g(4.0, &sp), 0.5);
        assert_eq!(g(40.0, &sp), 0.2);
        let lin = SoundSpatial {
            rolloff: Rolloff::Linear,
            ..sp
        };
        assert_eq!(g(6.0, &lin), 0.5);
        assert_eq!(g(12.0, &lin), 0.0);
        let flat = SoundSpatial {
            rolloff: Rolloff::Constant,
            ..sp
        };
        assert_eq!(g(9.0, &flat), 1.0);
    }

    #[test]
    fn behind_is_muffled_and_turning_the_head_moves_the_sound() {
        let sp = SoundSpatial {
            rear_muffle: 1.0,
            ..SoundSpatial::default()
        };
        let front = ear([0.0, 0.0, 0.0, 1.0]);
        let h = hear(Some(&front), [0.0, 0.0, -5.0], [0.0; 3], 1.0, Some(&sp));
        assert_eq!((h.pan, h.lowpass_hz), (0.0, OPEN_HZ));
        let h = hear(Some(&front), [0.0, 0.0, 5.0], [0.0; 3], 1.0, Some(&sp));
        assert_eq!(h.lowpass_hz, 4_000.0);
        // Head turned 90 degrees left (about +Y): the sound ahead is now on the right.
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let left = ear([0.0, s, 0.0, s]);
        let h = hear(Some(&left), [0.0, 0.0, -5.0], [0.0; 3], 1.0, Some(&sp));
        assert!((h.pan - 1.0).abs() < 1e-5, "{h:?}");
        assert!((h.lowpass_hz - OPEN_HZ).abs() < 1.0);
        // Inside min_distance the image narrows instead of jumping sides.
        let h = hear(Some(&front), [0.25, 0.0, 0.0], [0.0; 3], 1.0, Some(&sp));
        assert!((h.pan - 0.25).abs() < 1e-5);
    }

    #[test]
    fn doppler_raises_pitch_when_approaching() {
        let sp = SoundSpatial {
            doppler: 1.0,
            ..SoundSpatial::default()
        };
        let e = ear([0.0, 0.0, 0.0, 1.0]);
        let toward = hear(Some(&e), [0.0, 0.0, -10.0], [0.0, 0.0, 34.3], 1.0, Some(&sp));
        assert!((toward.pitch - 1.0 / 0.9).abs() < 1e-4, "{toward:?}");
        let away = hear(Some(&e), [0.0, 0.0, -10.0], [0.0, 0.0, -34.3], 1.0, Some(&sp));
        assert!(away.pitch < 1.0);
        let off = hear(
            Some(&e),
            [0.0, 0.0, -10.0],
            [0.0, 0.0, 34.3],
            1.0,
            Some(&SoundSpatial::default()),
        );
        assert_eq!(off.pitch, 1.0);
    }

    #[test]
    fn bank_sounds_convert_and_unknown_bank_names_explain() {
        let sound = BankSound {
            rate: 22_050,
            samples: std::sync::Arc::from(vec![0.5, -0.25]),
        };
        let d = player::bank_data(&sound);
        assert_eq!(d.sample_rate, 22_050);
        assert_eq!(d.frames.len(), 2);
        assert_eq!((d.frames[1].left, d.frames[1].right), (-0.25, -0.25));
        let e = load_sound("bank:wind", Path::new(".")).err().unwrap();
        assert!(e.contains("SoundBank"), "{e}");
    }

    #[test]
    fn sound_pitch_reaches_the_log() {
        let mut world = World::new();
        world.insert_resource(SimClock::default());
        world.insert_resource(EventLog::default());
        world.spawn((
            SceneId(7),
            AudioSource {
                sound: "bank:wind".into(),
                volume: 0.5,
                looping: true,
                trigger: SoundTrigger::OnStart,
            },
            SoundPitch { rate: 1.25 },
        ));
        world.run_system_once(play_sounds).unwrap();
        let log = world.resource::<EventLog>();
        let e = log.since(0).find(|e| e.kind == "sound").unwrap();
        assert_eq!(e.detail["sound"], "bank:wind");
        assert_eq!(e.detail["pitch"], 1.25);
    }

    #[test]
    fn music_stems_decode() {
        let d = load_sound("builtin:music_drums", Path::new(".")).unwrap();
        assert_eq!(d.frames.len(), 176_400);
    }
}
