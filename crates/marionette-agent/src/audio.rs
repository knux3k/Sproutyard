//! Audio operations (decision 0075): steer layered music, and hear the mix as numbers. An
//! agent cannot listen, so `audio_mix` reports what the listener hears from every source
//! (gain, pan, low-pass, behind or not) and every music layer's level, and `audio_render`
//! (decision 0495) renders the whole mix offline through the player's own code.

use crate::edit::{EditOutput, EditTarget, apply};
use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, codes, op, write_atomic};
use marionette_audio::{
    AudioMix, AudioSource, BusLevel, MixReport, Music, SoundSpatial, analyze_mix, hear, listener_ear,
};
use marionette_core::scene::SceneId;
use marionette_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "audio_music",
            "Steer an entity's layered Music: set `intensity` (layers whose `at` is at most it \
             fade in), `playing`, `volume` or `fade` seconds. Target: `scene` or `session`.",
            true,
            music,
        ),
        op(
            "audio_mix",
            "What the listener hears now (session) or after `ticks` (scene), as numbers: per \
             AudioSource its gain, pan (-1 left .. 1 right), low-pass hertz and whether it is \
             behind; per Music layer its level and gain; per AudioMix bus its gain through \
             parents and duck rule. Sorted loudest first, paged by `limit`.",
            false,
            mix,
        ),
        op(
            "audio_render",
            "Render `ticks` of a scene (or ahead of a session, left unchanged) through the sound \
             player into memory; report peak and RMS per channel, band RMS, clipping, clicks, \
             onsets (tick, level), mixer bus gains and ducking, voice limit counts (started, stolen, \
             dropped) and a hash; optionally a WAV.",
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
    /// Seconds for a full layer fade.
    pub fade: Option<f32>,
}

fn music(agent: &mut Agent, input: MusicInput) -> Result<EditOutput, Errors> {
    let engine = agent.engine().clone();
    let registry = engine.registry();
    let id = input.id;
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
        let mut m: Music = registry.value_from_json("Music", v).map_err(|m| {
            Errors::from(
                Diagnostic::error(codes::BAD_INPUT, format!("entity {id} has an invalid Music: {m}"))
                    .entity(id),
            )
        })?;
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
        e.components.insert("Music".into(), registry.to_json(&m));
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
}

#[derive(Serialize, JsonSchema)]
pub struct HeardLayer {
    pub id: u64,
    pub layer: usize,
    pub sound: String,
    pub level: f32,
    pub gain: f32,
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
    /// The `AudioMix` buses (empty without one): gain through parents and the duck rule.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub buses: Vec<MixBus>,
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
        let game_paused = marionette_core::time::paused_now(world);
        let ear = listener_ear(world);
        let mut q = world.query::<(
            bevy_ecs::entity::Entity,
            &SceneId,
            &AudioSource,
            Option<&SoundSpatial>,
        )>();
        let found: Vec<(bevy_ecs::entity::Entity, u64, AudioSource, Option<SoundSpatial>)> = q
            .iter(world)
            .map(|(e, id, s, sp)| (e, id.0, s.clone(), sp.copied()))
            .collect();
        let mut sources: Vec<HeardSource> = found
            .into_iter()
            .map(|(e, id, s, sp)| {
                let t = world
                    .get::<marionette_core::spatial::Transform>(e)
                    .copied()
                    .unwrap_or_default();
                let pos = world
                    .get::<marionette_core::builtin::Position>(e)
                    .map_or([t.translation.x, t.translation.y, t.translation.z], |p| {
                        [p.x, p.y, p.z]
                    });
                let h = hear(ear.as_ref(), pos, [0.0; 3], s.volume, sp.as_ref());
                let behind = ear.is_some_and(|ear| {
                    let probe = SoundSpatial {
                        rear_muffle: 1.0,
                        ..SoundSpatial::default()
                    };
                    hear(Some(&ear), pos, [0.0; 3], 1.0, Some(&probe)).lowpass_hz < marionette_audio::OPEN_HZ
                });
                HeardSource {
                    id,
                    sound: s.sound,
                    gain: h.gain,
                    pan: h.pan,
                    lowpass_hz: h.lowpass_hz,
                    behind,
                    spatial: sp.is_some(),
                }
            })
            .collect();
        sources.sort_by(|a, b| b.gain.total_cmp(&a.gain).then(a.id.cmp(&b.id)));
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
        Ok(MixOutput {
            tick: sim.tick(),
            listener: ear.is_some(),
            sources,
            more,
            music,
            buses,
        })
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
    /// A player's settings file: its `volume.<bus>` values apply, as in a window.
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
    pub voices: marionette_audio::VoiceStats,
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
    let volumes = match &input.settings {
        Some(f) => {
            marionette_settings::HostSettings::for_project(Some(agent.resolve(f)?), agent.root()).volumes()
        }
        None => Vec::new(),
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
                sim.world.resource::<marionette_core::EventLog>().clone(),
            )
        });
        let mix = marionette_audio::render_with(sim, ticks, rate, &volumes);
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
            &marionette_synth::wav_stereo_bytes(&mix.frames, mix.rate),
        )?;
    }
    Ok(RenderOutput {
        from_tick,
        ticks,
        report: analyze_mix(&mix.frames, mix.rate, mix.dt, limit),
        hash: marionette_synth::hash_frames(&mix.frames),
        wav: input.wav,
        problems: mix.problems,
        buses: mix.buses,
        voices: mix.voices,
    })
}
