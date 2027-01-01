//! Built-in components, resources and systems: enough for a scene to simulate something.
//!
//! - `random_impulse`: entities with `RandomImpulse` get a seeded random kick each tick.
//! - `follow`: entities with `Follow` accelerate toward another entity.
//! - `integrate`: `Position += Velocity * dt`.
//! - `hierarchy::place`: entities with `ChildOf` are placed relative to their parent.
//!
//! All arithmetic is plain `f32` add/multiply (no transcendental functions), and every
//! system that consumes randomness visits entities in stable-id order.

use crate::active::Off;
use crate::module::Stage;
use crate::registry::Registry;
use crate::rng::SimRng;
use crate::scene::SceneId;
use crate::sets::{EndSet, LogicSet};
use crate::spatial;
use crate::ui;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;

/// Default tick length when the scene has no `FixedStep` resource.
pub const DEFAULT_DT: f32 = 1.0 / 60.0;

/// A reference to another entity by its stable scene id. Serialized as a bare number.
/// The validator reports a `scene.dangling_ref` error if the id does not exist.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SceneRef(pub u64);

/// World-space position in meters.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct Position {
    /// Meters along x.
    pub x: f32,
    /// Meters along y.
    pub y: f32,
    /// Meters along z.
    pub z: f32,
}

/// Linear velocity in meters per second.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct Velocity {
    /// Meters per second along x.
    pub x: f32,
    /// Meters per second along y.
    pub y: f32,
    /// Meters per second along z.
    pub z: f32,
}

/// Adds a seeded random velocity change of up to `strength` per axis each tick.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct RandomImpulse {
    /// Largest velocity change per axis per tick, in meters per second.
    pub strength: f32,
}

/// Accelerates toward `target` with acceleration `gain * offset`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct Follow {
    /// The entity followed.
    pub target: SceneRef,
    /// Acceleration per meter of offset, per second squared.
    pub gain: f32,
}

/// A movement request in world space, written by one system and read by another without
/// either depending on the other (decision 0232): navigation writes it, a character
/// controller (`PlanetCharacter` in physics) or a game's own system reads it. `velocity` is
/// in m/s; a reader uses the part along the ground and caps it at its own speed. `jump`
/// asks for one jump; the reader sets it back to false.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct MoveIntent {
    /// Wanted velocity in meters per second, world space.
    pub velocity: spatial::Vec3,
    /// One jump is asked for; the reader clears it.
    pub jump: bool,
}

/// Length of one simulation tick in seconds.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct FixedStep {
    /// Seconds per tick (1/60 by default).
    pub dt: f32,
}

/// The longest tick a scene may ask for, in seconds.
pub const MAX_DT: f32 = 1.0;

/// `FixedStep.dt` must be a finite number above 0 and at most [`MAX_DT`]: at 0 a window's
/// catch-up loop never ends, and below 0 a tick never comes.
pub fn check_fixed_step(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(s) = value.downcast_mut::<FixedStep>() else {
        return Err("a value of another type was given for `FixedStep`".to_string());
    };
    if !(s.dt.is_finite() && s.dt > 0.0 && s.dt <= MAX_DT) {
        return Err(format!(
            "dt is {}; give the seconds per tick, above 0 and at most {MAX_DT} (1/60 is 0.016666668)",
            s.dt
        ));
    }
    Ok(())
}

/// Number of ticks simulated so far. Internal; part of the state hash.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SimClock {
    /// Ticks run so far.
    pub tick: u64,
}

/// Registers every built-in type.
pub fn register_builtins(registry: &mut Registry) {
    registry.register_component::<Position>();
    registry.register_component::<Velocity>();
    registry.register_component::<RandomImpulse>();
    registry.register_component::<Follow>();
    registry.register_component::<MoveIntent>();
    registry.register_component::<crate::jobdata::JobData>();
    registry.register_component::<crate::jobdata::JobDraw>();
    registry.register_component::<crate::jobdata::JobImages>();
    registry.register_resource::<FixedStep>();
    registry.set_check("FixedStep", check_fixed_step);
    // Data read by renderers (see `spatial`).
    registry.register_component::<spatial::Transform>();
    registry.register_component::<crate::hierarchy::ChildOf>();
    registry.register_component::<crate::active::Inactive>();
    // Tags (decision 0344): sorted, no repeats, no empty string, on every value read.
    registry.register_component::<crate::tags::Tags>();
    // A game's declared components, all in one (decision 0365); scene files never name it.
    registry.register_component::<crate::game_data::GameData>();
    registry.set_check("Tags", crate::tags::check);
    // Curves and tweens (decision 0352): opt-in easing of component fields.
    registry.register_component::<crate::tween::Tweens>();
    registry.set_check("Tweens", crate::tween::check);
    registry.register_component::<spatial::LookAt>();
    registry.register_component::<spatial::Camera>();
    registry.register_component::<spatial::CameraView>();
    registry.register_component::<spatial::CameraTarget>();
    // The viewer's size against the world (decision 0447).
    registry.register_component::<crate::frame::ViewScale>();
    registry.register_component::<crate::round::RoundWorld>();
    registry.register_component::<spatial::RenderLayers>();
    registry.register_component::<spatial::Model>();
    registry.register_component::<spatial::Material>();
    registry.register_component::<spatial::Tint>();
    registry.register_component::<spatial::MaterialTextures>();
    registry.register_component::<spatial::WorldTiling>();
    registry.set_check("WorldTiling", spatial::check_world_tiling);
    registry.register_component::<crate::shader::ShaderMaterial>();
    // Material maps (AST-20, decision 0795): materials by name, shared by many models.
    registry.register_component::<crate::shader::MaterialMap>();
    registry.set_check("MaterialMap", crate::shader::check_material_map);
    registry.register_component::<spatial::ModelPlacement>();
    registry.register_component::<spatial::Sprite>();
    registry.register_component::<spatial::SpriteRegion>();
    // Sprite animation and sprite basics (TWO-2, decisions 0442 and 0443).
    registry.register_component::<crate::sprite::SpriteAnim>();
    registry.set_check("SpriteAnim", crate::sprite::check_anim);
    registry.register_component::<crate::sprite::SpriteFrame>();
    registry.register_component::<crate::sprite::SpriteFlip>();
    registry.register_component::<crate::sprite::SpriteAnchor>();
    registry.register_component::<crate::sprite::SpriteSort>();
    registry.register_component::<crate::sprite::Parallax>();
    registry.register_component::<crate::sprite::SpriteSlice>();
    registry.set_check("SpriteSlice", crate::sprite::check_slice);
    registry.register_resource::<crate::sprite::PixelArt>();
    // Lights and shadows in 2D (TWO-3, decisions 0444 and 0445).
    registry.register_resource::<crate::light2d::Darkness2d>();
    registry.set_check("Darkness2d", crate::light2d::check_darkness);
    registry.register_component::<crate::light2d::Light2d>();
    registry.set_check("Light2d", crate::light2d::check_light);
    registry.register_component::<crate::light2d::Occluder2d>();
    registry.set_check("Occluder2d", crate::light2d::check_occluder);
    registry.register_component::<crate::light2d::SpriteNormal>();
    // Ghost tracks (decision 0573): record or replay one entity's placement.
    registry.register_component::<crate::ghost::GhostTrack>();
    registry.set_check("GhostTrack", crate::ghost::check_track);
    registry.register_component::<spatial::DirectionalLight>();
    registry.register_resource::<spatial::AmbientLight>();
    // Opt-in graphics features (decision 0063): absent means the plain look.
    registry.register_component::<spatial::PointLight>();
    registry.register_component::<spatial::SpotLight>();
    registry.register_component::<spatial::Emissive>();
    registry.register_component::<spatial::ParticleEmitter>();
    // Optional parts of an emitter (REN-13, decisions 0403, 0404, 0406).
    registry.register_component::<crate::particles::ParticleShape>();
    registry.register_component::<crate::particles::ParticleMotion>();
    registry.register_component::<crate::particles::ParticleSizeRange>();
    registry.register_component::<crate::particles::ParticleCurves>();
    registry.set_check("ParticleCurves", crate::particles::check_curves);
    registry.register_component::<crate::particles::ParticleStretch>();
    registry.register_component::<crate::particles::ParticleTrail>();
    registry.set_check("ParticleTrail", crate::particles::check_trail);
    registry.register_component::<crate::particles::ParticleFrames>();
    registry.set_check("ParticleFrames", crate::particles::check_frames);
    registry.register_component::<crate::particles::ParticleBursts>();
    registry.register_component::<crate::particles::ParticleDensity>();
    registry.register_component::<crate::particles::ParticleLit>();
    registry.register_component::<crate::particles::ParticleSoft>();
    registry.set_check("ParticleSoft", crate::particles::check_soft);
    registry.register_resource::<spatial::Shadows>();
    registry.register_resource::<spatial::ToneMapping>();
    // Tone curve choice (REN-15, decision 0597).
    registry.register_resource::<spatial::ToneCurve>();
    registry.register_resource::<spatial::Fog>();
    registry.register_resource::<spatial::FogHeight>();
    registry.set_check("FogHeight", spatial::check_fog_height);
    registry.register_resource::<spatial::SkyLight>();
    // Sky and time of day (REN-8, decision 0393).
    registry.register_resource::<crate::sky::Sky>();
    registry.set_check("Sky", crate::sky::check_sky);
    registry.register_resource::<crate::sky::TimeOfDay>();
    registry.set_check("TimeOfDay", crate::sky::check_time_of_day);
    // Clouds, rain and snow (REN-14, decisions 0408 and 0409).
    registry.register_resource::<crate::clouds::Clouds>();
    registry.set_check("Clouds", crate::clouds::check_clouds);
    registry.register_resource::<crate::clouds::CloudQuality>();
    registry.register_resource::<crate::clouds::Precipitation>();
    registry.set_check("Precipitation", crate::clouds::check_precipitation);
    // Wind and blasts (PHY-7, decision 0479).
    registry.register_resource::<crate::wind::Wind>();
    registry.set_check("Wind", crate::wind::check_wind);
    registry.register_resource::<crate::wind::Blasts>();
    registry.set_check("Blasts", crate::wind::check_blasts);
    // More opt-in looks (decisions 0064 to 0066).
    registry.register_resource::<spatial::Bloom>();
    // Post effects (REN-5, decisions 0388, 0389): one resource each, combined in one order.
    registry.register_resource::<crate::post::ColorGrading>();
    registry.set_check("ColorGrading", crate::post::check_color_grading);
    registry.register_resource::<crate::post::Vignette>();
    registry.set_check("Vignette", crate::post::check_numbers);
    registry.register_resource::<crate::post::FilmGrain>();
    registry.set_check("FilmGrain", crate::post::check_numbers);
    registry.register_resource::<crate::post::ChromaticAberration>();
    registry.set_check("ChromaticAberration", crate::post::check_numbers);
    registry.register_resource::<crate::post::Sharpen>();
    registry.set_check("Sharpen", crate::post::check_numbers);
    registry.register_resource::<crate::post::AutoExposure>();
    registry.set_check("AutoExposure", crate::post::check_auto_exposure);
    registry.register_resource::<crate::post::PostShader>();
    registry.set_check("PostShader", crate::post::check_post_shader);
    // Edge quality (REN-2, decisions 0383, 0384).
    registry.register_resource::<crate::post::AntiAliasing>();
    registry.set_check("AntiAliasing", crate::post::check_anti_aliasing);
    // Ambient occlusion on screen (REN-4, decisions 0386, 0387).
    registry.register_resource::<crate::occlusion::AmbientOcclusion>();
    registry.set_check("AmbientOcclusion", crate::occlusion::check_ambient_occlusion);
    // Depth of field (REN-6, decision 0390).
    registry.register_resource::<crate::depth_of_field::DepthOfField>();
    registry.set_check("DepthOfField", crate::depth_of_field::check_depth_of_field);
    // Decals (REN-7, decisions 0391, 0392).
    registry.register_component::<crate::decal::Decal>();
    registry.set_check("Decal", crate::decal::check_decal);
    registry.register_component::<crate::decal::DecalSurface>();
    registry.set_check("DecalSurface", crate::decal::check_decal_surface);
    registry.register_component::<crate::decal::RefuseDecals>();
    // See-through surfaces that read the scene (REN-9, decisions 0395, 0396).
    registry.register_component::<crate::see_through::SeeThrough>();
    registry.set_check("SeeThrough", crate::see_through::check_see_through);
    // Water surfaces (WLD-5, decisions 0433, 0434).
    registry.register_component::<crate::water::Water>();
    registry.set_check("Water", crate::water::check_water);
    registry.register_component::<spatial::CastShadows>();
    registry.register_component::<spatial::Hidden>();
    registry.register_resource::<spatial::Environment>();
    // Rendering cost controls (decision 0080).
    registry.register_resource::<spatial::LevelOfDetail>();
    registry.register_resource::<spatial::OcclusionCulling>();
    registry.register_resource::<spatial::TextureCompression>();
    registry.register_resource::<spatial::RenderScale>();
    registry.register_resource::<spatial::Foveation>();
    // Smooth motion between ticks (decision 0410): presentation only.
    registry.register_resource::<spatial::FrameInterpolation>();
    registry.register_component::<spatial::MotionSnap>();
    // Remaining lighting (decisions 0090 to 0093).
    registry.register_resource::<spatial::ShadowCascades>();
    registry.register_component::<spatial::ReflectionProbe>();
    // Baked light probes (REN-11, decision 0398).
    registry.register_component::<crate::light_probes::LightProbes>();
    registry.set_check("LightProbes", crate::light_probes::check_light_probes);
    registry.register_component::<crate::light_probes::NotBaked>();
    registry.register_resource::<spatial::RayTracing>();
    registry.register_component::<ui::UiNode>();
    registry.register_component::<ui::UiRect>();
    registry.register_component::<ui::UiText>();
    // Real fonts for screen text (decision 0521).
    registry.register_component::<ui::UiTextStyle>();
    registry.register_resource::<ui::UiFontDefault>();
    registry.register_resource::<ui::UiFontsReady>();
    // Images and skinned pipelines made ready with the first frame (decision 0724).
    registry.register_resource::<crate::ready::RenderReady>();
    registry.register_resource::<crate::ready::LoadingCard>();
    registry.register_component::<ui::UiImage>();
    registry.register_component::<ui::UiButton>();
    registry.register_component::<ui::UiClip>();
    registry.register_component::<crate::captions::CaptionBox>();
    registry.register_resource::<crate::captions::SoundCaptions>();
    registry.register_component::<ui::UiRotate>();
    registry.register_component::<crate::ui_motion::UiTransition>();
    registry.register_component::<crate::ui_motion::UiFollow>();
    registry.register_component::<ui::UiOnCanvas>();
    registry.register_component::<ui::UiView>();
    registry.register_resource::<ui::WindowControl>();
    registry.register_resource::<ui::WindowBackground>();
    registry.register_resource::<ui::CloseNotice>();
    registry.register_resource::<crate::variant::BuildVariant>();
    registry.register_resource::<ui::ReportRequest>();
    registry.register_resource::<ui::ScreenUiCutoff>();
    registry.register_resource::<ui::ScreenUiScale>();
    registry.register_resource::<crate::module::SceneChange>();
    // Scene composition (decisions 0348 and 0349): carried game state, added scenes.
    registry.register_resource::<crate::compose::GameState>();
    registry.set_check("GameState", crate::compose::check);
    registry.register_resource::<crate::compose::SceneAdd>();
    registry.register_resource::<crate::compose::SceneRemove>();
    registry.register_component::<crate::compose::FromScene>();
    // Time control (decision 0340): pause, slow motion, fast forward.
    registry.register_resource::<crate::time::TimeControl>();
    registry.set_check("TimeControl", crate::time::check);
    registry.register_component::<crate::time::WhilePaused>();
    registry.register_resource::<crate::time::TimeLimits>();
    registry.set_check("TimeLimits", crate::time::check_limits);
    // Slow systems in slices (decisions 0355 and 0356): the budget and the cursors.
    registry.register_resource::<crate::slow::SlowSystems>();
    registry.set_check("SlowSystems", crate::slow::check);
    registry.register_resource::<crate::slow::SlowCursors>();
    // Prefabs (decisions 0345 to 0347) and the ids of entities spawned while a game runs.
    registry.register_component::<crate::prefab::PrefabLink>();
    registry.register_resource::<crate::prefab::PrefabSet>();
    registry.register_resource::<crate::copy::SpawnIds>();
}

/// Adds the built-in systems to `schedule`, in a fixed order.
pub fn add_builtin_systems(schedule: &mut Schedule) {
    schedule.add_systems(
        (random_impulse, follow, integrate)
            .chain()
            .in_set(LogicSet::Motion),
    );
    // Tweens write last, so an easing wins over the integration of the same tick (0352).
    schedule.add_systems(crate::tween::run.in_set(LogicSet::Motion).after(integrate));
    // Screen UI transitions count every tick, paused or not (decision 0531): after scripts set
    // `shown`, before the `Off` update that follows them.
    schedule.add_systems(
        crate::ui_motion::run
            .after(Stage::Script)
            .before(crate::active::OffUpdate::AfterScripts),
    );
    // Sprite frames follow game time, after tweens (decision 0442).
    crate::sprite::add_systems(schedule);
    // Race ghosts (decision 0573).
    crate::ghost::add_systems(schedule);
    // Children follow their parents (decision 0272): before physics, so colliders on children
    // are where they belong, and after it, so the finished tick is consistent.
    use crate::hierarchy::place;
    schedule.add_systems(place.after(Stage::Logic).before(Stage::Physics));
    // Cell positions (decision 0379): roots move into the cell they reached after physics,
    // and their children are then placed from them in the same tick.
    schedule.add_systems(crate::frame::rehome.after(Stage::Physics).before(Stage::Effects));
    schedule.add_systems(
        place
            .after(Stage::Physics)
            .after(crate::frame::rehome)
            .before(Stage::Effects),
    );
    // In a paused tick, children of what live entities moved (decision 0357).
    schedule.add_systems(place.in_set(crate::sets::LiveEffectsSet::Place));
    // Time control (decision 0340): a paused tick is counted before the clock advances.
    schedule.add_systems((crate::time::count, advance_clock).chain().in_set(EndSet::Clock));
    crate::time::add_systems(schedule);
    // Slow systems (decision 0355): planned before scripts, module slices at the end of logic.
    crate::slow::add_systems(schedule);
    // The clock of `TimeOfDay` turns the sun (decision 0393).
    crate::sky::add_systems(schedule);
    // Inactive entities (decision 0342): `Off` follows `Inactive` at the tick's start and
    // after scripts.
    crate::active::add_systems(schedule);
}

fn dt(step: &Option<Res<FixedStep>>) -> f32 {
    step.as_ref().map_or(DEFAULT_DT, |s| s.dt)
}

fn random_impulse(
    mut rng: ResMut<SimRng>,
    mut query: Query<(&SceneId, &RandomImpulse, &mut Velocity), Without<Off>>,
) {
    // Query order depends on storage layout; sort so random draws go to entities
    // in the same order on every run.
    let mut items: Vec<_> = query.iter_mut().collect();
    items.sort_by_key(|(id, _, _)| id.0);
    for (_, impulse, mut vel) in items {
        vel.x += impulse.strength * rng.next_signed_f32();
        vel.y += impulse.strength * rng.next_signed_f32();
        vel.z += impulse.strength * rng.next_signed_f32();
    }
}

fn follow(
    step: Option<Res<FixedStep>>,
    targets: Query<(&SceneId, &Position)>,
    mut followers: Query<(&Follow, &Position, &mut Velocity), Without<Off>>,
    // Kept from tick to tick (decision 0416): a map built fresh each tick allocated a node
    // per few entities. Only looked up, never walked, so its order cannot reach the state.
    mut positions: Local<std::collections::HashMap<u64, Position>>,
) {
    if followers.is_empty() {
        return;
    }
    let dt = dt(&step);
    positions.clear();
    positions.extend(targets.iter().map(|(id, p)| (id.0, *p)));
    for (follow, pos, mut vel) in &mut followers {
        let Some(target) = positions.get(&follow.target.0) else {
            continue; // dangling refs are reported by the validator
        };
        let k = follow.gain * dt;
        vel.x += (target.x - pos.x) * k;
        vel.y += (target.y - pos.y) * k;
        vel.z += (target.z - pos.z) * k;
    }
}

fn integrate(step: Option<Res<FixedStep>>, mut query: Query<(&Velocity, &mut Position), Without<Off>>) {
    let dt = dt(&step);
    for (vel, mut pos) in &mut query {
        pos.x += vel.x * dt;
        pos.y += vel.y * dt;
        pos.z += vel.z * dt;
    }
}

fn advance_clock(mut clock: ResMut<SimClock>) {
    clock.tick += 1;
}
