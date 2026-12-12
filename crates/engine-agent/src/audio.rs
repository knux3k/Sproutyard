//! Audio operations (decision 0075): steer layered music, and hear the mix as numbers. An
//! agent cannot listen, so `audio_mix` reports what the listener hears from every source
//! (gain, pan, low-pass, behind or not) and every music layer's level, and `audio_render`
//! (decision 0495) renders the whole mix offline through the player's own code.

use crate::edit::{EditOutput, EditTarget, apply};
use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, codes, op, write_atomic};
use engine_audio::{
    AudioMix, AudioSource, BusLevel, MAX_VOICES, MixReport, Music, MusicBar, MusicCues, SoundCounts,
    SoundField, SoundOcclusion, SoundSpatial, Space, analyze_mix, field_count, field_heard, hear,
    listener_ear, occlude, space_at, wall_between,
};
use engine_core::scene::SceneId;
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "audio_music",
            "Steer an entity's layered Music: `intensity` (layers whose `at` is at most it fade \
             in), `playing`, `volume`, `fade` seconds. With MusicCues `section` and intensity \
             land on the next bar line, `stinger` on the next beat, `crossfade_to` (a Music id) \
             on the next bar (at once without cues). Target: `scene` or `session`.",
            true,
            music,
        ),
        op(
            "audio_mix",
            "What the listener hears now (session) or after `ticks` (scene), as numbers: per \
             AudioSource its gain, pan (-1 left .. 1 right), low-pass hertz, whether it is \
             behind and (with SoundOcclusion) behind a wall; the listener's ReverbZone space; \
             per Music layer its level and gain, with MusicCues its `bars`; per AudioMix bus its gain through \
             parents and duck rule. Sorted loudest first, paged by `limit`. `voices`: how many \
             would sound (real), keep time silently, and the SoundField counts.",
            false,
            mix,
        ),
        op(
            "audio_render",
            "Render `ticks` of a scene (or ahead of a session, left unchanged) through the sound \
             player into memory; report peak and RMS per channel, band RMS, clipping, clicks, \
             onsets (tick, level), mixer bus gains and ducking, voice limit counts (started, stolen, \
             dropped, occluded, rays), the reverb space and a hash; optionally a WAV.",
            false,
            render,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
pub struct MusicInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub id: u64,
    pub intensity: Option<f32>,
    pub playing: Option<bool>,
    pub volume: Option<f32>,
    /// Seconds for a full layer fade (with `crossfade_to`: both).
    pub fade: Option<f32>,
    /// A `MusicCues` section.
    pub section: Option<String>,
    /// A `MusicCues` stinger.
    pub stinger: Option<String>,
    /// Another Music's id: this one fades out, that one in.
    pub crossfade_to: Option<u64>,
}

fn music(agent: &mut Agent, input: MusicInput) -> Result<EditOutput, Errors> {
    let engine = agent.engine().clone();
    let registry = engine.registry();
    let id = input.id;
    let bad = |m: String| Errors::from(Diagnostic::error(codes::BAD_INPUT, m).entity(id));
    let (target, diff) = apply(agent, &input.target, |scene, shown| {
        let e = scene.entities.iter_mut().find(|e| e.id == id).ok_or_else(|| {
            Errors::from(
                Diagnostic::error(codes::NO_ENTITY, format!("{shown} has no entity {id}")).entity(id),
            )
        })?;
        let v = e.components.get("Music").ok_or_else(|| {
            Errors::from(
                Diagnostic::error(codes::BAD_INPUT, format!("entity {id} has no Music"))
                    .entity(id)
                    .fix("add one with component_set (layers: sound, at, mix, level 0)"),
            )
        })?;
        let mut m: Music = registry
            .value_from_json("Music", v)
            .map_err(|m| bad(format!("entity {id} has an invalid Music: {m}")))?;
        if let Some(x) = input.intensity {
            m.intensity = x;
        }
        if let Some(x) = input.playing {
            m.playing = x;
        }
        if let Some(x) = input.volume {
            m.volume = x.max(0.0);
        }
        if let Some(x) = input.fade {
            m.fade = x.max(0.0);
        }
        let cues: Option<MusicCues> = match e.components.get("MusicCues") {
            Some(v) => Some(
                registry
                    .value_from_json("MusicCues", v)
                    .map_err(|m| bad(format!("entity {id} has an invalid MusicCues: {m}")))?,
            ),
            None => None,
        };
        let cued = input.section.is_some() || input.stinger.is_some() || input.crossfade_to.is_some();
        let mut crossfade_now = None;
        match (&cues, cued) {
            (Some(c), true) => {
                let mut bar: MusicBar = match e.components.get("MusicBar") {
                    Some(v) => registry
                        .value_from_json("MusicBar", v)
                        .map_err(|m| bad(format!("entity {id} has an invalid MusicBar: {m}")))?,
                    None => MusicBar {
                        intensity: m.intensity,
                        ..MusicBar::default()
                    },
                };
                if let Some(name) = &input.section {
                    if c.section(name).is_none() {
                        return Err(bad(format!("entity {id}'s MusicCues has no section `{name}`")));
                    }
                    bar.next.clone_from(name);
                }
                if let Some(name) = &input.stinger {
                    if c.stinger(name).is_none() {
                        return Err(bad(format!("entity {id}'s MusicCues has no stinger `{name}`")));
                    }
                    bar.stinger.clone_from(name);
                }
                if let Some(to) = input.crossfade_to {
                    bar.crossfade_to = to;
                }
                e.components.insert("MusicBar".into(), registry.to_json(&bar));
            }
            (None, true) => {
                if input.section.is_some() || input.stinger.is_some() {
                    return Err(Errors::from(
                        Diagnostic::error(codes::BAD_INPUT, format!("entity {id} has no MusicCues"))
                            .entity(id)
                            .fix("add MusicCues {bpm, beats_per_bar, sections, stingers} with component_set"),
                    ));
                }
                // Without a bar clock a cross-fade starts at once.
                m.playing = false;
                crossfade_now = input.crossfade_to;
            }
            _ => {}
        }
        e.components.insert("Music".into(), registry.to_json(&m));
        if let Some(to) = input.crossfade_to {
            if to == id {
                return Err(bad("`crossfade_to` names the same entity".into()));
            }
            let v = scene
                .entities
                .iter_mut()
                .find(|e| e.id == to)
                .and_then(|e| e.components.get_mut("Music"))
                .ok_or_else(|| bad(format!("`crossfade_to`: entity {to} has no Music")))?;
            let mut other: Music = registry
                .value_from_json("Music", v)
                .map_err(|m| bad(format!("entity {to} has an invalid Music: {m}")))?;
            if let Some(x) = input.fade {
                other.fade = x.max(0.0);
            }
            if crossfade_now.is_some() {
                other.playing = true;
            }
            *v = registry.to_json(&other);
        }
        Ok(())
    })?;
    Ok(EditOutput { target, id, diff })
}

#[derive(Deserialize, JsonSchema)]
pub struct MixInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    /// Most sources to list. Default 20.
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct HeardSource {
    pub id: u64,
    pub sound: String,
    pub gain: f32,
    pub pan: f32,
    pub lowpass_hz: f32,
    pub behind: bool,
    /// Has `SoundSpatial` (otherwise the plain `1 / (1 + distance)` rule).
    pub spatial: bool,
    /// A `SoundField`: the count it stands for now (decision 0507).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<u32>,
    /// Past the voice limit: the player would keep it silent (decision 0506). Shown only when
    /// true.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub silent: bool,
    /// With `SoundOcclusion`: a wall stands between it and the listener now (decision 0500);
    /// gain and low-pass include it. Absent without physics or past the ray cap.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occluded: Option<bool>,
}

/// What the player would do with every source and field listed (decisions 0506, 0507).
#[derive(Serialize, JsonSchema)]
pub struct MixVoices {
    /// The loudest, up to the default voice limit: real voices.
    pub real: usize,
    /// The rest: they keep time silently.
    pub silent: usize,
    /// `SoundField`s.
    pub fields: usize,
    /// Sources those fields stand for (the sum of their counts).
    pub grouped: u64,
}

#[derive(Serialize, JsonSchema)]
pub struct HeardLayer {
    pub id: u64,
    pub layer: usize,
    pub sound: String,
    pub level: f32,
    pub gain: f32,
}

/// Where a piece with `MusicCues` is (decision 0504).
#[derive(Serialize, JsonSchema)]
pub struct MixBar {
    pub id: u64,
    pub section: String,
    /// The intensity its layers follow now.
    pub intensity: f32,
    /// Bar and beat now, counted from 0 since the piece started.
    pub bar: u64,
    pub beat: u64,
    /// Steps until the next bar line has played: a request waiting for it has landed then.
    pub ticks_to_bar: u64,
    /// Requests waiting for a line (section, stinger, cross-fade target), when any.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub next: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub stinger: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub crossfade_to: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// The bar report of one piece, `dt` seconds per tick.
fn bar_of(id: u64, cues: &MusicCues, bar: &MusicBar, dt: f64) -> MixBar {
    let (bar_s, beat_s) = (cues.bar_seconds(), cues.beat_seconds());
    // `tick` counts the ticks already played: the next step plays music tick `tick`.
    let now = bar.tick as f64 * dt;
    let ticks_to_bar = (bar.tick..bar.tick.saturating_add(200_000))
        .find(|&t| t > 0 && engine_audio::cues::on_line(t, dt, bar_s))
        .map_or(0, |t| t - bar.tick + 1);
    MixBar {
        id,
        section: bar.section.clone(),
        intensity: bar.intensity,
        bar: (now / bar_s + 1e-9).floor() as u64,
        beat: (now / beat_s + 1e-9).floor() as u64,
        ticks_to_bar,
        next: bar.next.clone(),
        stinger: bar.stinger.clone(),
        crossfade_to: bar.crossfade_to,
    }
}

#[derive(Serialize, JsonSchema)]
pub struct MixOutput {
    pub tick: u64,
    /// False when the world has no AudioListener (sources are then heard at their volume).
    pub listener: bool,
    pub sources: Vec<HeardSource>,
    /// Sources left out by `limit`.
    pub more: usize,
    pub music: Vec<HeardLayer>,
    /// Pieces with `MusicCues`: section, bar, beat and waiting requests (decision 0504).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bars: Vec<MixBar>,
    /// The `AudioMix` buses (empty without one): gain through parents and the duck rule.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub buses: Vec<MixBus>,
    pub voices: MixVoices,
    /// The ReverbZone blend at the listener: decay seconds, send level, zones (decision 0499).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<serde_json::Value>")]
    pub space: Option<Space>,
}

#[derive(Serialize, JsonSchema)]
pub struct MixBus {
    pub name: String,
    pub parent: String,
    /// Volume times mute, through the parents. Ducking and a player's own volume come on top
    /// in the player (`audio_render` reports the duck).
    pub gain: f32,
    pub lowpass_hz: f32,
    pub highpass_hz: f32,
    /// The bus whose sounds duck this one, and by how many decibels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duck_when: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duck_db: Option<f32>,
    /// Held by the game's pause now (`pause_with_game` on it or a parent while
    /// `TimeControl` pauses the game). Shown only when true.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
}

fn mix(agent: &mut Agent, input: MixInput) -> Result<MixOutput, Errors> {
    with_world(agent, &input.target, |_, sim, _| {
        let world = &mut sim.world;
        let game_paused = engine_core::time::paused_now(world);
        let ear = listener_ear(world);
        let mut q = world.query::<(
            bevy_ecs::entity::Entity,
            &SceneId,
            &AudioSource,
            Option<&SoundSpatial>,
            Option<&SoundOcclusion>,
        )>();
        #[allow(clippy::type_complexity)]
        let found: Vec<(
            bevy_ecs::entity::Entity,
            u64,
            AudioSource,
            Option<SoundSpatial>,
            Option<SoundOcclusion>,
        )> = q
            .iter(world)
            .map(|(e, id, s, sp, o)| (e, id.0, s.clone(), sp.copied(), o.copied()))
            .collect();
        // Rays for occluded sources, in scene id order, at most four frames' worth.
        let mut rays_left = engine_audio::MAX_OCCLUSION_RAYS * 4;
        let own = engine_audio::listener_body(world);
        let mut found = found;
        found.sort_by_key(|f| f.1);
        let mut sources: Vec<HeardSource> = found
            .into_iter()
            .map(|(e, id, s, sp, o)| {
                let pos = place_of(world, e);
                let mut h = hear(ear.as_ref(), pos, [0.0; 3], s.volume, sp.as_ref());
                let mut occluded = None;
                if let (Some(o), Some(ear)) = (o, ear.as_ref())
                    && rays_left > 0
                {
                    rays_left -= 1;
                    occluded = wall_between(world, e, id, pos, ear, &own);
                    if occluded == Some(true) {
                        h = occlude(h, &o, 1.0);
                    }
                }
                let behind = ear.is_some_and(|ear| {
                    let probe = SoundSpatial {
                        rear_muffle: 1.0,
                        ..SoundSpatial::default()
                    };
                    hear(Some(&ear), pos, [0.0; 3], 1.0, Some(&probe)).lowpass_hz < engine_audio::OPEN_HZ
                });
                HeardSource {
                    id,
                    sound: s.sound,
                    gain: h.gain,
                    pan: h.pan,
                    lowpass_hz: h.lowpass_hz,
                    behind,
                    spatial: sp.is_some(),
                    field: None,
                    silent: false,
                    occluded,
                }
            })
            .collect();
        // Fields: one entry each, heard from their count (decision 0507).
        let counts = world.get_resource::<SoundCounts>().cloned();
        let mut fq = world.query::<(
            bevy_ecs::entity::Entity,
            &SceneId,
            &SoundField,
            Option<&SoundSpatial>,
        )>();
        let fields: Vec<(bevy_ecs::entity::Entity, u64, SoundField, Option<SoundSpatial>)> = fq
            .iter(world)
            .map(|(e, id, f, sp)| (e, id.0, f.clone(), sp.copied()))
            .collect();
        let mut grouped = 0u64;
        for (e, id, f, sp) in &fields {
            let pos = place_of(world, *e);
            let count = field_count(counts.as_ref(), f, pos);
            grouped += u64::from(count);
            let h = field_heard(ear.as_ref(), f, count, pos, sp.as_ref());
            sources.push(HeardSource {
                id: *id,
                sound: f.sound.clone(),
                gain: h.gain,
                pan: h.pan,
                lowpass_hz: h.lowpass_hz,
                behind: h.lowpass_hz < engine_audio::OPEN_HZ,
                spatial: sp.is_some(),
                field: Some(count),
                silent: false,
                occluded: None,
            });
        }
        sources.sort_by(|a, b| b.gain.total_cmp(&a.gain).then(a.id.cmp(&b.id)));
        for s in sources.iter_mut().skip(MAX_VOICES) {
            s.silent = true;
        }
        let real = sources.len().min(MAX_VOICES);
        let voices = MixVoices {
            real,
            silent: sources.len() - real,
            fields: fields.len(),
            grouped,
        };
        let limit = input.limit.unwrap_or(20);
        let more = sources.len().saturating_sub(limit);
        sources.truncate(limit);
        let mut mq = world.query::<(&SceneId, &Music)>();
        let mut music: Vec<HeardLayer> = mq
            .iter(world)
            .flat_map(|(id, m)| {
                m.layers
                    .iter()
                    .enumerate()
                    .map(|(i, l)| HeardLayer {
                        id: id.0,
                        layer: i,
                        sound: l.sound.clone(),
                        level: l.level,
                        gain: m.gain(i),
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        music.sort_by_key(|l| (l.id, l.layer));
        let dt = f64::from(
            world
                .get_resource::<engine_core::builtin::FixedStep>()
                .map_or(engine_core::builtin::DEFAULT_DT, |s| s.dt),
        );
        let mut bq = world.query::<(&SceneId, &MusicCues, &MusicBar)>();
        let mut bars: Vec<MixBar> = bq.iter(world).map(|(id, c, b)| bar_of(id.0, c, b, dt)).collect();
        bars.sort_by_key(|b| b.id);
        let buses = world.get_resource::<AudioMix>().map_or_else(Vec::new, |mix| {
            mix.buses
                .iter()
                .map(|b| MixBus {
                    name: b.name.clone(),
                    parent: b.parent.clone(),
                    gain: mix.chain_gain(&b.name),
                    lowpass_hz: b.lowpass_hz,
                    highpass_hz: b.highpass_hz,
                    duck_when: b.duck.as_ref().map(|d| d.when.clone()),
                    duck_db: b.duck.as_ref().map(|d| d.db),
                    paused: game_paused && mix.held_by_pause(&b.name),
                })
                .collect()
        });
        let space = space_at(world, ear.as_ref());
        Ok(MixOutput {
            tick: sim.tick(),
            listener: ear.is_some(),
            sources,
            more,
            music,
            bars,
            buses,
            voices,
            space,
        })
    })
}

/// Where an entity is, as the audio module places it (`Position` before `Transform`).
fn place_of(world: &bevy_ecs::world::World, e: bevy_ecs::entity::Entity) -> [f32; 3] {
    let t = world
        .get::<engine_core::spatial::Transform>(e)
        .copied()
        .unwrap_or_default();
    world
        .get::<engine_core::builtin::Position>(e)
        .map_or([t.translation.x, t.translation.y, t.translation.z], |p| {
            [p.x, p.y, p.z]
        })
}

#[derive(Deserialize, JsonSchema)]
pub struct RenderInput {
    /// `scene` (with `seed`, `input`) or `session`; `ticks` is how long to render.
    #[serde(flatten)]
    pub target: WorldTarget,
    /// Sample rate, 8000 to 96000 (default 48000).
    pub rate: Option<u32>,
    /// Write the render here as a 16-bit stereo WAV (relative to the project).
    pub wav: Option<String>,
    /// Most onsets to list (default 16, at most 64).
    pub onsets: Option<usize>,
    /// A player's settings file: its `volume.<bus>` values and `audio.direction` apply, as in
    /// a window.
    pub settings: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct RenderOutput {
    /// Tick the render started after (0 for a scene).
    pub from_tick: u64,
    pub ticks: u64,
    #[schemars(with = "serde_json::Value")]
    pub report: MixReport,
    /// Hash of the rendered samples: the same scene, seed, ticks and input give the same
    /// hash on every platform.
    pub hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wav: Option<String>,
    /// Problems the player met (a missing sound file, too many tracks), at most 20.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
    /// Mixer buses at the end: gain, duck now and the most it ducked (with an `AudioMix`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<serde_json::Value>")]
    pub buses: Vec<BusLevel>,
    /// Voice limits at the end: sounds started, voices stolen to make room, sounds dropped,
    /// and which sounds met a limit (decision 0498).
    #[schemars(with = "serde_json::Value")]
    pub voices: engine_audio::VoiceStats,
    /// The ReverbZone blend at the listener at the end (decision 0499).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<serde_json::Value>")]
    pub space: Option<Space>,
}

fn render(agent: &mut Agent, input: RenderInput) -> Result<RenderOutput, Errors> {
    let rate = input.rate.unwrap_or(48_000);
    if !(8_000..=96_000).contains(&rate) {
        return Err(
            Diagnostic::error(codes::BAD_INPUT, format!("rate {rate} is outside 8000 to 96000")).into(),
        );
    }
    let ticks = input.target.ticks;
    let limit = input.onsets.unwrap_or(16).min(64);
    let (volumes, direction) = match &input.settings {
        Some(f) => {
            let s = engine_settings::HostSettings::for_project(Some(agent.resolve(f)?), agent.root());
            let direction = engine_audio::SoundDirection::from_name(s.sound_direction()).unwrap_or_default();
            (s.volumes(), direction)
        }
        None => (Vec::new(), engine_audio::SoundDirection::Auto),
    };
    let is_session = input.target.session.is_some();
    // The world is loaded at tick 0 (scene) or as it is (session); the render steps it.
    let target = WorldTarget {
        ticks: 0,
        ..input.target
    };
    let (from_tick, mix) = with_world(agent, &target, |_, sim, _| {
        let from_tick = sim.tick();
        // A session is rendered ahead and put back as it was, log included.
        let saved = is_session.then(|| {
            (
                sim.save_state(),
                // Owned copy: the render appends to the live log.
                sim.world.resource::<engine_core::EventLog>().clone(),
            )
        });
        let mix = engine_audio::render_with(sim, ticks, rate, &volumes, direction);
        if let Some((snap, log)) = saved {
            sim.restore(&snap)?;
            sim.world.insert_resource(log);
        }
        let mix = mix.map_err(|m| Errors::from(Diagnostic::error(codes::BAD_INPUT, m)))?;
        Ok((from_tick, mix))
    })?;
    if let Some(w) = &input.wav {
        write_atomic(
            &agent.resolve(w)?,
            w,
            &engine_synth::wav_stereo_bytes(&mix.frames, mix.rate),
        )?;
    }
    Ok(RenderOutput {
        from_tick,
        ticks,
        report: analyze_mix(&mix.frames, mix.rate, mix.dt, limit),
        hash: engine_synth::hash_frames(&mix.frames),
        wav: input.wav,
        problems: mix.problems,
        buses: mix.buses,
        voices: mix.voices,
        space: mix.space,
    })
}
