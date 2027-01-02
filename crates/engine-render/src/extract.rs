//! Reads what to draw out of the ECS world. Takes `&World`: rendering can never change
//! simulation state. Everything is sorted by stable scene id so frames are reproducible.

use crate::pace::{MotionHistory, Placement};
use engine_core::active::Off;
use engine_core::builtin::Position;
use engine_core::scene::SceneId;
use engine_core::spatial::{
    AmbientLight, Bloom, Camera, CastShadows, DirectionalLight, Emissive, Environment, Fog, FogHeight,
    Foveation, Hidden, LevelOfDetail, LookAt, Material, MaterialTextures, Model, ModelPlacement,
    ParticleEmitter, PointLight, Projection, RayTracing, ReflectionProbe, RenderScale, ShadowCascades,
    Shadows, SkyLight, SpotLight, Sprite, SpriteRegion, TextureCompression, Tint, ToneMapping, Transform,
    WorldTiling,
};
use engine_core::spatial::{CameraTarget, CameraView, RenderLayers, ViewRect};
use engine_core::spatial::{Color, MotionSnap, Pose, Vec3 as CVec3};
use glam::{Mat4, Quat, Vec2, Vec3};
use std::sync::Arc;

/// Everything the renderer needs for one frame, independent of the GPU.
#[derive(Debug, Clone, Default)]
pub struct FrameData {
    /// The camera named to [`extract_for`], for [`Self::eye_camera`].
    pub extracted_for: Option<u64>,
    /// The cell everything is drawn relative to (decision 0379); `None` without cell
    /// positions.
    pub view_cell: Option<[i32; 3]>,
    pub cameras: Vec<CameraData>,
    /// Cameras with a `CameraView`, lowest order first, then by entity (decision 0413).
    pub camera_views: Vec<CameraViewData>,
    /// Cameras with a `CameraTarget`, by entity (decision 0413).
    pub camera_targets: Vec<CameraTargetData>,
    pub meshes: Vec<MeshDraw>,
    pub sprites: Vec<SpriteDraw>,
    pub lights: Vec<LightData>,
    /// Ambient light color times intensity (linear).
    pub ambient: Vec3,
    /// UI elements, sorted by layer then entity id (drawn last, in screen pixels).
    pub ui: Vec<UiDraw>,
    /// How screen UI scales with the target size (decision 0322); `None` draws in target pixels.
    pub ui_scale: Option<engine_core::ui::ScreenUiScale>,
    /// The player's own UI scale, filled by the host (decision 0522); `None` is 1.
    pub ui_player: Option<engine_core::ui::UiPlayerScale>,
    /// Fonts to have loaded before text needs them (`UiFontsReady` and the `UiFontDefault`
    /// font, decision 0713).
    pub fonts_ready: Vec<String>,
    /// Images and pipelines to make ready before they are drawn (`RenderReady`, decision 0724).
    pub render_ready: engine_core::ready::RenderReady,
    /// Copies drawn from modules' arrays (see `BulkDrawHooks`), in hook order.
    pub bulk: Vec<engine_core::spatial::BulkDraw>,
    /// Crowds drawn from baked poses (`CrowdDraw`, decision 0466), by entity.
    pub crowds: Vec<crate::renderer::crowd::CrowdFrame>,
    /// The body table (decision 0832) and its version, shared, when the world has one.
    pub bodies: Option<(u64, std::sync::Arc<Vec<engine_core::spatial::Body>>)>,
    /// Each body's variant per place of a part library (decision 0834), shared.
    pub body_parts: Option<std::sync::Arc<Vec<Vec<u8>>>>,
    /// The same for the crowds' middle libraries (decision 0993), shared.
    pub body_mid_parts: Option<std::sync::Arc<Vec<Vec<u8>>>>,
    /// World-space quads from modules (see `QuadDrawHooks`), in hook order.
    pub quads: Vec<engine_core::spatial::WorldQuads>,
    /// Sprite batches from modules (see `SpriteDrawHooks`, decision 0441), sorted by layer
    /// and order; drawn with `sprites` in one sequence (`spritebatch::merge`).
    pub sprite_batches: Vec<engine_core::spatial::SpriteBatch>,
    /// `PixelArt { on: true }` (decision 0443): nearest sampling for sprites and UI images,
    /// exact region edges, sprites moved onto whole pixels of the first view.
    pub pixel_art: bool,
    /// 2D lighting of the sprite pass (`Darkness2d`, TWO-3, decisions 0444 and 0445); `None`
    /// draws sprites plain.
    pub light2d: Option<crate::light2d::Light2dFrame>,
    /// Point and spot lights, sorted by entity id (decision 0063).
    pub local_lights: Vec<LocalLightData>,
    /// Opt-in looks; `None` (the default) keeps the plain look.
    pub shadows: Option<Shadows>,
    /// Exposure, when tone mapping is on.
    pub exposure: Option<f32>,
    /// The curve of tone mapping (`ToneCurve`, REN-15, decision 0597); filmic without one.
    pub tone_curve: engine_core::spatial::ToneCurveKind,
    /// Fog color (linear RGB) and density.
    pub fog: Option<(Vec3, f32)>,
    /// Fog thinning with height and warming toward the sun (decision 0397); `None` without
    /// `Fog` too.
    pub fog_height: Option<FogHeightData>,
    /// Sky and ground ambient (color times intensity), replacing `ambient`.
    pub sky: Option<(Vec3, Vec3)>,
    /// Bloom threshold and intensity (decision 0064).
    pub bloom: Option<(f32, f32)>,
    /// Post effects (REN-5, decision 0388); all `None` takes the plain path.
    pub effects: crate::effects::Effects,
    /// Edge quality (REN-2, decisions 0383 and 0384); the default changes nothing.
    pub anti_aliasing: engine_core::post::AntiAliasing,
    /// `AmbientOcclusion` when it changes something (REN-4, decision 0386).
    pub ambient_occlusion: Option<engine_core::occlusion::AmbientOcclusion>,
    /// `DepthOfField` when it changes something (REN-6, decision 0390).
    pub depth_of_field: Option<engine_core::depth_of_field::DepthOfField>,
    /// Environment lighting and reflections (decision 0066).
    pub environment: Option<EnvironmentData>,
    /// The `Sky` background (REN-8, decision 0393); with `environment` and its image empty,
    /// also the environment light (decision 0394).
    pub sky_dome: Option<SkyDomeData>,
    /// `Clouds` with a `Sky` (REN-14, decision 0408): the layer and its cover by place.
    pub clouds: Option<crate::clouds::CloudsData>,
    /// Cover and rain far from the camera, read from the weather field or over a round world
    /// (REN-16, decision 0598); `None` without `clouds`, and on flat ground without a field.
    pub cloud_far: Option<crate::clouds::CloudFarData>,
    /// `CloudQuality::half_resolution`: the layer seen from inside or above at half size.
    pub cloud_half: bool,
    /// `Precipitation` falling at the camera (REN-14, decision 0409); `None` at rate 0.
    pub precipitation: Option<crate::clouds::PrecipitationData>,
    /// Reduced levels of detail and hiding of small far things (decision 0080).
    pub lod: Option<crate::cull::Lod>,
    /// Occlusion culling settings (decision 0418): image width, smallest occluder, most
    /// occluders.
    pub occlusion: Option<(u32, f32, u32)>,
    /// Block-compressed model textures (decision 0283): `Some(normal maps too)`.
    pub texture_compression: Option<bool>,
    /// Render scale and foveation (decisions 0081, 0082); `None` draws straight to the output.
    pub scale: Option<crate::scale::ScaleSettings>,
    /// Sun shadow cascades: count (2 to 4) and how far they reach (decision 0090).
    pub cascades: Option<(u32, f32)>,
    /// Reflection probes, sorted by entity id, at most [`MAX_PROBES`] (decision 0092).
    pub probes: Vec<ProbeData>,
    /// The baked light probe grid of the lowest `LightProbes` entity (REN-11, decision 0398).
    pub light_grid: Option<crate::light_grid::LightGridData>,
    /// Scene ids of entities with `NotBaked`, sorted: what a light bake leaves out.
    pub not_baked: Vec<u64>,
    /// Ray-traced lighting, when the scene asks for it (decision 0093).
    pub ray_tracing: Option<RayTracing>,
    /// Meshes the game built in code, drawn by `mesh:<name>` assets (decision 0180). One
    /// shared copy: taking it costs a reference count.
    pub game_meshes: engine_core::mesh::MeshMap,
    /// Images the game made, drawn by `game:<name>` image names (decision 0184).
    pub game_images: engine_core::image::ImageMap,
    /// Shader sources stored by game code (decision 0181).
    pub game_shaders: std::sync::Arc<std::collections::BTreeMap<String, std::sync::Arc<str>>>,
    /// Per-frame values every game shader reads (decision 0706); `None` (all zero) when the
    /// game sets none.
    pub game_frame: Option<[[f32; 4]; engine_core::shader::MAX_FRAME_VALUES]>,
    /// Distinct `ShaderMaterial`s of this frame's meshes (`MeshDraw::shader` indexes this).
    pub shader_materials: Vec<engine_core::shader::ShaderMaterial>,
    /// Distinct entity textures and world tilings of this frame's meshes (`MeshDraw::surface`
    /// indexes this; decision 0401).
    pub surfaces: Vec<SurfaceLook>,
    /// Game time in seconds (ticks plus `alpha`, times the step), for animated shaders.
    pub time: f32,
    /// The same game time in double precision, for particles (decision 0282).
    pub time_f64: f64,
    /// Particle emitters, sorted by entity id (decision 0282), then those of
    /// `ParticleDrawHooks` in hook order (decision 0407).
    pub particles: Vec<ParticleDraw>,
    /// Seconds per simulation tick, for particle bursts that start at a tick (REN-13).
    pub step_seconds: f64,
    /// The world's last asset reload (decision 0540): the renderer replaces its copies of
    /// these files the first frame it sees a new generation.
    pub asset_reloads: Option<engine_core::reload::AssetReloads>,
    /// Decals that still show, sorted by entity id (REN-7, decision 0391): a newer mark
    /// draws over an older one.
    pub decals: Vec<DecalData>,
    /// Entities with `RefuseDecals`, sorted (decision 0392).
    pub refuse_decals: Vec<u64>,
    /// Entities with `SeeThrough` and its settings, sorted by entity id (REN-9, decision
    /// 0395). Index + 1 is the slot their instances carry.
    pub see_through: Vec<(u64, engine_core::see_through::SeeThrough)>,
    /// Entities with `Water`, sorted by entity id (WLD-5, decision 0433); each is in
    /// `see_through` too.
    pub water: Vec<crate::water::WaterData>,
}

/// A decal as the renderer draws it (decision 0391).
#[derive(Debug, Clone, PartialEq)]
pub struct DecalData {
    pub entity: u64,
    /// The box: maps the cube from -0.5 to 0.5 on every axis into the world (the entity's
    /// matrix times `size.x`, `depth`, `size.y`). Projected along its -Y.
    pub world: Mat4,
    pub image: Arc<str>,
    /// `DecalSurface::normal_image`; `None` without one.
    pub normal_image: Option<Arc<str>>,
    /// `opacity` times what is left of its fade, above 0.
    pub opacity: f32,
    /// `DecalSurface::roughness`; negative keeps the surface's.
    pub roughness: f32,
}

/// One particle emitter and where it is.
#[derive(Debug, Clone)]
pub struct ParticleDraw {
    /// Scene id; 0 for an emitter from a `ParticleDrawHooks` hook (decision 0407).
    pub entity: u64,
    pub world: Mat4,
    pub emitter: ParticleEmitter,
    /// Its optional parts (REN-13); all `None` draws the plain emitter of decision 0282.
    pub parts: engine_core::particles::ParticleParts,
    /// Seconds of game time it is drawn at instead of the frame's: set while the game is
    /// paused on an emitter that is not `WhilePaused`, which then stands still (0357).
    pub frozen_at: Option<f64>,
}

/// A reflection probe: where its picture is taken and the box it applies to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProbeData {
    pub entity: u64,
    pub position: Vec3,
    pub extent: Vec3,
    pub resolution: u32,
}

/// Most reflection probes a frame uses (lowest entity ids win; REN-11 raised it from four).
pub const MAX_PROBES: usize = 16;

/// The `Environment` resource plus the sky colors a generated environment is made from.
#[derive(Debug, Clone, PartialEq)]
pub struct EnvironmentData {
    /// Equirectangular image path; empty for a sky made from `sky` and `ground`.
    pub image: String,
    pub intensity: f32,
    pub background: bool,
    /// `SkyLight` colors (without its intensity), or a default sky.
    pub sky: Vec3,
    pub ground: Vec3,
}

/// A point light (`cos_outer` below -1) or a spot light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalLightData {
    pub position: Vec3,
    /// Color times intensity (linear).
    pub radiance: Vec3,
    pub range: f32,
    /// Direction the light travels (spot lights; normalized).
    pub direction: Vec3,
    pub cos_inner: f32,
    pub cos_outer: f32,
    /// Shadow map size and softness, from `CastShadows` (decision 0065).
    pub shadow: Option<(u32, f32)>,
}

/// What a UI node looks like.
#[derive(Debug, Clone)]
pub enum UiLook {
    Rect {
        color: [f32; 4],
    },
    Text {
        text: String,
        size: f32,
        color: [f32; 4],
    },
    Image {
        image: String,
        color: [f32; 4],
    },
    /// Text in a real font (decision 0521): a `UiText` with a `UiTextStyle`, or any `UiText`
    /// when the scene has a `UiFontDefault`.
    FontText {
        text: String,
        size: f32,
        color: [f32; 4],
        style: engine_core::ui::UiTextStyle,
    },
    /// A module's drawing on the node (decision 0524): quads in `units`, fitted into the node
    /// and centred, from a distance-field image (`engine_core::ui_screen::ScreenQuads`).
    Quads {
        image: String,
        units: [f32; 2],
        quads: Vec<engine_core::ui_screen::ScreenQuad>,
    },
}

#[derive(Debug, Clone)]
pub struct UiDraw {
    pub entity: u64,
    pub node: engine_core::ui::UiNode,
    pub look: UiLook,
    /// Only the part inside this rectangle is drawn (decision 0175).
    pub clip: Option<engine_core::ui::UiClip>,
    /// Turned about a point of the node (decision 0523).
    pub rotate: Option<engine_core::ui::UiRotate>,
    /// Drawn only in this camera's window view (`UiView`, decision 0413).
    pub view: Option<u64>,
    /// Centred on a world point instead of where its node says (`UiFollow`, decision 0531).
    pub follow: Option<UiFollowAt>,
}

/// Where a followed node goes: the renderer projects `world` with the view it draws into.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiFollowAt {
    /// World point in the view's frame (the target's blended place plus its world offset).
    pub world: [f32; 3],
    /// Layout pixels from the projected point.
    pub offset: [f32; 2],
}

impl UiLook {
    /// The texture this look samples.
    pub fn image(&self) -> &str {
        match self {
            UiLook::Rect { .. } => "builtin:white",
            UiLook::Text { .. } => "builtin:font",
            // Drawn from the renderer's own glyph atlas, never from a named image.
            UiLook::FontText { .. } => "builtin:white",
            UiLook::Image { image, .. } | UiLook::Quads { image, .. } => image,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CameraData {
    pub entity: u64,
    pub camera: Camera,
    pub world: Mat4,
    /// Layers it sees, from `RenderLayers` (decision 0414); all without one.
    pub layers: u32,
}

/// A camera drawn into part of the window (`CameraView`, decision 0413).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraViewData {
    pub entity: u64,
    pub rect: ViewRect,
    pub order: i32,
}

/// A camera drawn into an image every frame (`CameraTarget`, decision 0413).
#[derive(Debug, Clone, PartialEq)]
pub struct CameraTargetData {
    pub entity: u64,
    /// The full image name, `camera:<name>`.
    pub image: String,
    pub width: u32,
    pub height: u32,
}

impl FrameData {
    /// The camera with scene id `entity`.
    pub fn camera(&self, entity: u64) -> Option<&CameraData> {
        self.cameras.iter().find(|c| c.entity == entity)
    }

    /// The camera a view draws from when none is named: the first by scene id that draws into
    /// the window, or the first of all when every camera has a `CameraTarget`.
    pub fn window_camera(&self) -> Option<&CameraData> {
        self.cameras
            .iter()
            .find(|c| !self.is_target_camera(c.entity))
            .or_else(|| self.cameras.first())
    }

    /// The camera whose eye draw hooks and other view-only work use (decision 1002): the one
    /// the frame was extracted for ([`extract_for`]), else [`Self::window_camera`].
    pub fn eye_camera(&self) -> Option<&CameraData> {
        self.extracted_for
            .and_then(|id| self.camera(id))
            .or_else(|| self.window_camera())
    }

    /// True when `entity` draws only into an image (`CameraTarget`), not into the window.
    pub fn is_target_camera(&self, entity: u64) -> bool {
        self.camera_targets.iter().any(|t| t.entity == entity)
    }
}

/// Per-view data. One frame can have several views (stereo for VR later, split screen),
/// so nothing about the camera is global renderer state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub view: Mat4,
    pub proj: Mat4,
    pub eye: Vec3,
    pub clear: [f32; 4],
}

impl CameraData {
    /// The view for an image with the given aspect ratio (width / height).
    pub fn view(&self, aspect: f32) -> View {
        let proj = match self.camera.projection {
            Projection::Perspective {
                fov_y_degrees,
                near,
                far,
            } => glam::camera::rh::proj::directx::perspective(fov_y_degrees.to_radians(), aspect, near, far),
            Projection::Orthographic { height, near, far } => {
                let (hw, hh) = (height * aspect * 0.5, height * 0.5);
                glam::camera::rh::proj::directx::orthographic(-hw, hw, -hh, hh, near, far)
            }
        };
        let c = self.camera.clear_color;
        View {
            view: self.world.inverse(),
            proj,
            eye: self.world.w_axis.truncate(),
            clear: [c.r, c.g, c.b, c.a],
        }
    }
}

#[derive(Debug, Clone)]
pub struct MeshDraw {
    pub entity: u64,
    /// Model asset path. Shared between draws of the same asset (one allocation per asset
    /// per frame, not per entity).
    pub asset: std::sync::Arc<str>,
    pub world: Mat4,
    pub material: Option<Material>,
    /// Animated node matrices (from the animation module); `None` draws the rest pose.
    pub pose: Option<std::sync::Arc<engine_core::spatial::Pose>>,
    /// Light given off (color times intensity), from `Emissive`; zero for most models.
    pub emissive: Vec3,
    /// The entity also has `CastShadows` (a lamp): the model does not block its own light.
    pub lamp: bool,
    /// Index into `FrameData::shader_materials` when the entity has a `ShaderMaterial`.
    pub shader: Option<u32>,
    /// Linear RGBA factor on the base color, from `Tint` (decision 0401); `None` is white.
    pub tint: Option<[f32; 4]>,
    /// Index into `FrameData::surfaces` when the entity has `MaterialTextures` or
    /// `WorldTiling`.
    pub surface: Option<u32>,
    /// Layers it is in, from `RenderLayers` (decision 0414); 1 without one.
    pub layers: u32,
}

/// An entity's own textures and world tiling (decision 0401).
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceLook {
    pub textures: Option<MaterialTextures>,
    /// `WorldTiling::metres`; 0 without it (mesh texture coordinates).
    pub world_metres: f32,
}

#[derive(Debug, Clone)]
pub struct SpriteDraw {
    pub entity: u64,
    pub image: String,
    pub world: Mat4,
    pub size: Vec2,
    pub color: [f32; 4],
    pub layer: i32,
    pub region: Option<SpriteRegion>,
    /// The optional parts (decision 0442); `SpriteLook::default()` without any.
    pub look: SpriteLook,
    /// `SpriteNormal` image, read only under `Darkness2d` (decision 0444).
    pub normal: Option<String>,
}

/// The optional parts of a sprite (decision 0442): presentation only.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SpriteLook {
    /// `SpriteFlip` x and y.
    pub flip: (bool, bool),
    /// `SpriteAnchor` as fractions of the size; `None` is the centre.
    pub anchor: Option<Vec2>,
    /// World Y of a `SpriteSort { by_y: true }` sprite, which draws after the plain sprites
    /// and batches of its layer, highest Y first.
    pub sort_y: Option<f32>,
    pub slice: Option<engine_core::sprite::SpriteSlice>,
}

#[derive(Debug, Clone, Copy)]
pub struct LightData {
    /// Direction the light travels (normalized).
    pub direction: Vec3,
    /// Color times illuminance (linear).
    pub radiance: Vec3,
}

fn v3(v: CVec3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

fn rgb(c: Color) -> Vec3 {
    Vec3::new(c.r, c.g, c.b)
}

fn rgba(c: Color) -> [f32; 4] {
    [c.r, c.g, c.b, c.a]
}

/// World matrix from `Position`/`Transform`/`LookAt` (what the renderer draws an entity at).
pub fn world_matrix(t: Option<&Transform>, p: Option<&Position>, look: Option<&LookAt>) -> Mat4 {
    let (translation, rotation, scale) = crate::pace::parts(t, p);
    compose(
        translation,
        rotation,
        scale,
        look.map(|l| (v3(l.target), v3(l.up))),
    )
}

/// World matrix from translation, rotation and scale, turned toward a `LookAt` target
/// (`target`, `up`) when there is one.
fn compose(translation: Vec3, mut rotation: Quat, scale: Vec3, look: Option<(Vec3, Vec3)>) -> Mat4 {
    if let Some((target, up)) = look
        && (target - translation).length_squared() > 1e-12
    {
        let up = up.normalize_or(Vec3::Y);
        let view = glam::camera::rh::view::look_at_mat4(translation, target, up);
        rotation = Quat::from_mat4(&view.inverse());
    }
    Mat4::from_scale_rotation_translation(scale, rotation, translation)
}

/// What a blended frame needs (decision 0410): the tick before, how far to go, the snap rules.
pub(crate) struct Blend<'a> {
    history: &'a MotionHistory,
    alpha: f32,
    /// The latest tick (the history must be from the one before).
    tick: u64,
    /// Squared `snap_distance`; `None` never snaps by distance.
    snap_sq: Option<f32>,
    /// The world has `MotionSnap` components.
    snaps: bool,
}

impl Blend<'_> {
    /// `t`, an offset in cell `from`, as an offset in entity `e`'s cell now (decision 0379):
    /// unchanged without cell positions or when the entity stayed in its cell.
    pub(crate) fn in_cell(
        &self,
        world: &bevy_ecs::world::World,
        e: bevy_ecs::entity::Entity,
        from: [i32; 3],
        t: Vec3,
    ) -> Vec3 {
        let Some(cell_m) = engine_core::frame::cell_m(world) else {
            return t;
        };
        let to = engine_core::frame::cell_of(world, e);
        if from == to {
            return t;
        }
        let p = engine_core::frame::CellPoint::new(from, t.to_array());
        Vec3::from_array(p.minus(&engine_core::frame::CellPoint::new(to, [0.0; 3]), cell_m))
    }

    /// The record's translation in the entity's cell now.
    pub(crate) fn prev_translation(
        &self,
        world: &bevy_ecs::world::World,
        e: bevy_ecs::entity::Entity,
        prev: &Placement,
    ) -> Vec3 {
        self.in_cell(world, e, prev.cell, prev.translation)
    }

    /// The record to blend entity `id` from, or `None` to draw its latest placement: new or
    /// off at the tick before, moved past `snap_distance`, or its `MotionSnap` changed.
    pub(crate) fn record(
        &self,
        world: &bevy_ecs::world::World,
        e: bevy_ecs::entity::Entity,
        id: u64,
        now: Vec3,
    ) -> Option<&Placement> {
        let prev = self.history.get(id, self.tick)?;
        if self
            .snap_sq
            .is_some_and(|d| (now - self.prev_translation(world, e, prev)).length_squared() > d)
        {
            return None;
        }
        let snap = if self.snaps {
            world.get::<MotionSnap>(e).map(|s| s.count)
        } else {
            None
        };
        (snap == prev.snap).then_some(prev)
    }
}

/// The baked light probe grid of the lowest `LightProbes` entity that is not off, and the
/// `NotBaked` entities (REN-11, decision 0398). Looked up only once a world has them.
fn light_grid(
    world: &bevy_ecs::world::World,
    places: (Option<&Blend>, Option<&ViewShift>),
    off: &impl Fn(bevy_ecs::entity::Entity) -> bool,
    frame: &mut FrameData,
) {
    use engine_core::light_probes::{LightProbes, NotBaked};
    type Place<'a> = (Option<&'a Transform>, Option<&'a Position>, Option<&'a LookAt>);
    if let Some(mut q) = world.try_query::<(bevy_ecs::entity::Entity, &SceneId, &LightProbes, Place)>() {
        let lowest = q
            .iter(world)
            .filter(|(e, ..)| !off(*e))
            .min_by_key(|(_, id, ..)| id.0);
        frame.light_grid = lowest.map(|(e, id, grid, pl)| {
            let center = place(world, places, e, id.0, pl).w_axis.truncate();
            let spacing = grid.spacing.max(engine_core::light_probes::MIN_SPACING);
            crate::light_grid::LightGridData {
                file: grid.file.clone(),
                bounces: grid.bounces,
                ..crate::light_grid::LightGridData::centred(id.0, center, spacing, grid.counts())
            }
        });
    }
    if let Some(mut q) = world.try_query::<(&SceneId, &NotBaked)>() {
        let mut ids: Vec<u64> = q.iter(world).map(|(id, _)| id.0).collect();
        ids.sort_unstable();
        frame.not_baked = ids;
    }
}

/// World matrix of an entity, blended from the tick before when `blend` is given: translation
/// and scale straight, rotation along the short arc, then `LookAt` toward the blended target.
pub(crate) fn place(
    world: &bevy_ecs::world::World,
    (blend, shift): (Option<&Blend>, Option<&ViewShift>),
    e: bevy_ecs::entity::Entity,
    id: u64,
    (t, p, l): (Option<&Transform>, Option<&Position>, Option<&LookAt>),
) -> Mat4 {
    if blend.is_none() && shift.is_none() {
        return world_matrix(t, p, l);
    }
    let (now, mut rotation, mut scale) = crate::pace::parts(t, p);
    let mut translation = now;
    let mut look = l.map(|l| (v3(l.target), v3(l.up)));
    // Blended inside the entity's own cell (small numbers), then moved into the view's.
    if let Some(b) = blend
        && let Some(prev) = b.record(world, e, id, now)
    {
        let a = b.alpha;
        translation = b.prev_translation(world, e, prev).lerp(now, a);
        scale = prev.scale.lerp(scale, a);
        rotation = prev.rotation.slerp(rotation, a);
        if let (Some(from), Some((target, _))) = (prev.look, look.as_mut()) {
            *target = b.in_cell(world, e, prev.cell, from).lerp(*target, a);
        }
    }
    if let Some(s) = shift {
        translation = s.apply(world, e, translation);
        if let Some((target, _)) = look.as_mut() {
            *target = s.apply(world, e, *target);
        }
    }
    compose(translation, rotation, scale, look)
}

/// A camera seen by a viewer `s` times the size of the world (decision 0447): its near and
/// far planes move out by `s`, so the near plane stays the same size to the viewer.
fn scale_camera(mut c: Camera, s: f32) -> Camera {
    if s == 1.0 {
        return c;
    }
    c.projection = match c.projection {
        Projection::Perspective {
            fov_y_degrees,
            near,
            far,
        } => Projection::Perspective {
            fov_y_degrees,
            near: near * s,
            far: far * s,
        },
        Projection::Orthographic { height, near, far } => Projection::Orthographic {
            height,
            near: near * s,
            far: far * s,
        },
    };
    c
}

/// Drawing relative to the view's cell (decision 0379): every placement is moved by the whole
/// cells between its entity's cell and the view's, in `f64`, so what is near the viewer is
/// drawn as exactly as at the origin however far out both are. `None` for a world without
/// cell positions, which draws exactly as before.
pub(crate) struct ViewShift {
    cell_m: f32,
    origin: [i32; 3],
}

impl ViewShift {
    /// The view's cell: that of the lowest-id switched-on camera.
    fn of_world(world: &bevy_ecs::world::World) -> Option<Self> {
        let cell_m = engine_core::frame::cell_m(world)?;
        let mut q = world.try_query::<(bevy_ecs::entity::Entity, &SceneId, &Camera)>()?;
        let offs = world.components().component_id::<Off>().is_some();
        let origin = q
            .iter(world)
            .filter(|(e, ..)| !(offs && world.get::<Off>(*e).is_some()))
            .min_by_key(|(_, id, _)| id.0)
            .map_or([0; 3], |(e, ..)| engine_core::frame::cell_of(world, e));
        Some(Self { cell_m, origin })
    }

    /// A point in cell zero's frame, in the view's.
    pub(crate) fn to_view(&self, p: [f32; 3]) -> [f32; 3] {
        engine_core::frame::CellPoint::zero(p).minus(
            &engine_core::frame::CellPoint::new(self.origin, [0.0; 3]),
            self.cell_m,
        )
    }

    /// A point in the view's frame, in cell zero's.
    pub(crate) fn view_to_cell_zero(&self, p: [f32; 3]) -> [f32; 3] {
        engine_core::frame::CellPoint::new(self.origin, p)
            .minus(&engine_core::frame::CellPoint::zero([0.0; 3]), self.cell_m)
    }

    /// Offset `t` of entity `e` in the view's frame, rounded once from `f64`.
    fn apply(&self, world: &bevy_ecs::world::World, e: bevy_ecs::entity::Entity, t: Vec3) -> Vec3 {
        let p = engine_core::frame::CellPoint::new(engine_core::frame::cell_of(world, e), t.to_array());
        let d = p.minus(
            &engine_core::frame::CellPoint::new(self.origin, [0.0; 3]),
            self.cell_m,
        );
        Vec3::from_array(d)
    }
}

/// A pose `alpha` of the way from `prev` to `now` (decision 0411): each node matrix taken
/// apart and blended like an entity placement, morph weights straight. A pose whose node or
/// weight counts changed is drawn as it is now.
fn blend_pose(prev: &Pose, now: &Pose, alpha: f32) -> Pose {
    if prev.nodes.len() != now.nodes.len() {
        return now.clone();
    }
    let nodes = prev
        .nodes
        .iter()
        .zip(&now.nodes)
        .map(|(a, b)| {
            let (sa, ra, ta) = Mat4::from_cols_array(a).to_scale_rotation_translation();
            let (sb, rb, tb) = Mat4::from_cols_array(b).to_scale_rotation_translation();
            Mat4::from_scale_rotation_translation(sa.lerp(sb, alpha), ra.slerp(rb, alpha), ta.lerp(tb, alpha))
                .to_cols_array()
        })
        .collect();
    let morph_weights = now
        .morph_weights
        .iter()
        .enumerate()
        .map(|(i, w)| match prev.morph_weights.get(i) {
            Some(p) if p.len() == w.len() => p.iter().zip(w).map(|(x, y)| x + (y - x) * alpha).collect(),
            _ => w.clone(),
        })
        .collect();
    Pose { nodes, morph_weights }
}

/// The entity's translation and rotation (not its scale) from its world matrix `base`, then
/// the placement's offset, rotation and scale.
fn placed_matrix(base: Mat4, m: &ModelPlacement) -> Mat4 {
    let (_, rotation, translation) = base.to_scale_rotation_translation();
    let local = Quat::from_xyzw(m.rotation.x, m.rotation.y, m.rotation.z, m.rotation.w).normalize();
    Mat4::from_scale_rotation_translation(
        v3(m.scale),
        rotation * local,
        translation + rotation * v3(m.offset),
    )
}

/// Extracts the frame from the world at its latest tick.
pub fn extract(world: &bevy_ecs::world::World) -> FrameData {
    extract_at(world, 1.0)
}

/// The fonts a scene asks to have ready (decision 0713): `UiFontsReady`, then the
/// `UiFontDefault` font.
fn fonts_ready(world: &bevy_ecs::world::World) -> Vec<String> {
    use engine_core::ui::{UiFontDefault, UiFontsReady};
    let mut out: Vec<String> = world
        .get_resource::<UiFontsReady>()
        .map(|r| r.fonts.clone())
        .unwrap_or_default();
    if let Some(d) = world.get_resource::<UiFontDefault>() {
        out.push(d.font.clone());
    }
    out.retain(|f| !f.trim().is_empty());
    out
}

/// Turns screen texts with a `UiTextStyle`, or all of them under a `UiFontDefault`, into
/// [`UiLook::FontText`] (decision 0521). A separate pass so the bitmap path stays as it was.
fn font_text(world: &bevy_ecs::world::World, ui: &mut [UiDraw]) {
    use engine_core::ui::{UiFontDefault, UiOnCanvas, UiTextStyle};
    let default = world
        .get_resource::<UiFontDefault>()
        .filter(|d| !d.font.trim().is_empty());
    let mut styles: std::collections::HashMap<u64, &UiTextStyle> = std::collections::HashMap::new();
    if let Some(mut q) =
        world.try_query_filtered::<(&SceneId, &UiTextStyle), bevy_ecs::query::Without<UiOnCanvas>>()
    {
        styles.extend(q.iter(world).map(|(id, style)| (id.0, style)));
    }
    if styles.is_empty() && default.is_none() {
        return;
    }
    for draw in ui.iter_mut() {
        let UiLook::Text { text, size, color } = &mut draw.look else {
            continue;
        };
        // Cloned: the frame outlives this borrow of the world. The scene's default font joins
        // the end of an entity's own chain, so the renderer needs nothing else.
        let style = match (styles.get(&draw.entity), default) {
            (Some(style), Some(d)) => engine_core::ui::UiTextStyle {
                font: format!("{},{}", style.font, d.font),
                ..(*style).clone()
            },
            (Some(style), None) => (*style).clone(),
            (None, Some(d)) => engine_core::ui::UiTextStyle::plain(&d.font),
            (None, None) => continue,
        };
        draw.look = UiLook::FontText {
            text: std::mem::take(text),
            size: *size,
            color: *color,
            style,
        };
    }
}

/// Extracts the frame `alpha` (0..1) of the way from the latest tick toward the next one
/// (passed to bulk draw hooks for smooth motion between ticks).
///
/// One query per kind of drawable (each visits only the archetypes that have it), then a
/// sort by stable id, so the cost is proportional to what is drawn, and the order does not
/// depend on storage layout.
pub fn extract_at(world: &bevy_ecs::world::World, alpha: f32) -> FrameData {
    build(world, alpha, None, None)
}

/// [`extract`] for a frame that will be drawn from the camera with scene id `camera`: draw
/// hooks get that camera's eye (decision 1002). Pass the id that the render call is given.
/// `None`, or an id without a `Camera`, is [`extract`].
pub fn extract_for(world: &bevy_ecs::world::World, camera: Option<u64>) -> FrameData {
    build(world, 1.0, None, camera)
}

/// Extracts the frame `alpha` (0..1) of the way from the tick before to the latest tick
/// (decision 0410): placed entities are blended from their records in `history` (see
/// [`crate::pace`]), skinned poses too, and shader and particle time is
/// `(tick - 1 + alpha) * dt`. An entity without a record is drawn at its latest placement;
/// `FrameInterpolation.snap_distance` and `MotionSnap` snap as that resource describes. A
/// history that is not from the tick right before draws the latest tick.
pub fn extract_blended(world: &bevy_ecs::world::World, alpha: f32, history: &MotionHistory) -> FrameData {
    build(world, alpha, Some(&Blend::new(world, alpha, history)), None)
}

/// [`extract_blended`] for a frame drawn from `camera`, as [`extract_for`].
pub(crate) fn extract_blended_for(
    world: &bevy_ecs::world::World,
    alpha: f32,
    history: &MotionHistory,
    camera: Option<u64>,
) -> FrameData {
    build(world, alpha, Some(&Blend::new(world, alpha, history)), camera)
}

impl<'a> Blend<'a> {
    pub(crate) fn new(world: &bevy_ecs::world::World, alpha: f32, history: &'a MotionHistory) -> Self {
        let snap = world
            .get_resource::<engine_core::spatial::FrameInterpolation>()
            .map_or(0.0, |f| f.snap_distance);
        Blend {
            history,
            alpha: alpha.clamp(0.0, 1.0),
            tick: world
                .get_resource::<engine_core::builtin::SimClock>()
                .map_or(0, |c| c.tick),
            snap_sq: (snap > 0.0).then_some(snap * snap),
            snaps: world.components().component_id::<MotionSnap>().is_some(),
        }
    }
}

/// While the game is paused: the game time particles stand at, the end of the last tick that
/// ran (0 when none has). `None` when the latest tick ran.
fn frozen_particle_time(world: &bevy_ecs::world::World) -> Option<f64> {
    let pause = world
        .get_resource::<engine_core::time::TickPause>()
        .filter(|p| p.paused)?;
    let dt = world
        .get_resource::<engine_core::builtin::FixedStep>()
        .map_or(engine_core::builtin::DEFAULT_DT, |s| s.dt);
    Some(pause.last_run.map_or(0.0, |t| (t + 1) as f64 * f64::from(dt)))
}

fn build(
    world: &bevy_ecs::world::World,
    alpha: f32,
    blend: Option<&Blend>,
    camera: Option<u64>,
) -> FrameData {
    use engine_core::ui::{UiClip, UiImage, UiNode, UiOnCanvas, UiRect, UiRotate, UiText};
    // The world's last asset reload batch (decision 0540), for the renderer to follow.
    let mut frame = FrameData {
        asset_reloads: world.get_resource::<engine_core::reload::AssetReloads>().cloned(),
        extracted_for: camera,
        ..FrameData::default()
    };
    if let Some(a) = world.get_resource::<AmbientLight>() {
        frame.ambient = Vec3::new(a.color.r, a.color.g, a.color.b) * a.intensity;
    }
    frame.shadows = world.get_resource::<Shadows>().copied();
    frame.exposure = world.get_resource::<ToneMapping>().map(|t| t.exposure);
    frame.tone_curve = world
        .get_resource::<engine_core::spatial::ToneCurve>()
        .map(|c| c.kind)
        .unwrap_or_default();
    frame.fog = world
        .get_resource::<Fog>()
        .map(|f| (rgb(f.color), f.density.max(0.0)));
    frame.fog_height = frame
        .fog
        .and(world.get_resource::<FogHeight>())
        .map(|h| FogHeightData {
            base: h.base,
            // The check refuses 0; the floor keeps a scene loaded without checks finite.
            falloff: h.falloff.max(1e-4),
            sun_tint: rgb(h.sun_tint),
        });
    frame.sky = world
        .get_resource::<SkyLight>()
        .map(|s| (rgb(s.sky) * s.intensity, rgb(s.ground) * s.intensity));
    frame.bloom = world
        .get_resource::<Bloom>()
        .map(|b| (b.threshold.max(0.0), b.intensity.max(0.0)));
    frame.effects = crate::effects::Effects::from_world(world);
    frame.anti_aliasing = world
        .get_resource::<engine_core::post::AntiAliasing>()
        .copied()
        .unwrap_or_default();
    frame.ambient_occlusion = world
        .get_resource::<engine_core::occlusion::AmbientOcclusion>()
        .copied()
        .filter(|a| !a.is_neutral());
    frame.depth_of_field = world
        .get_resource::<engine_core::depth_of_field::DepthOfField>()
        .copied()
        .filter(|d| !d.is_neutral());
    frame.texture_compression = world.get_resource::<TextureCompression>().map(|t| t.normal_maps);
    frame.lod = world.get_resource::<LevelOfDetail>().map(|l| crate::cull::Lod {
        medium_below: l.medium_below.max(0.0),
        low_below: l.low_below.max(0.0),
        hide_below: l.hide_below.max(0.0),
    });
    frame.occlusion = world
        .get_resource::<engine_core::spatial::OcclusionCulling>()
        .map(|o| {
            (
                o.resolution.clamp(32, 512),
                o.min_size.max(0.0),
                o.max_occluders.clamp(1, 1024),
            )
        });
    let render_scale = world.get_resource::<RenderScale>();
    let foveation = world.get_resource::<Foveation>();
    if render_scale.is_some() || foveation.is_some() {
        frame.scale = Some(crate::scale::ScaleSettings {
            scale: render_scale.map_or(1.0, |r| r.scale),
            sharpness: render_scale.map_or(0.0, |r| r.sharpness),
            foveation: foveation.map_or(0.0, |f| f.inner_radius),
        });
    }
    frame.environment = world.get_resource::<Environment>().map(|e| {
        let (sky, ground) = world
            .get_resource::<SkyLight>()
            .map_or((Vec3::new(0.45, 0.62, 0.9), Vec3::new(0.32, 0.29, 0.26)), |s| {
                (rgb(s.sky), rgb(s.ground))
            });
        EnvironmentData {
            image: e.image.clone(),
            intensity: e.intensity.max(0.0),
            background: e.background,
            sky,
            ground,
        }
    });
    frame.cascades = world
        .get_resource::<ShadowCascades>()
        .filter(|c| c.count >= 2 && c.far > 0.0)
        .map(|c| (c.count.min(4), c.far));
    frame.ray_tracing = world.get_resource::<RayTracing>().copied();
    // A player's quality preset (decision 0610): presentation, so applied here and not in the world.
    if let Some(q) = world.get_resource::<engine_core::quality::QualityOverrides>() {
        crate::quality::apply(&mut frame, q);
    }
    type Place<'a> = (Option<&'a Transform>, Option<&'a Position>, Option<&'a LookAt>);
    let view_shift = ViewShift::of_world(world);
    let shift = view_shift.as_ref();
    frame.view_cell = shift.map(|s| s.origin);
    let offs = world.components().component_id::<Off>().is_some();
    let off = |e: bevy_ecs::entity::Entity| offs && world.get::<Off>(e).is_some();
    if let Some(mut q) = world.try_query::<(bevy_ecs::entity::Entity, &SceneId, &ReflectionProbe, Place)>() {
        let mut probes: Vec<ProbeData> = q
            .iter(world)
            .filter(|(e, ..)| !off(*e))
            .map(|(e, id, probe, pl)| ProbeData {
                entity: id.0,
                position: place(world, (blend, shift), e, id.0, pl).w_axis.truncate(),
                extent: v3(probe.extent).abs().max(Vec3::splat(0.05)),
                resolution: probe.resolution.clamp(32, 512),
            })
            .collect();
        probes.sort_by_key(|p| p.entity);
        probes.truncate(MAX_PROBES);
        frame.probes = probes;
    }
    light_grid(world, (blend, shift), &off, &mut frame);

    if let Some(mut q) = world.try_query::<(bevy_ecs::entity::Entity, &SceneId, &Camera, Place)>() {
        // Looked up per camera only once a world has the component (decisions 0413, 0414).
        let has = |c: Option<bevy_ecs::component::ComponentId>| c.is_some();
        let layered = has(world.components().component_id::<RenderLayers>());
        let viewed = has(world.components().component_id::<CameraView>());
        let targeted = has(world.components().component_id::<CameraTarget>());
        let scaled = has(world.components().component_id::<engine_core::frame::ViewScale>());
        for (e, id, camera, pl) in q.iter(world) {
            if off(e) {
                continue;
            }
            frame.cameras.push(CameraData {
                entity: id.0,
                camera: if scaled {
                    scale_camera(*camera, engine_core::frame::view_scale(world, e))
                } else {
                    *camera
                },
                world: place(world, (blend, shift), e, id.0, pl),
                layers: if layered {
                    world
                        .get::<RenderLayers>(e)
                        .map_or(RenderLayers::CAMERA_DEFAULT, |l| l.mask)
                } else {
                    RenderLayers::CAMERA_DEFAULT
                },
            });
            if viewed && let Some(v) = world.get::<CameraView>(e) {
                frame.camera_views.push(CameraViewData {
                    entity: id.0,
                    rect: v.rect,
                    order: v.order,
                });
            }
            if targeted && let Some(t) = world.get::<CameraTarget>(e) {
                frame.camera_targets.push(CameraTargetData {
                    entity: id.0,
                    image: format!("{}{}", CameraTarget::IMAGE_PREFIX, t.image),
                    width: t.width,
                    height: t.height,
                });
            }
        }
        frame.cameras.sort_by_key(|c| c.entity);
        frame.camera_views.sort_by_key(|v| (v.order, v.entity));
        frame.camera_targets.sort_by_key(|t| t.entity);
    }
    let mut characters = Vec::new();
    // `Pose` is looked up separately: a query naming a component type the world has never
    // seen (no animation module) matches nothing, even inside `Option`.
    let poses = world
        .components()
        .component_id::<engine_core::spatial::Pose>()
        .is_some();
    // `Hidden` entities (decision 0320) and off entities (decision 0342) are skipped; each is
    // looked up per entity only once a world has one.
    let hides = world.components().component_id::<Hidden>().is_some();
    let hidden = |e: bevy_ecs::entity::Entity| {
        (hides && world.get::<Hidden>(e).is_some()) || (offs && world.get::<Off>(e).is_some())
    };
    if let Some(mut q) = world.try_query::<(
        bevy_ecs::entity::Entity,
        &SceneId,
        &Model,
        Option<&Material>,
        Place,
    )>() {
        // Share one allocation per distinct asset path (and material map).
        let mut names: std::collections::BTreeMap<(&str, &str), std::sync::Arc<str>> = Default::default();
        let maps = world
            .components()
            .component_id::<engine_core::shader::MaterialMap>()
            .is_some();
        frame.meshes.reserve(q.iter(world).len());
        let emissives = world.components().component_id::<Emissive>().is_some();
        let placements = world.components().component_id::<ModelPlacement>().is_some();
        let lamps = world.components().component_id::<CastShadows>().is_some();
        let tints = world.components().component_id::<Tint>().is_some();
        let layered = world.components().component_id::<RenderLayers>().is_some();
        let surfaces = world.components().component_id::<MaterialTextures>().is_some()
            || world.components().component_id::<WorldTiling>().is_some();
        let shaders = world
            .components()
            .component_id::<engine_core::shader::ShaderMaterial>()
            .is_some();
        let bodies = world
            .components()
            .component_id::<engine_core::spatial::BodyCharacter>()
            .is_some();
        for (e, id, model, material, pl) in q.iter(world) {
            if hidden(e) {
                continue;
            }
            let shader = if shaders {
                world
                    .get::<engine_core::shader::ShaderMaterial>(e)
                    .map(|s| shader_index(&mut frame.shader_materials, s))
            } else {
                None
            };
            let emissive = if emissives {
                world
                    .get::<Emissive>(e)
                    .map_or(Vec3::ZERO, |m| rgb(m.color) * m.intensity.max(0.0))
            } else {
                Vec3::ZERO
            };
            let pose = if poses {
                world.get::<engine_core::spatial::Pose>(e)
            } else {
                None
            };
            // A `ShaderMaterial` draws every part, so a map beside it has nothing to say.
            let map = maps
                .then(|| world.get::<engine_core::shader::MaterialMap>(e))
                .flatten()
                .filter(|_| shader.is_none());
            let asset = model_asset(&mut names, &model.asset, map);
            let placement = if placements {
                world.get::<ModelPlacement>(e)
            } else {
                None
            };
            let base = place(world, (blend, shift), e, id.0, pl);
            // A pose is blended from the tick before when the placement is (decision 0411).
            let pose = pose.map(|now| {
                let prev = blend.and_then(|b| {
                    b.record(world, e, id.0, crate::pace::parts(pl.0, pl.1).0)
                        .and_then(|r| r.pose.as_ref())
                        .map(|p| (p, b.alpha))
                });
                std::sync::Arc::new(match prev {
                    Some((p, a)) => blend_pose(p, now, a),
                    None => now.clone(),
                })
            });
            // A body of a crowd up close is drawn with that crowd (decision 0839).
            if bodies
                && let (Some(pose), Some(b)) = (&pose, world.get::<engine_core::spatial::BodyCharacter>(e))
            {
                characters.push(crate::renderer::crowd::CharacterDraw {
                    entity: id.0,
                    world: match placement {
                        Some(m) => placed_matrix(base, m),
                        None => base,
                    },
                    pose: std::sync::Arc::clone(pose),
                    character: b.clone(), // the frame owns what it draws
                    eased: world
                        .get_resource::<engine_core::spatial::EasedParts>()
                        .map_or_else(Vec::new, |p| p.of(id.0).to_vec()),
                });
                continue;
            }
            frame.meshes.push(MeshDraw {
                entity: id.0,
                asset,
                world: match placement {
                    Some(m) => placed_matrix(base, m),
                    None => base,
                },
                material: material.copied(),
                pose,
                emissive,
                lamp: lamps && world.get::<CastShadows>(e).is_some(),
                shader,
                tint: if tints {
                    world
                        .get::<Tint>(e)
                        .map(|t| [t.color.r, t.color.g, t.color.b, t.color.a])
                } else {
                    None
                },
                surface: if surfaces {
                    surface_index(&mut frame.surfaces, world, e)
                } else {
                    None
                },
                layers: if layered {
                    world
                        .get::<RenderLayers>(e)
                        .map_or(RenderLayers::MODEL_DEFAULT, |l| l.mask)
                } else {
                    RenderLayers::MODEL_DEFAULT
                },
            });
        }
        frame.meshes.sort_unstable_by_key(|m| m.entity);
    }
    if let Some(mut q) = world.try_query::<(bevy_ecs::entity::Entity, &SceneId, &ParticleEmitter, Place)>() {
        // A paused game's emitters stand at the end of the last tick that ran; those on
        // `WhilePaused` entities go on with the tick counter (decision 0357).
        let frozen_at = frozen_particle_time(world);
        let live = engine_core::time::LiveOnly(frozen_at.is_some());
        for (e, id, emitter, pl) in q.iter(world) {
            if hidden(e) {
                continue;
            }
            frame.particles.push(ParticleDraw {
                entity: id.0,
                world: place(world, (blend, shift), e, id.0, pl),
                emitter: emitter.clone(),
                parts: engine_core::particles::ParticleParts::of(world, e),
                frozen_at: if live.skips(world, e) { frozen_at } else { None },
            });
        }
        frame.particles.sort_unstable_by_key(|p| p.entity);
    }
    if let Some(mut q) = world.try_query::<(
        bevy_ecs::entity::Entity,
        &SceneId,
        &Sprite,
        Option<&SpriteRegion>,
        Place,
    )>() {
        use engine_core::sprite::{SpriteAnchor, SpriteFlip, SpriteSlice, SpriteSort};
        let normals = world.contains_resource::<engine_core::light2d::Darkness2d>()
            && world
                .components()
                .component_id::<engine_core::light2d::SpriteNormal>()
                .is_some();
        for (e, id, sprite, region, pl) in q.iter(world) {
            if hidden(e) {
                continue;
            }
            let mut world_m = place(world, (blend, shift), e, id.0, pl);
            if let Some(p) = world.get::<engine_core::sprite::Parallax>(e) {
                // Presentation only (decision 0446): the picture moves, the entity does not.
                let eye = frame
                    .eye_camera()
                    .map_or([0.0; 3], |c| c.world.w_axis.truncate().to_array());
                let o = p.offset(eye);
                world_m.w_axis += glam::Vec4::new(o[0], o[1], o[2], 0.0);
            }
            let look = SpriteLook {
                flip: world.get::<SpriteFlip>(e).map_or((false, false), |f| (f.x, f.y)),
                anchor: world.get::<SpriteAnchor>(e).map(|a| Vec2::new(a.x, a.y)),
                sort_y: world
                    .get::<SpriteSort>(e)
                    .filter(|s| s.by_y)
                    .map(|_| world_m.w_axis.y),
                slice: world.get::<SpriteSlice>(e).copied(),
            };
            frame.sprites.push(SpriteDraw {
                entity: id.0,
                // The frame owns its draw list; the image name is copied once per sprite.
                image: sprite.image.clone(),
                world: world_m,
                size: Vec2::new(sprite.size.x, sprite.size.y),
                color: rgba(sprite.color),
                layer: sprite.layer,
                region: region.copied(),
                look,
                // Copied once per sprite with a normal map, as `image` is.
                normal: if normals {
                    world
                        .get::<engine_core::light2d::SpriteNormal>(e)
                        .map(|n| n.image.clone())
                } else {
                    None
                },
            });
        }
    }
    frame.pixel_art = world
        .get_resource::<engine_core::sprite::PixelArt>()
        .is_some_and(|p| p.on);
    frame.light2d = crate::light2d::extract(
        world,
        |e, id| {
            let pl = (
                world.get::<Transform>(e),
                world.get::<Position>(e),
                world.get::<LookAt>(e),
            );
            place(world, (blend, shift), e, id, pl)
        },
        hidden,
    );
    // Nodes on a world canvas are drawn by the canvas's module, not on the screen.
    if let Some(mut q) = world.try_query_filtered::<(
        bevy_ecs::entity::Entity,
        &SceneId,
        &UiNode,
        Option<&UiRect>,
        Option<&UiText>,
        Option<&UiImage>,
        Option<&UiClip>,
        Option<&UiRotate>,
    ), (
        bevy_ecs::query::Without<UiOnCanvas>,
        bevy_ecs::query::Without<Off>,
    )>() {
        // Transitions (decision 0531), empty for scenes without any.
        let motions = engine_core::ui_motion::motions(world);
        let cutoff = world.get_resource::<engine_core::ui::ScreenUiCutoff>();
        let labels = engine_core::tokens::TextLabels::of(world);
        frame.ui_scale = world.get_resource::<engine_core::ui::ScreenUiScale>().copied();
        frame.ui_player = world.get_resource::<engine_core::ui::UiPlayerScale>().copied();
        let ui_views = world
            .components()
            .component_id::<engine_core::ui::UiView>()
            .is_some();
        // The caption area follows the player's captions (decision 0687).
        let captions = engine_core::captions::Look::of(world);
        for (e, id, node, r, t, i, clip, rotate) in q.iter(world) {
            if !engine_core::ui::ScreenUiCutoff::shows(cutoff, node.layer) {
                continue;
            }
            let caption = captions.for_entity(world, e);
            if matches!(caption, Some(None)) {
                continue;
            }
            let motion = engine_core::ui_motion::motion_of(&motions, id.0);
            if motion.gone() {
                continue;
            }
            let look = if let Some(r) = r {
                let mut color = rgba(r.color);
                if let Some(Some(c)) = caption {
                    color[3] = c.background;
                }
                Some(UiLook::Rect {
                    color: motion.color(color),
                })
            } else if let Some(t) = t {
                Some(UiLook::Text {
                    text: labels.resolve(&t.text).into_owned(),
                    size: t.size * motion.scale * caption.flatten().map_or(1.0, |c| c.size),
                    color: motion.color(rgba(t.color)),
                })
            } else {
                i.map(|i| UiLook::Image {
                    image: i.image.clone(),
                    color: motion.color(rgba(i.color)),
                })
            };
            if let Some(look) = look {
                frame.ui.push(UiDraw {
                    entity: id.0,
                    node: motion.node(node),
                    look,
                    clip: clip.copied(),
                    rotate: rotate.copied(),
                    view: if ui_views {
                        world.get::<engine_core::ui::UiView>(e).map(|v| v.camera)
                    } else {
                        None
                    },
                    follow: None,
                });
            }
        }
    }
    font_text(world, &mut frame.ui);
    // A language written right to left mirrors the screen UI (decision 0682); a node that
    // follows a point in the world stays on it.
    if world
        .get_resource::<engine_core::strings::Translations>()
        .is_some_and(|t| t.mirror)
    {
        for u in frame.ui.iter_mut().filter(|u| u.follow.is_none()) {
            u.node = u.node.mirrored();
            u.clip = u.clip.map(|c| c.mirrored());
        }
    }
    frame.fonts_ready = fonts_ready(world);
    if let Some(r) = world.get_resource::<engine_core::ready::RenderReady>() {
        frame.render_ready = r.clone();
    }
    // Screen drawings of modules (widget panels, decision 0524), already cut by the cutoff.
    for d in engine_core::ui_screen::ScreenDrawHooks::collect(world, true) {
        frame.ui.push(UiDraw {
            entity: d.entity,
            node: d.node,
            look: UiLook::Quads {
                image: d.image,
                units: [d.units.x, d.units.y],
                quads: d.quads,
            },
            clip: d.clip,
            rotate: d.rotate,
            view: None,
            follow: None,
        });
    }
    follow_nodes(world, (blend, shift), &mut frame.ui);
    if let Some(mut q) = world.try_query::<(bevy_ecs::entity::Entity, &SceneId, &DirectionalLight)>() {
        let mut lights: Vec<(u64, LightData)> = q
            .iter(world)
            .filter(|(e, ..)| !off(*e))
            .map(|(_, id, light)| {
                (
                    id.0,
                    LightData {
                        direction: v3(light.direction).normalize_or(Vec3::NEG_Y),
                        radiance: Vec3::new(light.color.r, light.color.g, light.color.b) * light.illuminance,
                    },
                )
            })
            .collect();
        lights.sort_by_key(|(id, _)| *id);
        frame.lights = lights.into_iter().map(|(_, l)| l).collect();
    }
    let mut local: Vec<(u64, LocalLightData)> = Vec::new();
    let casters = world.components().component_id::<CastShadows>().is_some();
    let shadow_of = |e: bevy_ecs::entity::Entity| {
        if !casters {
            return None;
        }
        world
            .get::<CastShadows>(e)
            .map(|c| (c.resolution.clamp(128, 1024), c.softness.clamp(0.0, 4.0)))
    };
    if let Some(mut q) = world.try_query::<(bevy_ecs::entity::Entity, &SceneId, &PointLight, Place)>() {
        for (e, id, light, pl) in q.iter(world) {
            if hidden(e) {
                continue;
            }
            local.push((
                id.0,
                LocalLightData {
                    position: place(world, (blend, shift), e, id.0, pl).w_axis.truncate(),
                    radiance: rgb(light.color) * light.intensity,
                    range: light.range.max(1e-3),
                    direction: Vec3::NEG_Y,
                    cos_inner: -2.0,
                    cos_outer: -3.0,
                    shadow: shadow_of(e),
                },
            ));
        }
    }
    if let Some(mut q) = world.try_query::<(bevy_ecs::entity::Entity, &SceneId, &SpotLight, Place)>() {
        for (e, id, light, pl) in q.iter(world) {
            if hidden(e) {
                continue;
            }
            let outer = light.outer_angle_degrees.clamp(0.1, 89.9);
            let inner = light.inner_angle_degrees.clamp(0.0, outer - 0.05);
            local.push((
                id.0,
                LocalLightData {
                    position: place(world, (blend, shift), e, id.0, pl).w_axis.truncate(),
                    radiance: rgb(light.color) * light.intensity,
                    range: light.range.max(1e-3),
                    direction: v3(light.direction).normalize_or(Vec3::NEG_Y),
                    cos_inner: inner.to_radians().cos(),
                    cos_outer: outer.to_radians().cos(),
                    shadow: shadow_of(e),
                },
            ));
        }
    }
    local.sort_by_key(|(id, _)| *id);
    view_lights(world, frame.eye_camera(), alpha, &mut local);
    frame.local_lights = local.into_iter().map(|(_, l)| l).collect();
    if let Some(meshes) = world.get_resource::<engine_core::mesh::GameMeshes>() {
        frame.game_meshes = meshes.snapshot();
    }
    if let Some(images) = world.get_resource::<engine_core::image::GameImages>() {
        frame.game_images = images.snapshot();
    }
    engine_core::jobdata::add_job_images(world, &mut frame.game_images);
    {
        let tick = world
            .get_resource::<engine_core::builtin::SimClock>()
            .map_or(0, |c| c.tick);
        let dt = world
            .get_resource::<engine_core::builtin::FixedStep>()
            .map_or(engine_core::builtin::DEFAULT_DT, |s| s.dt);
        // A blended frame shows the moment between the tick before and the latest (0410).
        let behind = if blend.is_some() { 1.0 } else { 0.0 };
        frame.time_f64 = (tick as f64 + alpha.clamp(0.0, 1.0) as f64 - behind).max(0.0) * dt as f64;
        frame.time = frame.time_f64 as f32;
        frame.step_seconds = dt as f64;
    }
    // Copied: the hooks below fill other parts of the frame while they look at it.
    let viewer = frame.eye_camera().copied();
    view_particles(world, viewer.as_ref(), alpha, &mut frame.particles);
    decals(world, (blend, shift), &mut frame);
    if let Some(mut q) = world.try_query::<(&SceneId, &engine_core::see_through::SeeThrough)>() {
        frame.see_through = q.iter(world).map(|(id, s)| (id.0, *s)).collect();
        frame.see_through.sort_unstable_by_key(|(id, _)| *id);
    }
    crate::water::extract(world, (blend, shift), &mut frame);
    if let Some(shaders) = world.get_resource::<engine_core::shader::GameShaders>() {
        frame.game_shaders = shaders.snapshot();
    }
    if let Some(values) = world.get_resource::<engine_core::shader::GameShaderFrame>() {
        frame.game_frame = Some(values.values);
    }
    frame.sky_dome = sky_dome(world, &frame.lights);
    crate::clouds::extract(world, &mut frame, shift);
    // Hooks draw in cell zero's frame: they get the eye there, and what they add is moved into
    // the view's frame (decision 0379).
    let to_hooks = |p: [f32; 3]| shift.map_or(p, |s| s.view_to_cell_zero(p));
    if let Some(hooks) = world.get_resource::<engine_core::spatial::BulkDrawHooks>() {
        let camera = viewer.map(|c| c.world);
        let context = engine_core::spatial::BulkDrawContext {
            alpha: alpha.clamp(0.0, 1.0),
            eye: camera.map(|m| to_hooks(m.w_axis.truncate().to_array())),
            forward: camera.map(|m| (-m.z_axis.truncate()).normalize_or(Vec3::NEG_Z).to_array()),
        };
        let first = frame.bulk.len();
        for hook in &hooks.0 {
            hook(world, &context, &mut frame.bulk);
        }
        if let Some(s) = shift {
            for d in &mut frame.bulk[first..] {
                for t in &mut d.transforms {
                    let p = s.to_view([t[9], t[10], t[11]]);
                    t[9..12].copy_from_slice(&p);
                }
            }
        }
    }
    crate::renderer::crowd::extract(world, viewer.as_ref(), alpha.clamp(0.0, 1.0), &mut frame.crowds);
    characters.sort_unstable_by_key(|c: &crate::renderer::crowd::CharacterDraw| c.entity);
    crate::renderer::crowd::place_characters(&mut frame.crowds, characters);
    frame.bodies = world
        .get_resource::<engine_core::spatial::BodyTable>()
        .filter(|t| !t.is_empty())
        .map(|t| (t.version(), t.shared()));
    if let Some(table) = world.get_resource::<engine_core::spatial::BodyTable>() {
        frame.body_parts = Some(table.shared_parts());
        frame.body_mid_parts = Some(table.shared_mid_parts());
    }
    if let Some(hooks) = world.get_resource::<engine_core::spatial::QuadDrawHooks>() {
        let eye = viewer.map_or([0.0; 3], |c| c.world.w_axis.truncate().to_array());
        let ctx = engine_core::spatial::QuadContext {
            alpha: alpha.clamp(0.0, 1.0),
            eye: to_hooks(eye),
        };
        let first = frame.quads.len();
        for hook in &hooks.0 {
            hook(world, &ctx, &mut frame.quads);
        }
        if let Some(s) = shift {
            for q in &mut frame.quads[first..] {
                for v in &mut q.vertices {
                    v.position = s.to_view(v.position);
                }
            }
        }
    }
    if let Some(hooks) = world.get_resource::<engine_core::spatial::SpriteDrawHooks>() {
        let eye = viewer.map_or([0.0; 3], |c| c.world.w_axis.truncate().to_array());
        let ctx = engine_core::spatial::QuadContext {
            alpha: alpha.clamp(0.0, 1.0),
            eye,
        };
        for hook in &hooks.0 {
            hook(world, &ctx, &mut frame.sprite_batches);
        }
        // Stable: equal keys keep hook order.
        frame.sprite_batches.sort_by_key(|b| (b.layer, b.order));
    }
    // Stable draw order for sprites: layer, then entity id; inside a layer, sprites sorted by
    // Y (decision 0442) come after the others, highest Y first.
    frame.sprites.sort_by(|a, b| {
        (a.layer, a.look.sort_y.is_some())
            .cmp(&(b.layer, b.look.sort_y.is_some()))
            .then_with(|| match (a.look.sort_y, b.look.sort_y) {
                (Some(ya), Some(yb)) => yb.total_cmp(&ya),
                _ => std::cmp::Ordering::Equal,
            })
            .then(a.entity.cmp(&b.entity))
    });
    frame.ui.sort_by_key(|u| (u.node.layer, u.entity));
    frame
}

/// Puts `UiFollow` nodes over their targets (decision 0531): the target's blended place in the
/// view's frame, as the world draws it. A node whose target is missing or off is not drawn.
fn follow_nodes(
    world: &bevy_ecs::world::World,
    (blend, shift): (Option<&Blend>, Option<&ViewShift>),
    ui: &mut Vec<UiDraw>,
) {
    let Some(mut q) = world.try_query::<(&SceneId, &engine_core::ui_motion::UiFollow)>() else {
        return;
    };
    let follows: Vec<(u64, engine_core::ui_motion::UiFollow)> =
        q.iter(world).map(|(id, f)| (id.0, *f)).collect();
    if follows.is_empty() {
        return;
    }
    // One pass over the entities finds every target's blended place.
    let mut places: std::collections::BTreeMap<u64, Vec3> = std::collections::BTreeMap::new();
    let Some(mut targets) = world.try_query::<(
        bevy_ecs::entity::Entity,
        &SceneId,
        Option<&Transform>,
        Option<&Position>,
        Option<&LookAt>,
    )>() else {
        return;
    };
    for (e, id, t, p, l) in targets.iter(world) {
        if follows.iter().any(|(_, f)| f.target.0 == id.0) && world.get::<Off>(e).is_none() {
            places.insert(
                id.0,
                place(world, (blend, shift), e, id.0, (t, p, l)).w_axis.truncate(),
            );
        }
    }
    ui.retain_mut(|u| match follows.iter().find(|(n, _)| *n == u.entity) {
        None => true,
        Some((_, f)) => match places.get(&f.target.0) {
            Some(at) => {
                let w = *at + Vec3::new(f.world_offset.x, f.world_offset.y, f.world_offset.z);
                u.follow = Some(UiFollowAt {
                    world: w.to_array(),
                    offset: [f.offset.x, f.offset.y],
                });
                true
            }
            None => false,
        },
    });
}

/// Camera context for view-only hooks (decision 0407).
fn view_context(camera: Option<&CameraData>, alpha: f32) -> engine_core::spatial::QuadContext {
    engine_core::spatial::QuadContext {
        alpha: alpha.clamp(0.0, 1.0),
        eye: camera.map_or([0.0; 3], |c| c.world.w_axis.truncate().to_array()),
    }
}

/// The frame's decals and the entities that refuse them (REN-7, decision 0391). A hidden or
/// switched-off decal, one with nothing left of its fade and one with no strength are left
/// out, so they cost nothing.
fn decals(
    world: &bevy_ecs::world::World,
    (blend, shift): (Option<&Blend>, Option<&ViewShift>),
    frame: &mut FrameData,
) {
    use engine_core::decal::{Decal, DecalSurface, RefuseDecals};
    if let Some(mut q) = world.try_query::<(&SceneId, &RefuseDecals)>() {
        frame.refuse_decals = q.iter(world).map(|(id, _)| id.0).collect();
        frame.refuse_decals.sort_unstable();
    }
    type Place<'a> = (Option<&'a Transform>, Option<&'a Position>, Option<&'a LookAt>);
    let Some(mut q) = world.try_query::<(
        bevy_ecs::entity::Entity,
        &SceneId,
        &Decal,
        Option<&DecalSurface>,
        Place,
    )>() else {
        return;
    };
    let hides = world.components().component_id::<Hidden>().is_some();
    let offs = world.components().component_id::<Off>().is_some();
    for (e, id, d, surface, pl) in q.iter(world) {
        if (hides && world.get::<Hidden>(e).is_some()) || (offs && world.get::<Off>(e).is_some()) {
            continue;
        }
        let opacity = d.opacity.clamp(0.0, 1.0) * d.fade_at(frame.time_f64, frame.step_seconds);
        if opacity <= 0.0 || d.image.is_empty() {
            continue;
        }
        let size = Vec3::new(d.size.x, d.depth, d.size.y).max(Vec3::splat(1e-4));
        let normal = surface.map(|s| s.normal_image.as_str()).filter(|n| !n.is_empty());
        frame.decals.push(DecalData {
            entity: id.0,
            world: place(world, (blend, shift), e, id.0, pl) * Mat4::from_scale(size),
            image: d.image.as_str().into(),
            normal_image: normal.map(Into::into),
            opacity,
            roughness: surface.map_or(-1.0, |s| s.roughness.min(1.0)),
        });
    }
    frame.decals.sort_unstable_by_key(|d| d.entity);
}

/// Emitters from `ParticleDrawHooks`, after the scene's own (decision 0407).
fn view_particles(
    world: &bevy_ecs::world::World,
    camera: Option<&CameraData>,
    alpha: f32,
    out: &mut Vec<ParticleDraw>,
) {
    let Some(hooks) = world.get_resource::<engine_core::particles::ParticleDrawHooks>() else {
        return;
    };
    let ctx = view_context(camera, alpha);
    let mut list = Vec::new();
    for hook in &hooks.0 {
        hook(world, &ctx, &mut list);
    }
    out.extend(list.into_iter().map(|v| ParticleDraw {
        entity: 0,
        world: Mat4::from_cols_array_2d(&v.world),
        emitter: v.emitter,
        parts: v.parts,
        frozen_at: None,
    }));
}

/// Lights from `LightDrawHooks`, after the scene's own, without shadows (decision 0407).
fn view_lights(
    world: &bevy_ecs::world::World,
    camera: Option<&CameraData>,
    alpha: f32,
    local: &mut Vec<(u64, LocalLightData)>,
) {
    let Some(hooks) = world.get_resource::<engine_core::particles::LightDrawHooks>() else {
        return;
    };
    let ctx = view_context(camera, alpha);
    let mut list = Vec::new();
    for hook in &hooks.0 {
        hook(world, &ctx, &mut list);
    }
    for l in list {
        let (direction, cos_inner, cos_outer) = match l.spot {
            Some(s) => {
                let outer = s.outer_angle_degrees.clamp(0.1, 89.9);
                let inner = s.inner_angle_degrees.clamp(0.0, outer - 0.05);
                (
                    Vec3::from_array(s.direction).normalize_or(Vec3::NEG_Y),
                    inner.to_radians().cos(),
                    outer.to_radians().cos(),
                )
            }
            None => (Vec3::NEG_Y, -2.0, -3.0),
        };
        local.push((
            u64::MAX,
            LocalLightData {
                position: Vec3::from_array(l.position),
                radiance: Vec3::from_array(l.radiance),
                range: l.range.max(1e-3),
                direction,
                cos_inner,
                cos_outer,
                shadow: None,
            },
        ));
    }
}

/// The asset a model draws as: its own, or with a material map, the asset string that carries
/// the map (decision 0795), so the renderer's model cache holds the mapped model apart. One
/// allocation per distinct pair.
fn model_asset<'w>(
    names: &mut std::collections::BTreeMap<(&'w str, &'w str), Arc<str>>,
    asset: &'w str,
    map: Option<&'w engine_core::shader::MaterialMap>,
) -> Arc<str> {
    let map = map.map_or("", |m| m.map.as_str());
    Arc::clone(names.entry((asset, map)).or_insert_with(|| {
        if map.is_empty() {
            asset.into()
        } else {
            format!("{asset}{}{map}", engine_core::shader::MAP_MARK).into()
        }
    }))
}

/// Index of `s` in `list`, adding it when new. Materials usually repeat, so the search
/// starts at the last entry; past 64 distinct materials new ones are added without a
/// search (the renderer still shares GPU data between equal ones).
fn shader_index(
    list: &mut Vec<engine_core::shader::ShaderMaterial>,
    s: &engine_core::shader::ShaderMaterial,
) -> u32 {
    if list.len() <= 64
        && let Some(i) = list.iter().rposition(|m| m == s)
    {
        return i as u32;
    }
    list.push(s.clone());
    (list.len() - 1) as u32
}

/// Index of entity `e`'s textures and world tiling in `list`, adding them when new; `None`
/// when it has neither. Few entities carry them, so a linear search is enough.
fn surface_index(
    list: &mut Vec<SurfaceLook>,
    world: &bevy_ecs::world::World,
    e: bevy_ecs::entity::Entity,
) -> Option<u32> {
    let textures = world.get::<MaterialTextures>(e);
    let tiling = world.get::<WorldTiling>(e);
    if textures.is_none() && tiling.is_none() {
        return None;
    }
    let world_metres = tiling.map_or(0.0, |t| t.metres);
    if let Some(i) = list
        .iter()
        .rposition(|s| s.world_metres == world_metres && s.textures.as_ref() == textures)
    {
        return Some(i as u32);
    }
    list.push(SurfaceLook {
        // Cloned once per distinct look per frame: the frame outlives the borrow of the world.
        textures: textures.cloned(),
        world_metres,
    });
    Some((list.len() - 1) as u32)
}

/// `Sky` as the renderer draws it (decision 0393), with the sun placed.
#[derive(Debug, Clone, PartialEq)]
pub struct SkyDomeData {
    pub kind: engine_core::sky::SkyKind,
    /// Linear RGB.
    pub zenith: Vec3,
    pub horizon: Vec3,
    pub ground: Vec3,
    pub haze: f32,
    pub sun_size_degrees: f32,
    pub stars: f32,
    pub shader: String,
    pub intensity: f32,
    /// Toward the sun (normalized): `TimeOfDay`'s sun, else the reverse of the first
    /// directional light, else a fixed afternoon sun.
    pub sun: Vec3,
    /// The first directional light's color times illuminance (zero without one).
    pub sun_color: Vec3,
    /// `TimeOfDay` hours and latitude, when the scene has one.
    pub clock: Option<(f32, f32)>,
}

/// Where the sky's sun stands without `TimeOfDay` or a directional light.
pub const DEFAULT_SUN: Vec3 = Vec3::new(-0.36, 0.6, -0.71);

fn sky_dome(world: &bevy_ecs::world::World, lights: &[LightData]) -> Option<SkyDomeData> {
    let s = world.get_resource::<engine_core::sky::Sky>()?;
    let clock = world
        .get_resource::<engine_core::sky::TimeOfDay>()
        .map(|t| (t.hours, t.latitude));
    let sun = match (clock, lights.first()) {
        (Some((hours, latitude)), _) => Vec3::from(engine_core::sky::sun_direction(hours, latitude)),
        (None, Some(l)) => -l.direction,
        (None, None) => DEFAULT_SUN,
    };
    Some(SkyDomeData {
        kind: s.kind,
        zenith: rgb(s.zenith).max(Vec3::ZERO),
        horizon: rgb(s.horizon).max(Vec3::ZERO),
        ground: rgb(s.ground).max(Vec3::ZERO),
        haze: s.haze.clamp(0.0, 1.0),
        sun_size_degrees: s.sun_size_degrees.clamp(0.0, 20.0),
        stars: s.stars.max(0.0),
        // The frame outlives the world borrow: an owned copy of a short name.
        shader: s.shader.clone(),
        intensity: s.intensity.max(0.0),
        sun: sun.normalize_or(DEFAULT_SUN.normalize()),
        sun_color: lights.first().map_or(Vec3::ZERO, |l| l.radiance),
        clock,
    })
}

/// `FogHeight` as the renderer draws it (decision 0397).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FogHeightData {
    /// Height below which fog has full density (m).
    pub base: f32,
    /// Thinning per meter above `base`, above 0.
    pub falloff: f32,
    /// Fog color toward the sun (linear RGB).
    pub sun_tint: Vec3,
}
