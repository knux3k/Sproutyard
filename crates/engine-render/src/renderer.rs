//! The wgpu renderer: a forward PBR pass for models, then a batched sprite pass.
//!
//! Frame structure (stereo-ready): bind group 0 holds per-view data (view-projection, eye),
//! group 1 per-frame lights, group 2 material textures. Per-object data (transform and
//! material factors) is a per-instance vertex buffer: every (model, part, material source)
//! is one instanced draw, however many entities use it. Views are values passed to
//! [`Renderer::render_views`], never renderer state: one call draws every view of a frame
//! (two eyes for stereo) from one set of per-frame buffers, each view picking its slot of
//! the view uniform buffer by dynamic offset.
//!
//! Files (decision 0405): every pass lives in its own file under `renderer/` with the same
//! two entry points, `prepare` (the frame's CPU work and uploads) and `draw` (records into a
//! render pass); a pass with nothing to prepare has only `draw`. The order of the passes is
//! the pass list at the end of this file: [`Renderer::record`] for the frame, `draw_world` and
//! `draw_overlay` for what goes into one view. The read-back of finished images is in
//! `gpu.rs` (`Offscreen::read_pixels`).

use crate::assets::{Image, MaterialData};
use crate::extract::{FrameData, View};
use engine_core::Diagnostic;
use glam::Vec3;
use std::collections::BTreeMap;
use std::path::PathBuf;

mod bodies;
mod body_parts;
pub(crate) mod crowd;
mod crowd_atlas;
pub(crate) mod game_shader;
pub(crate) mod multiview;
pub(crate) mod variants;
// Caches and what every pass shares.
mod ahead;
mod bundles;
mod debug_pass;
mod decals;
mod game_image;
mod game_mesh;
mod image_levels;
mod images;
mod light_grid;
mod light_lists;
mod lights;
mod meshes;
mod models;
mod pipelines;
mod reload;
pub(crate) mod shared;
mod staging;
mod steps;
// Passes, in the order the pass list runs them.
mod ambient_occlusion;
mod cloud_shell;
mod clouds;
mod depth_of_field;
mod opaque;
mod panels;
mod particles_pass;
mod post_chain;
mod precipitation;
mod prepass;
mod see_through;
mod shadows;
mod sky;
mod sky_dome;
mod sprite_light;
mod sprites;
mod stereo;
mod surfaces;
mod traced;
mod ui;
mod views;
mod warm;
mod window_views;

pub use images::{block_codec, create_texture_view, create_texture_view_mips};
pub(crate) use lights::lights_layout_entries;
pub(crate) use meshes::DrawCall;
pub(crate) use models::{
    GpuModel, GpuPart, INSTANCE_ATTRS, InstanceData, MESH_ATTRS, MESH_VERTEX_STRIDE, MeshVertex, color8,
    copy_value, decal_bit, instance_material, mip_kinds, part_look,
};
pub(crate) use pipelines::{LitPipelines, depth_fragment, depth_pipeline, depth_targets, lit_pipelines};
pub(crate) use shadows::shadow_depth_state;
pub(crate) use shared::write_growable;
pub(crate) use sprites::SpriteVertex;
pub use warm::WarmProgress;

/// Anisotropic filtering of model textures (decision 0280).
pub const MATERIAL_ANISOTROPY: u16 = 16;
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Point and spot lights the uniform path holds. With more, the lit shader reads clustered
/// light lists instead (decision 0380); there is no fixed limit on lights.
pub const MAX_LOCAL_LIGHTS: usize = 16;
/// Shadow maps for point and spot lights per frame (a point light takes six).
pub const MAX_LOCAL_SHADOW_LAYERS: usize = 24;
/// Most sun shadow cascades (decision 0090).
pub const MAX_CASCADES: usize = 4;
/// Default time a frame spends uploading models decoded in the background (decision 0412):
/// a fifth of a 90 Hz frame. A model larger than this still uploads, one per frame.
pub const UPLOAD_BUDGET: std::time::Duration = std::time::Duration::from_millis(2);

/// Default time a loading frame's [`Renderer::prepare_step`] starts new uploads and pipeline
/// builds for (decision 0919): over a third of a 90 Hz frame, leaving the rest for the card
/// and the runtime. One piece of work always goes, so a single pipeline longer than this still
/// gets built, one per frame.
pub const STEP_BUDGET: std::time::Duration = std::time::Duration::from_millis(4);

/// Default most bytes the model cache keeps on the GPU (decision 0553): past it, models no
/// frame drew for the longest are dropped (never one the current frame draws).
pub const MODEL_CACHE_CAP: u64 = 2 << 30;
/// Most views one [`Renderer::render_views`] call can draw (two for stereo; more for
/// split screen or mirrors).
pub const MAX_VIEWS: usize = 8;

pub mod codes {
    pub const ASSET: &str = "render.asset";
    pub const NO_CAMERA: &str = "render.no_camera";
    pub const NO_ADAPTER: &str = "render.no_adapter";
    pub const DEVICE: &str = "render.device";
    /// The GPU device was lost and no new one could be opened (decision 0613).
    pub const DEVICE_LOST: &str = "render.device_lost";
    pub const SURFACE: &str = "render.surface";
    /// A game shader failed to load or compile, or its material is wrong (decision 0181).
    pub const SHADER: &str = "render.shader";
    /// This GPU cannot draw what was asked, such as the wireframe debug view (decision 0420).
    pub const UNSUPPORTED: &str = "render.unsupported";
    /// A crowd bake has no image cards, so its far copies draw the far mesh (decision 0763).
    pub const CROWD_CARDS: &str = "render.crowd_cards";
}

/// What one frame cost in GPU work, counted on the CPU. Deterministic for a given frame,
/// so tests can hold it to a budget (decision 0023).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct RenderStats {
    /// Views drawn (render passes).
    pub views: u32,
    /// Draw calls over all views.
    pub draw_calls: u32,
    /// Mesh instances per view.
    pub instances: u32,
    /// Mesh triangles per view (sprites and UI not counted).
    pub triangles: u64,
    /// Mesh instances not drawn in views (decision 0080): outside every view, or hidden by
    /// `LevelOfDetail`. Those in a shadow volume are still drawn into shadow maps.
    /// `instances + culled` is every static mesh instance of the frame.
    pub culled: u32,
    /// Of `culled`, instances inside a view but hidden behind occluders (`OcclusionCulling`,
    /// decision 0418).
    pub occluded: u32,
    /// Static mesh instances drawn into shadow maps, summed over the maps (decision 0102).
    pub shadow_instances: u32,
    /// Point and spot lights drawn: every one with 16 or fewer, else those in at least one
    /// view's light lists (decision 0380).
    pub local_lights: u32,
    /// Lights or light list entries left out because a soft cap was reached (decision 0380).
    pub light_overflow: u32,
    /// Decals in at least one view's decal lists (REN-7, decision 0391).
    pub decals: u32,
    /// Decals or decal list entries left out by a cap (decision 0391).
    pub decal_overflow: u32,
    /// Steps of a `Sky` environment re-filter run while preparing this frame, at most 3
    /// (decision 0394).
    pub sky_steps: u32,
}

/// Color, resolve and depth views for one render.
pub struct Target<'a> {
    /// Multisampled color view when `sample_count > 1`, else the final view.
    pub color: &'a wgpu::TextureView,
    /// Final single-sample view when multisampling, else `None`.
    pub resolve: Option<&'a wgpu::TextureView>,
    pub depth: &'a wgpu::TextureView,
    pub width: u32,
    pub height: u32,
}

pub struct Renderer {
    pub color_format: wgpu::TextureFormat,
    pub sample_count: u32,
    /// Device, layouts, view and lights buffers: what every pass reads.
    shared: shared::Shared,
    base_dir: PathBuf,
    /// Game shaders and their materials (decision 0181); built when first used.
    game: Option<game_shader::GameShading>,
    /// Group 1 and the environment.
    lighting: lights::Lighting,
    /// The `Sky` background (REN-8); made when a scene first has one.
    sky_dome: sky_dome::SkyDome,
    /// The cloud layer from inside and above (REN-16).
    cloud_shell: cloud_shell::CloudShell,
    /// How far the cloud layer has drifted (REN-14); the sky pass draws the layer.
    cloud_drift: clouds::CloudDrift,
    /// Rain and snow (REN-14); made when a scene first has `Precipitation`.
    precipitation: precipitation::Precipitation,
    shadows: shadows::Shadows,
    /// Lit model and sky pipelines into the final and the HDR target.
    lit: LitPipelines,
    /// Ray-traced lighting (decision 0093), made when a scene first asks for it on a GPU with
    /// ray queries.
    rt: Option<crate::raytrace::RayTracer>,
    /// Clustered light lists (decision 0380), rebuilt each frame in place.
    light_lists: light_lists::LightLists,
    /// Decal lists (REN-7, decision 0391), rebuilt each frame in place.
    decal_lists: decals::DecalLists,
    /// Reflection probe pictures (decision 0092); a 1x1 stand-in while no scene has probes.
    probes: crate::probes::Probes,
    /// Drawing a probe's faces: linear light into the HDR target, no bloom, sprites or UI.
    capturing: bool,
    post: crate::post::Post,
    /// Post effects (REN-5); made on the first frame that has one.
    effects: Option<crate::effects::EffectsGpu>,
    /// Post anti-aliasing of 1x frames (REN-2); made on the first frame that asks.
    fxaa: Option<crate::fxaa::Fxaa>,
    /// Ambient occlusion on screen (REN-4): its images and pipelines, made on first use.
    occlusion: ambient_occlusion::Occlusion,
    /// Depth of field (REN-6): its pipelines and images, made on first use.
    dof: depth_of_field::DepthOfField,
    /// Copies of the scene that see-through surfaces read (REN-9); made when first used.
    see_through: see_through::SceneCopies,
    /// Render scale and foveation (decisions 0081, 0082).
    scale: crate::scale::Scale,
    /// Static mesh instances and the arrays reused to prepare them.
    instances: opaque::Instances,
    /// Model draws kept as bundles from frame to frame (decision 0417), and whether the device
    /// allows them (indirect draws that start past the first instance).
    bundles: std::cell::RefCell<bundles::Bundles>,
    bundles_on: bool,
    /// GPU time per pass for benchmarks (decision 0103); `None` unless turned on.
    pass_timer: Option<crate::pass_timer::PassTimer>,
    material_sampler: wgpu::Sampler,
    sprite_sampler: wgpu::Sampler,
    nearest_sampler: wgpu::Sampler,
    defaults: [wgpu::TextureView; 3], // white sRGB, white linear, flat normal
    models: models::ModelCache,
    /// Version of each uploaded game mesh (`mesh:<name>` assets, decision 0180)
    /// and whether its copy has the shape it hides others by (decision 0964).
    game_mesh_versions: BTreeMap<String, (u64, bool)>,
    /// What the last game mesh sync saw (decision 1000): unchanged, it is not repeated.
    game_mesh_seen: game_mesh::Seen,
    /// This frame's game images and their GPU copies (`game:<name>`, decision 0184).
    game_images: engine_core::image::ImageMap,
    live_images: BTreeMap<String, game_image::LiveImage>,
    /// Makes the smaller levels of game images that ask for them (REN-15); made on first use.
    image_levels: Option<image_levels::LevelMaker>,
    /// Background model decoding while streaming (decision 0068); `None` until first used.
    loader: Option<models::ModelLoader>,
    /// Models first needed after the first prepared frame decode in the background.
    streaming: bool,
    /// Upload time per frame for models decoded in the background (decision 0412).
    upload_budget: std::time::Duration,
    /// At least one frame was prepared (the first frame always loads everything at once).
    prepared_once: bool,
    /// A loading frame's step (decision 0919): set only inside [`Renderer::prepare_step`].
    step: Option<steps::StepClock>,
    /// The last step's uploads, until the GPU has passed them (decision 0919).
    step_fence: Option<steps::GpuFence>,
    /// The steps left no unit and wait once for the GPU to finish the last ones.
    step_settling: bool,
    /// Time a loading frame's [`Renderer::prepare_step`] starts new work for
    /// ([`STEP_BUDGET`] by default).
    step_budget: std::time::Duration,
    /// The loading worker that builds pipelines during steps (decision 0919), started on
    /// first use; `ahead_failed` once it could not start or ended.
    ahead: Option<ahead::Ahead>,
    ahead_failed: bool,
    /// Frames prepared so far, and the last one that drew each cached model (decision 0553).
    prepared_frames: u64,
    model_used: BTreeMap<String, u64>,
    /// Most bytes the model cache keeps ([`MODEL_CACHE_CAP`] by default).
    model_cap: u64,
    /// Textures for `Material` overrides (all defaults).
    plain_material: wgpu::BindGroup,
    sprite_textures: BTreeMap<String, Result<images::GpuTexture, String>>,
    /// The `engine_host::files::language_serial` the image files were read under: a new
    /// language reads them again for their own versions (decision 0683).
    language_serial: u64,
    /// Bind groups of `MaterialTextures` and `WorldTiling` (decision 0401).
    surfaces: surfaces::Surfaces,
    sprites: sprites::Sprites,
    ui: ui::ScreenUi,
    world_quads: crate::worldquads::WorldQuadPass,
    /// Particle emitters (decision 0282).
    particles: crate::particles::Particles,
    skinning: crate::skinning::Skinning,
    /// Crowds from baked poses (decision 0466); empty until a frame has one.
    crowds: crowd::Crowds,
    /// Frustum culling on (the default; decision 0080). Off only for comparisons.
    culling: bool,
    /// The last prepared frame asked for `LevelOfDetail`: uploads build reduced levels.
    lod_wanted: bool,
    /// The last prepared frame asked for `TextureCompression` (or a phone quality preset did)
    /// and the device has a block codec: `Some(normal maps too)` (decisions 0283, 0593).
    compress_wanted: Option<bool>,
    /// The block codec the device samples, best first (BC7, ASTC, ETC2; decision 0593).
    block_codec: Option<crate::assets::compress::Codec>,
    /// Generation of the last asset reload batch followed (decision 0540).
    reload_generation: Option<u64>,
    /// Pipeline variants made ahead of drawing, and the late-pipeline count (decision 0412).
    warm: warm::Warm,
    /// What each view of the last layout frame cost (decision 0413).
    view_costs: Vec<ViewCost>,
    /// The picture each camera image shows now (decision 0413), for model surfaces, and a
    /// count of changes, so surfaces that show one are bound again when it moves.
    live_views: BTreeMap<String, wgpu::TextureView>,
    live_serial: u64,
    /// The debug view drawn instead of the lit picture (decision 0420), and the pipelines of
    /// its own passes (overdraw, wireframe), made on first use.
    debug: Option<crate::DebugView>,
    debug_pass: debug_pass::DebugPass,
    /// The test-only pass that shows how a pass is added (decision 0405).
    #[cfg(test)]
    test_pass: test_pass::TestPass,
}

/// Textures of one model or image in the renderer's GPU cache (decision 0420), for
/// `observe_frame`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct TextureUse {
    /// Asset path of the model, or the image's name.
    pub name: String,
    pub textures: u32,
    /// Bytes on the GPU, all mip levels.
    pub bytes: u64,
}

/// What one view of a frame of several cameras cost (decision 0413), for `observe_stats`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct ViewCost {
    /// Scene id of its camera; 0 for the window view that places the others.
    pub camera: u64,
    pub width: u32,
    pub height: u32,
    /// Draw calls of its passes (shadow maps, shared by every view, are not counted).
    pub draw_calls: u32,
    /// Mesh instances it may draw: those inside some view of the frame (culling is shared by
    /// the views) that its render layers let it see.
    pub instances: u32,
}

/// Where a pass draws a view's world: the view group and its slot, the pipelines' target
/// ([`variants::FINAL`], [`variants::HDR`] or [`variants::STEREO`]), and the foveation mask.
struct At<'a> {
    group: &'a wgpu::BindGroup,
    offset: u32,
    target: usize,
    foveate: Option<&'a crate::scale::ScaleTargets>,
    /// Render layers the view's camera sees (decision 0414).
    layers: u32,
}

/// Everything the prepare steps made that the draw steps read, for one frame. Plain
/// borrows: of the frame, of the renderer's caches, and of arrays `record` keeps on its stack.
struct FramePlan<'a> {
    frame: &'a FrameData,
    meshes: meshes::MeshCalls<'a>,
    shadows: shadows::ShadowPlan,
    /// Lit pipelines and group 1: the ray tracing variant when it ran this frame.
    lit: &'a LitPipelines,
    skinned_lit: &'a variants::VariantPipelines,
    lights_group: &'a wgpu::BindGroup,
    /// Depth prepass pipelines (static, skinned) per target, in ray-traced frames.
    prepass: Option<&'a [[wgpu::RenderPipeline; 2]; 2]>,
    /// Each view's ambient occlusion is drawn before its world (REN-4).
    occlusion: bool,
    /// The environment is drawn as the background.
    env: bool,
    post: post_chain::PostPlan,
    /// The see-through draws and whether the world passes split for them (REN-9).
    see_through: see_through::Plan,
    sprites: sprites::SpriteBatches<'a>,
    /// `PixelArt` (decision 0443): sprites and UI images use their nearest-sampling groups.
    pixel_art: bool,
    /// Screen UI per view.
    ui: Vec<Vec<ui::UiBatch<'a>>>,
    /// The first `ui_views` views are screens; the rest are shots (decision 0286).
    ui_views: usize,
    traced: bool,
    /// Several cameras in one window (decision 0413): each view's layers and UI, and the
    /// window view that places the others. `None` for a frame of one camera.
    layout: Option<&'a crate::camera_views::ViewLayout>,
}

impl FramePlan<'_> {
    /// Render layers view `i` sees: every layer without a layout.
    fn layers(&self, i: usize) -> u32 {
        self.layout.map_or(u32::MAX, |l| l.layers_of(i))
    }
}

/// Depth state of model and sprite pipelines in the views.
pub(crate) fn depth_stencil(write: bool) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: DEPTH_FORMAT,
        depth_write_enabled: Some(write),
        depth_compare: Some(wgpu::CompareFunction::LessEqual),
        stencil: wgpu::StencilState::default(),
        bias: wgpu::DepthBiasState::default(),
    }
}

impl Renderer {
    /// `base_dir` is where relative asset paths (models, sprite images) are resolved; normally
    /// the scene file's directory.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        color_format: wgpu::TextureFormat,
        sample_count: u32,
        base_dir: PathBuf,
    ) -> Self {
        let shared = shared::Shared::new(device, queue, sample_count);
        let probes = crate::probes::Probes::new(device, 1);
        let multisample = wgpu::MultisampleState {
            count: sample_count,
            mask: !0,
            alpha_to_coverage_enabled: false,
        };
        let pbr_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pbr"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/pbr.wgsl").into()),
        });
        let shadows = shadows::Shadows::new(&shared, &pbr_shader);
        let occlusion = ambient_occlusion::Occlusion::new(&shared);
        let lighting = lights::Lighting::new(&shared, &shadows, &probes.view, occlusion.stand_in.clone());
        let layouts = [
            &shared.view_layout,
            &shared.lights_layout,
            &shared.material_layout,
        ];
        let lit = lit_pipelines(
            &shared.pipes,
            (&pbr_shader, include_str!("shaders/pbr.wgsl")),
            layouts,
            color_format,
            multisample,
        );
        let post = crate::post::Post::new(&shared.pipes, color_format, sample_count, depth_stencil(false));
        let scale = crate::scale::Scale::new(&shared.pipes, color_format, sample_count);
        let skinning = crate::skinning::Skinning::new(
            &shared.pipes,
            layouts,
            color_format,
            depth_stencil(true),
            multisample,
            size_of::<MeshVertex>() as u64,
        );
        let sprite_shader = sprites::SpriteShader::new(&shared, color_format);
        let sprites = sprites::Sprites::new(&sprite_shader, multisample);
        let ui = ui::ScreenUi::new(&shared, &sprite_shader, color_format, multisample);
        drop(sprite_shader);
        let world_quads = crate::worldquads::WorldQuadPass::new(
            &shared.pipes,
            &shared.view_layout,
            &shared.sprite_tex_layout,
            color_format,
            DEPTH_FORMAT,
            multisample,
        );
        let particles = crate::particles::Particles::new(
            &shared.pipes,
            &shared.view_layout,
            &shared.sprite_tex_layout,
            color_format,
            DEPTH_FORMAT,
            multisample,
        );

        let sampler = |label, filter, address| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                address_mode_u: address,
                address_mode_v: address,
                address_mode_w: address,
                mag_filter: filter,
                min_filter: filter,
                ..Default::default()
            })
        };
        // Model textures: trilinear through the mipmaps, 16x anisotropic where the GPU has it
        // (wgpu clamps to 1 elsewhere), so surfaces seen at a grazing angle stay sharp
        // without shimmering (decision 0280).
        let material_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("material"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: MATERIAL_ANISOTROPY,
            ..Default::default()
        });
        // Linear + clamp; atlas regions are inset by half a texel so neighbours never bleed in.
        let sprite_sampler = sampler("sprite", wgpu::FilterMode::Linear, wgpu::AddressMode::ClampToEdge);
        // Nearest for the bitmap font, so text stays crisp at whole-number scales.
        let nearest_sampler = sampler(
            "nearest",
            wgpu::FilterMode::Nearest,
            wgpu::AddressMode::ClampToEdge,
        );

        let defaults = [
            create_texture_view(device, queue, &Image::solid([255; 4], true)),
            create_texture_view(device, queue, &Image::solid([255; 4], false)),
            create_texture_view(device, queue, &Image::solid([128, 128, 255, 255], false)),
        ];
        let plain_material = models::material_textures(
            device,
            &shared.material_layout,
            &material_sampler,
            &defaults,
            &MaterialData::default(),
            &[],
        );
        Self {
            color_format,
            sample_count,
            base_dir,
            game: None,
            lighting,
            sky_dome: sky_dome::SkyDome::default(),
            cloud_shell: cloud_shell::CloudShell::default(),
            cloud_drift: clouds::CloudDrift::default(),
            precipitation: precipitation::Precipitation::default(),
            shadows,
            rt: None,
            probes,
            capturing: false,
            light_lists: light_lists::LightLists::default(),
            decal_lists: decals::DecalLists::default(),
            lit,
            post,
            effects: None,
            fxaa: None,
            occlusion,
            dof: depth_of_field::DepthOfField::new(),
            see_through: see_through::SceneCopies::default(),
            scale,
            instances: Default::default(),
            bundles: Default::default(),
            bundles_on: bundles_allowed(device),
            material_sampler,
            sprite_sampler,
            nearest_sampler,
            defaults,
            models: models::ModelCache::default(),
            game_mesh_versions: BTreeMap::new(),
            game_mesh_seen: game_mesh::Seen::default(),
            game_images: Default::default(),
            live_images: BTreeMap::new(),
            image_levels: None,
            loader: None,
            streaming: false,
            upload_budget: UPLOAD_BUDGET,
            prepared_once: false,
            step: None,
            step_fence: None,
            step_settling: false,
            step_budget: STEP_BUDGET,
            ahead: None,
            ahead_failed: false,
            prepared_frames: 0,
            model_used: BTreeMap::new(),
            model_cap: MODEL_CACHE_CAP,
            plain_material,
            sprite_textures: BTreeMap::new(),
            language_serial: engine_host::files::language_serial(),
            surfaces: surfaces::Surfaces::default(),
            sprites,
            ui,
            world_quads,
            particles,
            skinning,
            crowds: crowd::Crowds::default(),
            culling: true,
            lod_wanted: false,
            compress_wanted: None,
            block_codec: images::block_codec(device.features()),
            reload_generation: None,
            warm: Default::default(),
            view_costs: Vec::new(),
            live_views: BTreeMap::new(),
            live_serial: 0,
            debug: None,
            debug_pass: Default::default(),
            pass_timer: None,
            shared,
            #[cfg(test)]
            test_pass: Default::default(),
        }
    }

    /// Frustum culling (decision 0080) is on by default and never changes a pixel; turning
    /// it off draws every instance in every view, for before/after measurements.
    /// Times every main render pass on the GPU (decision 0103). Returns whether the device
    /// can (it needs `TIMESTAMP_QUERY`). For benchmarks: read with [`Self::pass_times`].
    pub fn set_pass_timing(&mut self, on: bool) -> bool {
        self.pass_timer = if on {
            crate::pass_timer::PassTimer::new(&self.shared.device, &self.shared.queue)
        } else {
            None
        };
        self.pass_timer.is_some()
    }

    /// Whether render passes are timed ([`Self::set_pass_timing`]).
    pub fn pass_timing(&self) -> bool {
        self.pass_timer.is_some()
    }

    /// GPU milliseconds per pass of the last rendered frame, in recording order; call after
    /// the GPU has finished it. Empty when timing is off.
    pub fn pass_times(&self) -> Result<Vec<(&'static str, f64)>, String> {
        self.pass_timer
            .as_ref()
            .map_or(Ok(Vec::new()), |t| t.read(&self.shared.device))
    }

    /// Draws `view` instead of the lit picture from the next frame on (decision 0420); `None`
    /// goes back to the lit picture. Strip the frame first ([`crate::DebugView::strip`]) so
    /// bloom, fog and post effects do not change the values. Refused for the wireframe view
    /// on a device that cannot draw triangles as lines.
    pub fn set_debug_view(&mut self, view: Option<crate::DebugView>) -> Result<(), String> {
        if view == Some(crate::DebugView::Wireframe)
            && !self
                .shared
                .device
                .features()
                .contains(wgpu::Features::POLYGON_MODE_LINE)
        {
            return Err("this GPU cannot draw triangles as lines (POLYGON_MODE_LINE)".into());
        }
        self.debug = view;
        Ok(())
    }

    /// The debug view set with [`Renderer::set_debug_view`].
    pub fn debug_view(&self) -> Option<crate::DebugView> {
        self.debug
    }

    pub fn set_culling(&mut self, on: bool) {
        self.culling = on;
    }

    /// Keeps shadow maps' model draws as bundles replayed from frame to frame (decision 0417),
    /// where the device allows it; off by default unless `SPROUTYARD_BUNDLES=1`. Returns
    /// whether they are on. Images are the same either way.
    pub fn set_draw_bundles(&mut self, on: bool) -> bool {
        self.bundles_on = on
            && self
                .shared
                .device
                .features()
                .contains(wgpu::Features::INDIRECT_FIRST_INSTANCE);
        self.bundles_on
    }

    /// Frees cached GPU models and textures that `frame` does not draw; returns how many
    /// were freed. The cache only grows while the same assets are drawn, so call this after
    /// switching scenes (decision 0032). Freed assets load again if a later frame needs them.
    pub fn trim(&mut self, frame: &FrameData) -> usize {
        let crowd_models: Vec<String> = self.crowd_models(frame).map(str::to_string).collect();
        self.trim_crowds(frame);
        let models: std::collections::BTreeSet<&str> = frame
            .meshes
            .iter()
            .map(|d| &*d.asset)
            .chain(frame.bulk.iter().map(|b| b.asset.as_str()))
            .chain(crowd_models.iter().map(String::as_str))
            .collect();
        let images: std::collections::BTreeSet<&str> = frame
            .sprites
            .iter()
            .map(|s| s.image.as_str())
            .chain(frame.ui.iter().map(|u| u.look.image()))
            .chain(crate::worldquads::WorldQuadPass::images(&frame.quads))
            .chain(frame.sprite_batches.iter().map(|b| b.image.as_str()))
            .chain(frame.sprites.iter().filter_map(|s| s.normal.as_deref()))
            .chain(crate::particles::Particles::images(&frame.particles))
            .collect();
        let before = self.cached_assets();
        self.models.retain(|k, _| models.contains(k.as_str()));
        self.sprite_textures.retain(|k, _| images.contains(k.as_str()));
        self.surfaces.clear();
        if let Some(g) = self.game.as_mut() {
            g.clear_materials();
        }
        before - self.cached_assets()
    }

    /// Bytes of models (vertex, index and texture data, all mip levels) and sprite and UI
    /// textures in the GPU cache (decision 0553): what `observe_stats` reports as asset memory.
    pub fn asset_bytes(&self) -> u64 {
        let images: u64 = self
            .sprite_textures
            .values()
            .filter_map(|t| t.as_ref().ok())
            .map(|t| u64::from(t.width) * u64::from(t.height) * 4)
            .sum();
        self.model_bytes() + images
    }

    /// Models and textures held in the GPU cache (including failed loads).
    pub fn cached_assets(&self) -> usize {
        self.models.len() + self.sprite_textures.len()
    }

    /// Loads (once) every asset the frame needs. Returns a diagnostic per asset that failed.
    pub fn prepare(&mut self, frame: &FrameData) -> Vec<Diagnostic> {
        // A pipeline the loading worker made goes in; a prepare outside a step waits for one
        // that is still out (decision 0919).
        self.take_ahead(self.step.is_none());
        self.receive_models();
        self.ui.fonts_ready(&frame.fonts_ready, &self.base_dir);
        for image in &frame.render_ready.images {
            // Loaded once; a failure shows where the image is first drawn.
            let _ = self.ensure_texture(image);
        }
        let mut errors = self.follow_reloads(frame);
        if frame.lod.is_some() && !self.lod_wanted {
            // Reduced levels are built at upload: upload loaded models again (once).
            self.finish_loading();
            self.models.clear();
        }
        self.lod_wanted = frame.lod.is_some();
        let compress = frame.texture_compression.filter(|_| self.block_codec.is_some());
        if compress != self.compress_wanted {
            // Textures are encoded at decode: load models again (once per change).
            self.finish_loading();
            self.models.clear();
            self.compress_wanted = compress;
        }
        self.sync_game_meshes(frame);
        self.sync_game_images(frame);
        // Stored game shaders compile together on warm-up's threads before drawn ones are
        // looked up (decision 0904).
        self.warm_game_sources(frame);
        let stream = self.streaming && self.prepared_once;
        // Draws of one model mostly come one after another and share one name (`MeshDraw::asset`
        // is one allocation per asset per frame): a repeat skips the lookups (decision 0416).
        let mut last: Option<(&str, bool)> = None;
        for draw in &frame.meshes {
            let failed = match last {
                Some((name, failed)) if std::ptr::eq(name, &*draw.asset) => failed,
                _ => {
                    self.ensure_model(&draw.asset, stream);
                    let failed = matches!(self.models.get(&*draw.asset), Some(Err(_)));
                    last = Some((&*draw.asset, failed));
                    failed
                }
            };
            if failed && let Some(Err(msg)) = self.models.get(&*draw.asset) {
                errors.push(
                    Diagnostic::error(codes::ASSET, msg.clone())
                        .entity(draw.entity)
                        .component("Model")
                        .fix(
                            "check the path (relative to the scene file), use primitive:cube|sphere|plane, or store the mesh:<name> in GameMeshes",
                        ),
                );
            }
        }
        // After the models: a model drawn through a material map carries game shaders of its
        // own (decision 0795), known once it has loaded, so a single frame draws them too.
        for (shader, msg) in self.sync_game_shaders(frame) {
            errors.push(
                Diagnostic::error(codes::SHADER, format!("{shader}: {msg}"))
                    .component("ShaderMaterial")
                    .fix("see docs/ai/SHADERS.md for the surface/vertex contract; the model draws with the standard shader until this is fixed"),
            );
        }
        errors.extend(self.sync_surfaces(frame));
        errors.extend(self.ensure_crowds(frame, stream));
        for bulk in &frame.bulk {
            self.ensure_model(&bulk.asset, stream);
            if let Some(Err(msg)) = self.models.get(&bulk.asset) {
                errors.push(
                    Diagnostic::error(codes::ASSET, msg.clone()).fix(
                        "check the model path a module draws in bulk, or use primitive:cube|sphere|plane",
                    ),
                );
            }
        }
        for sprite in &frame.sprites {
            if let Some(msg) = self.ensure_texture(&sprite.image) {
                errors.push(
                    Diagnostic::error(codes::ASSET, msg.clone())
                        .entity(sprite.entity)
                        .component("Sprite")
                        .fix("check the PNG path (relative to the scene file) or use a builtin: image"),
                );
            }
        }
        // Normal maps of lit sprites (TWO-3, decision 0444).
        for sprite in &frame.sprites {
            let Some(normal) = sprite.normal.as_deref() else {
                continue;
            };
            if let Some(msg) = self.ensure_texture(normal) {
                errors.push(
                    Diagnostic::error(codes::ASSET, msg.clone())
                        .entity(sprite.entity)
                        .component("SpriteNormal")
                        .fix("check the normal map's PNG path (relative to the scene file)"),
                );
            }
        }
        for ui in &frame.ui {
            if let Some(msg) = self.ensure_texture(ui.look.image()) {
                errors.push(
                    Diagnostic::error(codes::ASSET, msg.clone())
                        .entity(ui.entity)
                        .component("UiImage")
                        .fix("check the PNG path (relative to the scene file) or use a builtin: image"),
                );
            }
        }
        for p in &frame.particles {
            if let Some(msg) = self.ensure_texture(&p.emitter.image) {
                errors.push(
                    Diagnostic::error(codes::ASSET, msg.clone())
                        .entity(p.entity)
                        .component("ParticleEmitter")
                        .fix("check the PNG path (relative to the scene file) or use builtin:circle"),
                );
            }
        }
        for b in &frame.sprite_batches {
            if let Some(msg) = self.ensure_texture(&b.image) {
                errors.push(Diagnostic::error(codes::ASSET, msg.clone()).entity(b.order).fix(
                    "a module draws sprite batches (a TileMap's tileset) with an image that is missing",
                ));
            }
        }
        for q in &frame.quads {
            if let Some(msg) = self.ensure_texture(&q.image) {
                errors.push(
                    Diagnostic::error(codes::ASSET, msg.clone()).fix(
                        "a module draws world-space quads with an image that is missing or was replaced",
                    ),
                );
            }
        }
        if frame.environment.is_none() && self.lighting.environment.is_some() {
            // Not used any more: give the texture back.
            self.lighting.environment = None;
            self.rebuild_lights_group();
        }
        if let Some(env) = &frame.environment
            && let Err(msg) = self.ensure_environment(env, frame.sky_dome.as_ref())
        {
            errors.push(
                Diagnostic::error(codes::ASSET, msg)
                    .component("Environment")
                    .fix("give an equirectangular PNG, .hdr or .exr image (2:1) relative to the scene file, or \"\" for a sky from SkyLight colors"),
            );
        }
        if let Some(msg) = sky_dome::prepare(self, frame) {
            errors.push(
                Diagnostic::error(codes::SHADER, msg)
                    .component("Sky")
                    .fix("see docs/ai/SHADERS.md, \"Game skies\"; nothing is drawn behind the scene until this is fixed"),
            );
        }
        self.prepare_light_grid(frame);
        if let Err(msg) = self.update_probes(frame) {
            errors.push(Diagnostic::error(codes::DEVICE, msg).component("ReflectionProbe"));
        }
        errors.extend(post_chain::sync_effects(self, frame));
        let (grew, decal_errors) = self
            .lighting
            .decal_images
            .sync(&self.shared, frame, &self.base_dir);
        if grew {
            self.rebuild_lights_group();
        }
        errors.extend(decal_errors);
        self.prepared_frames += 1;
        self.mark_used(frame);
        self.keep_under_cap();
        self.warm_pipelines(frame);
        self.prepared_once = true;
        errors
    }

    /// Records one view of the frame into `encoder`. Call [`Renderer::prepare`] first.
    /// Uploads with `queue.write_buffer`, so submit before rendering the next frame.
    pub fn render(
        &mut self,
        frame: &FrameData,
        view: &View,
        target: &Target,
        encoder: &mut wgpu::CommandEncoder,
    ) -> RenderStats {
        self.render_views(frame, &[(*view, target)], encoder)
    }

    /// Records every view of the frame (two for stereo) into `encoder`, one render pass per
    /// view. Per-frame work (instance data, sprite and UI geometry, lights) is done once and
    /// shared by all views; only the view uniforms differ. Call [`Renderer::prepare`] first,
    /// and submit before rendering the next frame. At most [`MAX_VIEWS`] views.
    pub fn render_views(
        &mut self,
        frame: &FrameData,
        views: &[(View, &Target)],
        encoder: &mut wgpu::CommandEncoder,
    ) -> RenderStats {
        self.record(frame, views, (views.len(), None), None, encoder)
    }

    /// [`Renderer::render_views`] where only the first `ui_views` views are screens: the
    /// views after them (camera shots, decision 0286) get no screen UI, render scale or
    /// foveation, and draw the world at their full size.
    pub fn render_views_ui(
        &mut self,
        frame: &FrameData,
        views: &[(View, &Target)],
        ui_views: usize,
        encoder: &mut wgpu::CommandEncoder,
    ) -> RenderStats {
        self.record(frame, views, (ui_views.min(views.len()), None), None, encoder)
    }

    /// [`Renderer::render_views_ui`] for several cameras in one window (decisions 0413 and
    /// 0414): `layout` gives each view's render layers and screen UI, and names the window
    /// view, which draws no world but places the other views' images
    /// ([`crate::camera_views::CameraViews`] makes both). Per-view costs are in
    /// [`Renderer::view_costs`] afterwards.
    pub fn render_layout(
        &mut self,
        frame: &FrameData,
        views: &[(View, &Target)],
        ui_views: usize,
        layout: &crate::camera_views::ViewLayout,
        encoder: &mut wgpu::CommandEncoder,
    ) -> RenderStats {
        self.record(
            frame,
            views,
            (ui_views.min(views.len()), Some(layout)),
            None,
            encoder,
        )
    }

    /// What each view of the last frame drawn with [`Renderer::render_layout`] cost (decision
    /// 0413); empty after a frame of one camera.
    pub fn view_costs(&self) -> &[ViewCost] {
        &self.view_costs
    }

    /// True when this device can draw both eyes in one pass (decision 0285).
    pub fn single_pass_stereo(&self) -> bool {
        self.shared.multiview
    }

    /// Records two eyes (decision 0285). `both` has two-layer array views (layer 0 the first
    /// eye) and `eyes` single-layer views of the same layers. When the device has multiview
    /// and the frame uses only models (game shaders included, decision 0710), the sky and
    /// particles (no bloom, render scale, foveation, ray tracing, sprites, screen UI or world
    /// panels), both eyes
    /// are drawn by one render pass: every draw is recorded once. Otherwise each eye gets its
    /// own pass, as [`Renderer::render_views`] does. `RenderStats::views` is 1 for one pass.
    pub fn render_stereo(
        &mut self,
        frame: &FrameData,
        views: [View; 2],
        both: &Target,
        eyes: [&Target; 2],
        encoder: &mut wgpu::CommandEncoder,
    ) -> RenderStats {
        let pairs = [(views[0], eyes[0]), (views[1], eyes[1])];
        self.record(frame, &pairs, (2, None), Some(both), encoder)
    }

    /// The pass list (decision 0405), frame part: every prepare step in order, then the
    /// draws. A new pass adds its `prepare` here and its `draw` to `draw_world` or
    /// `draw_overlay`.
    fn record(
        &mut self,
        frame: &FrameData,
        views: &[(View, &Target)],
        (ui_views, layout): (usize, Option<&crate::camera_views::ViewLayout>),
        both: Option<&Target>,
        encoder: &mut wgpu::CommandEncoder,
    ) -> RenderStats {
        assert!(views.len() <= MAX_VIEWS, "at most {MAX_VIEWS} views per frame");
        let window = layout.and_then(|l| l.window);
        let mut stats = RenderStats {
            views: views.len() as u32,
            ..Default::default()
        };

        self.bundles.get_mut().next_frame();
        let rt_cfg = traced::prepare(self, frame);
        let traced = rt_cfg.is_some();
        let mut lu = lights::prepare(frame);
        lights::under_water(frame, views, &mut lu);
        clouds::prepare(&mut self.cloud_drift, frame, &mut lu, &self.shared);
        let capturing = self.capturing;
        precipitation::prepare(self, frame, views, capturing, &mut lu);
        lu.count[2] |= self.debug.map_or(0, |d| d.code() << lights::DEBUG_SHIFT);
        let rt_shadows = rt_cfg.is_some_and(|r| r.shadows);
        let (mut shadow_plan, mut replaced) =
            shadows::prepare(&mut self.shadows, &self.shared, frame, views, rt_shadows, &mut lu);
        // What may stand over the rain is kept for the roof map like a lamp's casters.
        shadow_plan.lamps.extend(precipitation::roof_sphere(frame, views));
        let images = &self.lighting.decal_images;
        self.decal_lists.collect(&frame.decals, |name| images.layer(name));
        replaced |= light_lists::prepare(
            (&mut self.light_lists, &mut self.lighting.lists),
            &self.shared,
            (frame, &self.decal_lists.spheres),
            views,
            (&self.shadows.local_info, &self.shadows.local_fade),
            &mut lu,
            &mut stats,
        );
        replaced |= decals::prepare(
            (
                &mut self.decal_lists,
                &self.light_lists,
                &mut self.lighting.decals,
            ),
            &self.shared,
            views,
            &mut lu,
            &mut stats,
        );
        if replaced {
            self.rebuild_lights_group();
        }
        views::prepare(
            &self.shared,
            frame,
            views,
            both.is_some(),
            &self.light_lists.grids,
        );
        // A `Sky` is the background in place of the environment picture (decision 0393).
        let env = lights::finish(self, frame, rt_cfg, &mut lu) && frame.sky_dome.is_none();
        stats.sky_steps = self.lighting.steps;
        let post = post_chain::prepare(self, frame, (views, ui_views, window), &mut lu);
        let occlusion = ambient_occlusion::prepare(self, frame, (views, ui_views, window), &post, &mut lu);
        cloud_shell::prepare(self, frame, (views, ui_views, window), &post);
        lights::write(&self.shared, &lu);
        // After every rebuild of the lights group above (REN-15).
        self.ensure_cut_lights_group();
        // From here the draw calls borrow the model cache: the steps get the fields they use.
        let models = (
            &self.models,
            &self.plain_material,
            self.game.as_ref(),
            &self.surfaces,
        );
        let debug_lod = self.debug == Some(crate::DebugView::LevelOfDetail);
        let settings = (self.culling, self.lod_wanted, traced, debug_lod);
        // Render layers each view sees (decision 0414): occluders count only where drawn.
        let view_layers: Vec<u32> = (0..views.len())
            .map(|i| layout.map_or(u32::MAX, |l| l.layers_of(i)))
            .collect();
        let mut meshes = opaque::prepare(
            &mut self.instances,
            models,
            frame,
            (views, &view_layers),
            &shadow_plan,
            settings,
            &mut stats,
        );
        let eye = views.first().map_or(Vec3::ZERO, |(v, _)| v.eye);
        let see_through = see_through::prepare(
            &mut meshes,
            &self.instances,
            eye,
            (
                &mut self.see_through,
                &self.shared,
                &self.skinning.layout,
                (self.particles.depth_layout(), self.particles.eyes_depth_layout()),
                self.game.as_ref(),
            ),
            (self.color_format, self.sample_count),
            frame,
            ((views, ui_views, window), &post),
        );
        let models = (&self.models, &self.plain_material);
        let skinned = meshes::prepare_skinned(&mut self.skinning, &self.shared, frame, models, &mut stats);
        let skinned_game =
            meshes::skinned_game(&self.skinning, self.game.as_ref(), &self.shared, &skinned.calls);
        crowd::prepare(&mut self.crowds, &self.shared, &self.models, frame, &mut stats);
        // Shape this frame's body copies before anything draws them (decision 0831).
        self.crowds
            .shape(&self.shared, self.pass_timer.as_ref(), encoder);
        let sprites = sprites::prepare(
            &mut self.sprites,
            &self.shared,
            &self.sprite_textures,
            frame,
            views,
        );
        let textures = (&self.sprite_textures, self.base_dir.as_path());
        let ui = ui::prepare(
            &mut self.ui,
            &self.shared,
            textures,
            frame,
            (views, ui_views, layout),
        );
        self.world_quads
            .upload(&self.shared.device, &self.shared.queue, &frame.quads);
        particles_pass::prepare(&mut self.particles, &self.shared, frame, &post, &lu);
        let mut upload = opaque::upload(&mut self.instances, &self.shared, traced, encoder);
        if let (true, Some(rt)) = (traced, self.rt.as_mut()) {
            let state = (&self.shared, &self.shadows, &self.lighting);
            let calls = (meshes.calls.as_slice(), &self.plain_material);
            traced::trace(rt, state, (&self.probes, &self.instances), calls, encoder);
        }

        // Lit pipelines and lights group: the ray tracing variant when it ran this frame.
        let r: &Renderer = self;
        let placed = r.instances.placed();
        // The instance data is filled on the thread pool while this thread records the passes
        // (decision 0416): the passes need only where the instances go, not their bytes.
        let (costs, one_pass) = rayon::in_place_scope(|s| {
            for (k, part) in upload
                .as_mut()
                .map(|u| std::mem::take(&mut u.parts))
                .unwrap_or_default()
                .into_iter()
                .enumerate()
            {
                let placed = &placed;
                s.spawn(move |_| opaque::fill(part, k, placed));
            }
            let (lit, skinned_lit, lights_group, prepass) =
                match r.rt.as_ref().and_then(|t| Some((t, t.group.as_ref()?))) {
                    Some((t, group)) => (&t.lit, &t.skinned, group, Some(&t.prepass)),
                    None => (&r.lit, &r.skinning.lit, &r.lighting.group, None),
                };
            let plan = FramePlan {
                frame,
                meshes: meshes::MeshCalls {
                    calls: &meshes.calls,
                    first_blended: meshes.first_blended,
                    instances: r.instances.buffer.as_ref(),
                    skinned: &skinned.calls,
                    deform_groups: &skinned.deform_groups,
                    skinned_game: &skinned_game,
                    skinned_instances: r.skinning.instances.as_ref(),
                    empty_group: r.game.as_ref().map(|g| &g.empty_group),
                    game_lights: Some(&r.lighting.group),
                    masked_empty: &r.shadows.masked.1,
                    cut_lights: r.lighting.cut_group.as_ref(),
                    coverage: frame.anti_aliasing.cutouts && r.sample_count > 1,
                    scene_groups: &[],
                },
                shadows: shadow_plan,
                lit,
                skinned_lit,
                lights_group,
                prepass,
                occlusion,
                env,
                post,
                see_through,
                sprites,
                pixel_art: frame.pixel_art,
                ui,
                ui_views,
                traced,
                layout,
            };
            shadows::draw(r, &plan, encoder, &mut stats);
            precipitation::draw_roof(r, &plan, encoder, &mut stats);
            let one_pass = stereo::draw(r, &plan, encoder, (views, both), &mut stats);
            let views = if one_pass { &views[..0] } else { views };
            let mut costs = Vec::new();
            for (i, (view, output)) in views.iter().enumerate() {
                let before = stats.draw_calls;
                if window == Some(i) {
                    window_views::draw(r, &plan, encoder, i, output, &mut stats);
                } else {
                    post_chain::draw_view(r, &plan, encoder, i, (view, output), &mut stats);
                }
                if let Some(l) = layout {
                    costs.push(ViewCost {
                        camera: l.camera_of(i),
                        width: output.width,
                        height: output.height,
                        draw_calls: stats.draw_calls - before,
                        instances: if window == Some(i) {
                            0
                        } else {
                            plan.meshes.seen_by(plan.layers(i))
                        },
                    });
                }
            }
            drop(plan);
            (costs, one_pass)
        });
        drop(placed);
        if let Some(u) = upload {
            u.finish();
        }
        self.view_costs = costs;
        drop(skinned_game);
        drop(skinned);
        drop(meshes);
        if traced {
            crate::raytrace::RayTracer::built(&mut self.models);
        }
        if one_pass {
            // Later frames' warm-up makes every wanted variant for both eyes too.
            self.warm.use_target(variants::STEREO);
        }
        if let Some(t) = &self.pass_timer {
            t.resolve(encoder);
        }
        self.end_first_frame();
        stats
    }
}

/// Model draws are kept as bundles of indirect draws (decision 0417) only when
/// `SPROUTYARD_BUNDLES=1` asks for it (they await a hardware measurement) and the device draws
/// indirect instances from a first instance past zero.
fn bundles_allowed(device: &wgpu::Device) -> bool {
    device
        .features()
        .contains(wgpu::Features::INDIRECT_FIRST_INSTANCE)
        && std::env::var("SPROUTYARD_BUNDLES").is_ok_and(|v| v == "1")
}

/// The pass list, view inputs: images a view's world reads, recorded before its world pass
/// (world slot `offset`, render layers `layers`).
fn draw_view_inputs(
    r: &Renderer,
    plan: &FramePlan,
    encoder: &mut wgpu::CommandEncoder,
    (offset, layers): (u32, u32),
    stats: &mut RenderStats,
) {
    ambient_occlusion::draw(r, plan, encoder, (offset, layers), stats);
    cloud_shell::draw_half(r, encoder, offset, stats);
}

/// The pass list, scene light part: what turns a view's world light into the HDR image that
/// bloom, auto exposure and the effects read, recorded after the world pass (world slot and
/// image size `at`; the depth a post shader drew with, if one ran, and the HDR image `io`).
fn draw_scene_light(
    r: &Renderer,
    encoder: &mut wgpu::CommandEncoder,
    at: (u32, (u32, u32)),
    io: (Option<&wgpu::TextureView>, &wgpu::TextureView),
    stats: &mut RenderStats,
) {
    depth_of_field::draw(r, encoder, at, io, stats);
}

/// The pass list, view part: what a view's world target gets, in order (the HDR target with
/// bloom, else the final target; both eyes at once in single-pass stereo).
fn draw_world(r: &Renderer, plan: &FramePlan, pass: &mut wgpu::RenderPass, at: &At, stats: &mut RenderStats) {
    post_chain::draw_mask(r, plan, pass, at, stats);
    prepass::draw(r, plan, pass, at, stats);
    opaque::draw(r, plan, pass, at, stats);
    crowd::draw(r, plan, pass, at, stats);
    sky::draw(r, plan, pass, at, stats);
    sky_dome::draw(r, plan, pass, at, stats);
    cloud_shell::draw(r, plan, pass, at, stats);
}

/// The pass list, see-through part of a world pass that is not split (decision 0395): what a
/// view's world target gets after the opaque phase.
fn draw_world_see_through(
    r: &Renderer,
    plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &At,
    stats: &mut RenderStats,
) {
    see_through::draw(r, plan, pass, at, stats);
    draw_world_after_see_through(r, plan, pass, at, None, stats);
}

/// The pass list, after the see-through models (in the second half of a split world pass,
/// `see_through::world_pass` draws those first, and hands over the depth copy that soft
/// particles read).
fn draw_world_after_see_through(
    r: &Renderer,
    plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &At,
    soft: Option<&wgpu::BindGroup>,
    stats: &mut RenderStats,
) {
    particles_pass::draw(r, plan, pass, at, soft, stats);
    precipitation::draw(r, plan, pass, at, stats);
    debug_pass::draw(r, plan, pass, at, stats);
    #[cfg(test)]
    test_pass::draw(r, plan, pass, at, stats);
}

/// The pass list, overlay part: what the final target gets over the world. Screen UI comes
/// last, from the post chain, since it may go to the output pass of render scale.
fn draw_overlay(
    r: &Renderer,
    plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &At,
    stats: &mut RenderStats,
) {
    sprites::draw(r, plan, pass, at, stats);
    panels::draw(r, plan, pass, at, stats);
}

// Last in the file: tools that read sources stop at the first test module.
#[cfg(test)]
mod test_pass;
