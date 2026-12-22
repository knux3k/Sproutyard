//! The lights uniform and group 1 (decision 0405): directional and local lights, sky, fog,
//! exposure, the environment texture (decision 0066), and the bind group that holds them with
//! the shadow maps and probe pictures.
//!
//! `prepare` starts the frame's [`LightsUniform`] on the stack, `shadows::prepare` and
//! `finish` add to it, and `write` copies it to the uniform buffer once per frame.

use super::shared::{Shared, buffer_resource, sampler_entry, storage_entry, texture_entry, uniform_entry};
use super::{MAX_CASCADES, MAX_LOCAL_LIGHTS, MAX_LOCAL_SHADOW_LAYERS, Renderer, Target, View};
use crate::assets;
use crate::extract::FrameData;
use bytemuck::{Pod, Zeroable};
use glam::Vec3;

pub(super) const MAX_LIGHTS: usize = 4;
/// Flags in `LightsUniform::count[2]` (match `pbr.wgsl`).
pub(super) const FLAG_SHADOWS: u32 = 1;
const FLAG_TONEMAP: u32 = 2;
pub(super) const FLAG_FOG: u32 = 4;
const FLAG_SKY: u32 = 8;
pub(super) const FLAG_HDR: u32 = 16;
const FLAG_ENV: u32 = 32;
/// Ray-traced shadows and reflections (decision 0093).
const FLAG_RT_SHADOWS: u32 = 64;
const FLAG_RT_REFLECT: u32 = 128;
/// Reflection probes (decision 0092).
const FLAG_PROBES: u32 = 256;
/// Point and spot lights come from the clustered lists (decision 0380), not the arrays.
pub(super) const FLAG_CLUSTERS: u32 = 512;
/// Fog thins with height and warms toward the sun (decision 0397); set only with `FLAG_FOG`.
pub(super) const FLAG_FOG_HEIGHT: u32 = 1024;
/// Roughness raised from the normal's change across a pixel (REN-2, decision 0384); the
/// strength is `env[2]`.
const FLAG_SPECULAR_AA: u32 = 2048;
/// Ambient occlusion on screen (REN-4, decision 0386): the lit shader reads `ao_screen`.
pub(super) const FLAG_AO: u32 = 4096;
/// Decals (REN-7, decision 0391): the lit shader walks its cell's decal list.
pub(super) const FLAG_DECALS: u32 = 8192;
/// A cloud layer (REN-14, decision 0408): the sun's light is shaded by it, and the sky pass
/// draws it; `cloud`, `cloud_grid` and `cloud_cover` hold it.
pub(super) const FLAG_CLOUDS: u32 = 16384;
/// A baked light probe grid (REN-11, decision 0398): `grid_min` and `grid_size` place it and
/// binding 19 holds it.
const FLAG_LIGHT_GRID: u32 = 32768;
/// Bits from here hold the debug view's code (decision 0420; `DEBUG_SHIFT` in `pbr.wgsl`).
pub(super) const DEBUG_SHIFT: u32 = 16;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct LightsUniform {
    pub direction: [[f32; 4]; MAX_LIGHTS],
    pub radiance: [[f32; 4]; MAX_LIGHTS],
    pub ambient: [f32; 4],
    /// Directional lights, local lights, flags, sun shadow cascades.
    pub count: [u32; 4],
    pub ground: [f32; 4],
    pub fog: [f32; 4],
    /// Exposure, shadow texel size (uv), softness (texels), normal offset (m).
    pub post: [f32; 4],
    pub shadow_view_proj: [[f32; 4]; 4],
    pub local_pos: [[f32; 4]; MAX_LOCAL_LIGHTS],
    pub local_rad: [[f32; 4]; MAX_LOCAL_LIGHTS],
    pub local_dir: [[f32; 4]; MAX_LOCAL_LIGHTS],
    /// First shadow layer (< 0: none), normal offset per meter, texel size (uv), softness.
    pub local_shadow: [[f32; 4]; MAX_LOCAL_LIGHTS],
    pub shadow_mats: [[[f32; 4]; 4]; MAX_LOCAL_SHADOW_LAYERS],
    /// Environment intensity, last mip level.
    pub env: [f32; 4],
    pub sh: [[f32; 4]; 9],
    /// Cascades 1 to 3 of the sun's shadow (cascade 0 is `shadow_view_proj`).
    pub cascade_mats: [[[f32; 4]; 4]; MAX_CASCADES - 1],
    /// Normal offset (m) per cascade.
    pub cascade_offsets: [f32; 4],
    /// Ray tracing: reflection roughness limit, tangent of the sun disc's radius.
    pub rt: [f32; 4],
    /// Reflection probes: center (w = 1 when captured) and box half size.
    pub probe_pos: [[f32; 4]; crate::extract::MAX_PROBES],
    pub probe_ext: [[f32; 4]; crate::extract::MAX_PROBES],
    /// Shadow strength of the 16 uniform-path lights, four per vector (decision 0381).
    pub local_fade: [[f32; 4]; MAX_LOCAL_LIGHTS / 4],
    /// Clustered path (decision 0380): lights in the light buffer.
    pub clusters: [u32; 4],
    /// Height fog (decision 0397): base height (m), falloff per meter.
    pub fog_height: [f32; 4],
    /// Fog color toward the sun (rgb), mapped like `fog` under bloom.
    pub fog_sun: [f32; 4],
    /// Cloud layer (REN-14): base height, thickness (m), noise offset along X and Z (m).
    pub cloud: [f32; 4],
    /// Cover square: corner X and Z (view frame), cell side (m), cells per side.
    pub cloud_grid: [f32; 4],
    /// Cover per cell, four to a vector, rows along +X.
    pub cloud_cover: [[f32; 4]; crate::clouds::CLOUD_CELLS * crate::clouds::CLOUD_CELLS / 4],
    /// Weather looks (REN-14): x = how wet surfaces look (0 to 1).
    pub weather: [f32; 4],
    /// Far cover grid (REN-16): corner X and Z (view frame, flat ground), cell side (m),
    /// columns (0: no grid).
    pub cloud_far: [f32; 4],
    /// Round world under the layer (REN-16): centre (view frame), radius (0: flat ground).
    pub cloud_planet: [f32; 4],
    /// A second round world (REN-20): centre (view frame), radius (0: none).
    pub cloud_planet2: [f32; 4],
    /// Rows of the far grid, octaves of its noise ([`super::clouds::FAR_OCTAVES`]), rows of
    /// a second round world's part (REN-20), then unused. The far cells themselves are in their own storage
    /// buffer (`Shared::cloud_far_buffer`, binding 18): 9 KB more in this uniform made every
    /// shader that declares it slower to build on DX12 (decision 0598, Later).
    pub cloud_far_size: [f32; 4],
    /// Light probe grid (REN-11): lowest probe (view frame), metres between probes.
    pub grid_min: [f32; 4],
    /// Probes along x, y and z, then unused.
    pub grid_size: [f32; 4],
}

/// The environment texture (prefiltered mips) and its irradiance.
pub(super) struct GpuEnvironment {
    source: crate::environment::Source,
    view: wgpu::TextureView,
    sh: [[f32; 4]; 9],
}

/// Group 1 and the environment it binds.
pub(super) struct Lighting {
    pub group: wgpu::BindGroup,
    /// Environment (decision 0066), built in `prepare`; `None` while no scene asks.
    pub environment: Option<GpuEnvironment>,
    /// The last source that could not be read, and why, so a broken image is not read and
    /// decoded again every frame of a running game. Only another source or a reload tries again.
    pub environment_failed: Option<(crate::environment::Source, String)>,
    /// Stand-in environment texture (1x1 black).
    pub no_environment: wgpu::TextureView,
    pub env_sampler: wgpu::Sampler,
    /// The clustered light lists' storage buffers (decision 0380).
    pub lists: super::light_lists::LightBuffers,
    /// A `Sky` environment being re-filtered a few steps a frame (decision 0394).
    pub rebuild: Option<crate::environment::Rebuild>,
    /// Re-filter steps the last prepared frame ran (at most `STEPS_PER_FRAME`).
    pub steps: u32,
    /// What binding 13 holds: the screen's ambient occlusion image (REN-4), or the 1x1
    /// stand-in of `ambient_occlusion::Occlusion` while it is off. A handle (wgpu counts
    /// references), so the pass that owns the image can resize it and the group follows.
    pub occlusion_view: wgpu::TextureView,
    /// Decal lists and their sampler (REN-7), bindings 14, 15 and 17.
    pub decals: super::decals::DecalGpu,
    /// The decal image array (REN-7), binding 16.
    pub decal_images: super::decals::DecalImages,
    /// Group 1 of game shaders' cut shadows (REN-15, decision 0596): this group with 1x1
    /// stand-ins for the shadow maps, which the pass draws into and so cannot read. Made when
    /// a frame first needs it, dropped with every rebuild of `group`.
    pub cut_group: Option<wgpu::BindGroup>,
    /// The baked light probe grid (REN-11), binding 19.
    pub light_grid: super::light_grid::GridGpu,
}

impl Lighting {
    pub fn new(
        shared: &Shared,
        shadows: &super::shadows::Shadows,
        probes: &wgpu::TextureView,
        occlusion_view: wgpu::TextureView,
    ) -> Self {
        let env_sampler = shared.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("environment"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let no_environment = env_texture(
            &shared.device,
            &shared.queue,
            &[crate::environment::EnvImage {
                w: 1,
                h: 1,
                px: vec![Vec3::ZERO],
            }],
        );
        let lists = super::light_lists::LightBuffers::new(&shared.device);
        let decals = super::decals::DecalGpu::new(&shared.device);
        let decal_images = super::decals::DecalImages::new(&shared.device);
        let light_grid = super::light_grid::GridGpu::new(&shared.device, &shared.queue);
        let group = lights_bind_group(
            shared,
            [
                &shadows.sun.array,
                &shadows.local.array,
                &no_environment,
                probes,
                &occlusion_view,
                &light_grid.view,
            ],
            [&shadows.sampler, &env_sampler],
            (&lists, &decals, &decal_images.view),
        );
        Self {
            group,
            cut_group: None,
            light_grid,
            environment: None,
            environment_failed: None,
            no_environment,
            env_sampler,
            lists,
            rebuild: None,
            steps: 0,
            occlusion_view,
            decals,
            decal_images,
        }
    }

    /// The environment texture, or the black stand-in.
    pub fn environment_view(&self) -> &wgpu::TextureView {
        self.environment
            .as_ref()
            .map_or(&self.no_environment, |g| &g.view)
    }
}

/// The frame's lights that need nothing from other passes: directional and local lights,
/// sky, exposure and fog.
pub(super) fn prepare(frame: &FrameData) -> LightsUniform {
    let mut lu = LightsUniform::zeroed();
    for (i, l) in frame.lights.iter().take(MAX_LIGHTS).enumerate() {
        lu.direction[i] = l.direction.extend(0.0).to_array();
        lu.radiance[i] = l.radiance.extend(0.0).to_array();
    }
    lu.ambient = frame.ambient.extend(0.0).to_array();
    lu.count[0] = frame.lights.len().min(MAX_LIGHTS) as u32;
    for (i, l) in frame.local_lights.iter().take(MAX_LOCAL_LIGHTS).enumerate() {
        lu.local_pos[i] = l.position.extend(l.range).to_array();
        lu.local_rad[i] = l.radiance.extend(l.cos_outer).to_array();
        lu.local_dir[i] = l.direction.extend(l.cos_inner).to_array();
    }
    lu.count[1] = frame.local_lights.len().min(MAX_LOCAL_LIGHTS) as u32;
    lu.local_fade = [[1.0; 4]; MAX_LOCAL_LIGHTS / 4];
    if let Some((sky, ground)) = frame.sky {
        lu.count[2] |= FLAG_SKY;
        lu.ambient = sky.extend(0.0).to_array();
        lu.ground = ground.extend(0.0).to_array();
    }
    if let Some(exposure) = frame.exposure {
        lu.count[2] |= FLAG_TONEMAP;
        lu.post[0] = exposure;
    }
    if let Some((color, density)) = frame.fog {
        lu.count[2] |= FLAG_FOG;
        lu.fog = color.extend(density).to_array();
        if let Some(h) = frame.fog_height {
            lu.count[2] |= FLAG_FOG_HEIGHT;
            lu.fog_height = [h.base, h.falloff, 0.0, 0.0];
            lu.fog_sun = h.sun_tint.extend(0.0).to_array();
        }
    }
    lu
}

/// Ray tracing, environment and reflection probes. Returns whether the environment is drawn
/// as the background (the sky pass).
pub(super) fn finish(
    r: &Renderer,
    frame: &FrameData,
    rt_cfg: Option<engine_core::spatial::RayTracing>,
    lu: &mut LightsUniform,
) -> bool {
    if let Some(rt) = rt_cfg {
        if rt.shadows {
            lu.count[2] |= FLAG_RT_SHADOWS;
        }
        if rt.reflections {
            lu.count[2] |= FLAG_RT_REFLECT;
        }
        let sun_radius = (rt.sun_size_degrees.clamp(0.0, 10.0) * 0.5).to_radians().tan();
        lu.rt = [rt.max_roughness.clamp(0.0, 1.0), sun_radius, 0.0, 0.0];
    }
    // Environment (built in `prepare`).
    let env = match (&frame.environment, &r.lighting.environment) {
        (Some(e), Some(g)) => {
            lu.count[2] |= FLAG_ENV;
            lu.env = [e.intensity, (crate::environment::LEVELS - 1) as f32, 0.0, 0.0];
            lu.sh = g.sh;
            e.background
        }
        _ => false,
    };
    // Specular anti-aliasing (REN-2, decision 0384): `env[2]` is the screen-space variance
    // of the normal per unit of `AntiAliasing.specular` (Kaplanyan's 0.25 at strength 1).
    let specular = frame.anti_aliasing.specular;
    if specular > 0.0 {
        lu.count[2] |= FLAG_SPECULAR_AA;
        lu.env[2] = 0.25 * specular.min(4.0);
    }
    // Reflection probes (decision 0092): not while capturing them.
    if !frame.probes.is_empty() && !r.capturing && !r.probes.is_stand_in() {
        lu.count[2] |= FLAG_PROBES;
        (lu.probe_pos, lu.probe_ext) = crate::probes::uniform(&frame.probes, &r.probes.held);
        lu.env[3] = frame.probes.len().min(crate::extract::MAX_PROBES) as f32;
    }
    // The baked grid (REN-11): also while baking its next bounce.
    if let Some(grid) = &frame.light_grid
        && r.lighting.light_grid.holds(grid)
    {
        lu.count[2] |= FLAG_LIGHT_GRID;
        lu.grid_min = grid.min.extend(grid.spacing).to_array();
        lu.grid_size = [
            grid.counts[0] as f32,
            grid.counts[1] as f32,
            grid.counts[2] as f32,
            0.0,
        ];
    }
    env
}

/// Under a water surface (WLD-5, decision 0434): while the first view's eye is in a water
/// body, the frame's fog is the water's, without height falloff.
pub(super) fn under_water(frame: &FrameData, views: &[(View, &Target)], lu: &mut LightsUniform) {
    let Some((view, _)) = views.first() else {
        return;
    };
    if let Some((color, density)) = crate::water::under(frame, view.eye) {
        lu.count[2] = (lu.count[2] | FLAG_FOG) & !FLAG_FOG_HEIGHT;
        lu.fog = color.extend(density).to_array();
    }
}

/// Copies the finished uniform to the GPU.
pub(super) fn write(shared: &Shared, lu: &LightsUniform) {
    shared
        .queue
        .write_buffer(&shared.lights_buffer, 0, bytemuck::bytes_of(lu));
}

impl Renderer {
    /// Builds the environment texture when the scene's source changed (decision 0066). A
    /// `Sky` source (decision 0394) is built at once the first time; after that a sun that
    /// moved more than `REFILTER_DEGREES`, or a changed look, starts a re-filter that runs at
    /// most `STEPS_PER_FRAME` steps a frame while the old texture keeps lighting.
    pub(super) fn ensure_environment(
        &mut self,
        env: &crate::extract::EnvironmentData,
        dome: Option<&crate::extract::SkyDomeData>,
    ) -> Result<(), String> {
        use crate::environment::{self as e, Source};
        self.lighting.steps = 0;
        let source = match dome {
            Some(d) if env.image.is_empty() => Source::Dome {
                look: dome_look(d),
                sun: d.sun.to_array(),
            },
            _ if env.image.is_empty() => Source::Sky {
                sky: env.sky.to_array(),
                ground: env.ground.to_array(),
            },
            _ => Source::Image(env.image.clone()),
        };
        let held = self.lighting.environment.as_ref().map(|g| &g.source);
        if let (Source::Dome { look, sun }, Some(Source::Dome { look: had, sun: was })) = (&source, held) {
            self.lighting.rebuild = self.lighting.rebuild.take().filter(|r| r.look == *look);
            if look == had && e::degrees_between(*sun, *was) <= e::REFILTER_DEGREES {
                // Close enough: finish a re-filter already running toward this look, if any.
                if self.lighting.rebuild.is_none() {
                    return Ok(());
                }
            }
            let mut rebuild = self
                .lighting
                .rebuild
                .take()
                .unwrap_or_else(|| e::Rebuild::new(*look, *sun));
            while self.lighting.steps < e::STEPS_PER_FRAME && rebuild.step() {
                self.lighting.steps += 1;
            }
            if !rebuild.done() {
                self.lighting.rebuild = Some(rebuild);
                return Ok(());
            }
            let held = Source::Dome {
                look: rebuild.look,
                sun: rebuild.sun,
            };
            if let Some(filtered) = rebuild.finish() {
                self.upload_environment(held, filtered);
            }
            return Ok(());
        }
        self.lighting.rebuild = None;
        if held == Some(&source) {
            return Ok(());
        }
        if let Some((failed, why)) = &self.lighting.environment_failed
            && *failed == source
        {
            // The caller reports it each frame and owns its text.
            return Err(why.clone());
        }
        let base = match &source {
            Source::Sky { sky, ground } => Ok(e::sky_image(Vec3::from(*sky), Vec3::from(*ground))),
            Source::Dome { look, sun } => {
                // First build: all at once, like an image (no light to keep meanwhile).
                let mut r = e::Rebuild::new(*look, *sun);
                while r.step() {}
                if let Some(filtered) = r.finish() {
                    self.upload_environment(source, filtered);
                }
                return Ok(());
            }
            Source::Image(path) if assets::is_hdr_name(path) => assets::load_hdr_image(path, &self.base_dir)
                .map(|img| e::from_linear(img.width, img.height, &img.rgb)),
            Source::Image(path) => assets::load_image(path, &self.base_dir)
                .map(|img| e::from_rgba8(img.width, img.height, &img.rgba, true)),
        };
        let base = match base {
            Ok(base) => base,
            Err(why) => {
                // Without its environment, not lit by the one of the scene before.
                if self.lighting.environment.take().is_some() {
                    self.rebuild_lights_group();
                }
                // One copy is kept, one goes to the caller.
                self.lighting.environment_failed = Some((source, why.clone()));
                return Err(why);
            }
        };
        self.lighting.environment_failed = None;
        let filtered = e::prefilter(base);
        self.upload_environment(source, filtered);
        Ok(())
    }

    /// Replaces the environment texture with `filtered`, made from `source`.
    fn upload_environment(
        &mut self,
        source: crate::environment::Source,
        filtered: crate::environment::Prefiltered,
    ) {
        let view = env_texture(&self.shared.device, &self.shared.queue, &filtered.levels);
        self.lighting.environment = Some(GpuEnvironment {
            source,
            view,
            sh: filtered.sh,
        });
        self.rebuild_lights_group();
    }

    /// Builds group 1 again after the shadow maps, environment or probe pictures it holds
    /// were replaced.
    pub(super) fn rebuild_lights_group(&mut self) {
        self.lighting.cut_group = None;
        self.lighting.group = lights_bind_group(
            &self.shared,
            [
                &self.shadows.sun.array,
                &self.shadows.local.array,
                self.lighting.environment_view(),
                &self.probes.view,
                &self.lighting.occlusion_view,
                &self.lighting.light_grid.view,
            ],
            [&self.shadows.sampler, &self.lighting.env_sampler],
            (
                &self.lighting.lists,
                &self.lighting.decals,
                &self.lighting.decal_images.view,
            ),
        );
    }
}

impl Renderer {
    /// Makes the cut-shadow lights group (decision 0596) when the frame has a shader that
    /// cuts its shadows and the group is not there yet.
    pub(super) fn ensure_cut_lights_group(&mut self) {
        let wanted = self.game.as_ref().is_some_and(|g| g.any_cut_shadows());
        if !wanted || self.lighting.cut_group.is_some() {
            return;
        }
        let blank = super::shadows::local_shadow_maps(&self.shared.device, 1, 1);
        self.lighting.cut_group = Some(lights_bind_group(
            &self.shared,
            [
                &blank.array,
                &blank.array,
                self.lighting.environment_view(),
                &self.probes.view,
                &self.lighting.occlusion_view,
                &self.lighting.light_grid.view,
            ],
            [&self.shadows.sampler, &self.lighting.env_sampler],
            (
                &self.lighting.lists,
                &self.lighting.decals,
                &self.lighting.decal_images.view,
            ),
        ));
    }
}

/// How a `Sky` looks in the environment: a game shader sky lights with its gradient colours.
fn dome_look(d: &crate::extract::SkyDomeData) -> crate::environment::DomeLook {
    crate::environment::DomeLook {
        atmosphere: d.kind == engine_core::sky::SkyKind::Atmosphere,
        zenith: d.zenith.to_array(),
        horizon: d.horizon.to_array(),
        ground: d.ground.to_array(),
        haze: d.haze,
        intensity: d.intensity,
    }
}

/// Bindings of the lights group (group 1); the ray tracing variant adds its own after these.
pub(crate) fn lights_layout_entries() -> Vec<wgpu::BindGroupLayoutEntry> {
    let depth_array = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2Array,
            multisampled: false,
        },
        count: None,
    };
    vec![
        uniform_entry(
            0,
            wgpu::ShaderStages::FRAGMENT,
            false,
            size_of::<LightsUniform>() as u64,
        ),
        depth_array(1),
        wgpu::BindGroupLayoutEntry {
            binding: 2,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
            count: None,
        },
        depth_array(3),
        texture_entry(4),
        sampler_entry(5),
        wgpu::BindGroupLayoutEntry {
            binding: 10,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        },
        storage_entry(11),
        storage_entry(12),
        // The screen's ambient occlusion (REN-4); read with `textureLoad` only.
        texture_entry(13),
        // Decals (REN-7): the frame's decals, their cell lists, the image array, its sampler.
        storage_entry(14),
        storage_entry(15),
        wgpu::BindGroupLayoutEntry {
            binding: 16,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        },
        sampler_entry(17),
        // The far cloud cells (REN-16, decision 0598).
        storage_entry(18),
        // The baked light probe grid (REN-11, decision 0398).
        wgpu::BindGroupLayoutEntry {
            binding: 19,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D3,
                multisampled: false,
            },
            count: None,
        },
    ]
}

/// Lights group: uniform, sun shadow map, comparison sampler, local shadow maps,
/// environment texture and its sampler, probe pictures, light lists.
fn lights_bind_group(
    shared: &Shared,
    [shadow, local, env, probes, occlusion, grid]: [&wgpu::TextureView; 6],
    [compare, env_sampler]: [&wgpu::Sampler; 2],
    (lists, decals, decal_images): (
        &super::light_lists::LightBuffers,
        &super::decals::DecalGpu,
        &wgpu::TextureView,
    ),
) -> wgpu::BindGroup {
    let view = |binding, view| wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    };
    let sampler = |binding, sampler| wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::Sampler(sampler),
    };
    shared.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("lights"),
        layout: &shared.lights_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer_resource(&shared.lights_buffer, size_of::<LightsUniform>() as u64),
            },
            view(1, shadow),
            sampler(2, compare),
            view(3, local),
            view(4, env),
            sampler(5, env_sampler),
            view(10, probes),
            wgpu::BindGroupEntry {
                binding: 11,
                resource: lists.lights.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 12,
                resource: lists.words.as_entire_binding(),
            },
            view(13, occlusion),
            wgpu::BindGroupEntry {
                binding: 14,
                resource: decals.decals.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 15,
                resource: decals.words.as_entire_binding(),
            },
            view(16, decal_images),
            sampler(17, &decals.sampler),
            wgpu::BindGroupEntry {
                binding: 18,
                resource: shared.cloud_far_buffer.as_entire_binding(),
            },
            view(19, grid),
        ],
    })
}

/// Uploads prefiltered environment levels (finest first) as one half-float texture.
fn env_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    levels: &[crate::environment::EnvImage],
) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("environment"),
        size: wgpu::Extent3d {
            width: levels[0].w as u32,
            height: levels[0].h as u32,
            depth_or_array_layers: 1,
        },
        mip_level_count: levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (mip, level) in levels.iter().enumerate() {
        let data: Vec<u16> = level
            .px
            .iter()
            .flat_map(|c| {
                use crate::environment::f16_bits;
                [f16_bits(c.x), f16_bits(c.y), f16_bits(c.z), f16_bits(1.0)]
            })
            .collect();
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: mip as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&data),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(8 * level.w as u32),
                rows_per_image: Some(level.h as u32),
            },
            wgpu::Extent3d {
                width: level.w as u32,
                height: level.h as u32,
                depth_or_array_layers: 1,
            },
        );
    }
    texture.create_view(&Default::default())
}

impl Renderer {
    /// Captures probes that are new, moved or changed (decision 0092); frees the pictures when
    /// no probe is left. Blocks for the GPU once per capture.
    pub(super) fn update_probes(&mut self, frame: &FrameData) -> Result<(), String> {
        if frame.probes.is_empty() {
            if !self.probes.is_stand_in() {
                self.probes = crate::probes::Probes::new(&self.shared.device, 1);
                self.rebuild_lights_group();
            }
            return Ok(());
        }
        if self.models_loading() > 0 {
            // Models still decoding would be missing from the picture: capture once they are in.
            return Ok(());
        }
        if self.probes.is_stand_in() {
            self.probes = crate::probes::Probes::new(&self.shared.device, crate::extract::MAX_PROBES as u32);
            self.rebuild_lights_group();
        }
        let far = frame
            .cameras
            .first()
            .map_or(200.0, |c| match c.camera.projection {
                engine_core::spatial::Projection::Perspective { far, .. } => far,
                _ => 200.0,
            });
        for (i, probe) in frame.probes.iter().enumerate() {
            if self.probes.held[i] == Some(*probe) {
                continue;
            }
            let size = crate::probes::face_size(probe.resolution);
            let views = crate::probes::face_views(probe.position, far);
            let mut encoder = self
                .shared
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("probe capture"),
                });
            // Draw the six faces with this frame's lights, minus probe reflections.
            let t = self.probes.targets(&self.shared.device, size, self.sample_count);
            let (msaa, depth, faces) = (t.msaa.clone(), t.depth.clone(), t.face_views.clone());
            let targets: Vec<Target> = faces
                .iter()
                .map(|f| Target {
                    color: msaa.as_ref().unwrap_or(f),
                    resolve: msaa.as_ref().map(|_| f),
                    depth: &depth,
                    width: size,
                    height: size,
                })
                .collect();
            let pairs: Vec<(View, &Target)> = views.iter().copied().zip(targets.iter()).collect();
            self.capturing = true;
            self.render_views(frame, &pairs, &mut encoder);
            self.capturing = false;
            drop(pairs);
            drop(targets);
            self.probes
                .finish_capture(&self.shared.device, &self.shared.queue, encoder, i, &views)?;
            self.probes.held[i] = Some(*probe);
        }
        for held in self.probes.held.iter_mut().skip(frame.probes.len()) {
            *held = None;
        }
        Ok(())
    }
}
