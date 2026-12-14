//! Post effects (REN-5, decisions 0388 and 0389). With any of the resources in
//! `engine_core::post`, the world is drawn into the floating-point target as bloom does
//! (decision 0064), and the bloom composite is replaced by one effects pass that writes the
//! final target in a fixed order (see `shaders/post_effects.wgsl`). Without them nothing
//! here runs and the frame takes the old path, so no existing image changes.
//!
//! Ownership: [`EffectsGpu`] (one per renderer, made on the first frame with effects) owns
//! the pipelines, the uniform buffers, the lookup image and the compiled post shader.
//! [`EffectTargets`] lives inside each size's `post::PostTargets` and owns that size's auto
//! exposure history and post shader images; it is freed with them. Draw calls borrow both
//! for the frame (`&`), nothing is reference counted per frame.

use crate::post::HDR_FORMAT;
use bytemuck::{Pod, Zeroable};
use engine_core::post::{
    AutoExposure, ChromaticAberration, ColorGrading, FilmGrain, MAX_POST_PARAMS, PostShader, Sharpen,
    Vignette,
};
use std::num::NonZeroU64;
use std::sync::Arc;

/// The effects a frame asks for, with neutral ones left out (they would change nothing).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Effects {
    pub grading: Option<ColorGrading>,
    pub vignette: Option<Vignette>,
    pub grain: Option<FilmGrain>,
    pub aberration: Option<ChromaticAberration>,
    pub sharpen: Option<Sharpen>,
    pub auto_exposure: Option<AutoExposure>,
    pub shader: Option<PostShader>,
    /// The player's colour filter as a matrix on linear colour (decision 0688).
    pub filter: Option<engine_core::access::Matrix>,
}

impl Effects {
    /// Reads the effect resources; a neutral one counts as absent.
    pub fn from_world(world: &bevy_ecs::world::World) -> Self {
        Self {
            grading: world
                .get_resource::<ColorGrading>()
                .filter(|g| !g.is_neutral())
                .cloned(),
            vignette: world
                .get_resource::<Vignette>()
                .filter(|v| v.intensity != 0.0)
                .copied(),
            grain: world
                .get_resource::<FilmGrain>()
                .filter(|g| g.intensity != 0.0)
                .copied(),
            aberration: world
                .get_resource::<ChromaticAberration>()
                .filter(|c| c.intensity != 0.0)
                .copied(),
            sharpen: world
                .get_resource::<Sharpen>()
                .filter(|s| s.amount != 0.0)
                .copied(),
            auto_exposure: world
                .get_resource::<AutoExposure>()
                .filter(|a| !a.is_neutral())
                .copied(),
            shader: world
                .get_resource::<PostShader>()
                .filter(|p| !p.shader.is_empty())
                .cloned(),
            filter: world
                .get_resource::<engine_core::access::AccessOptions>()
                .and_then(engine_core::access::AccessOptions::filter_matrix),
        }
    }

    /// True when the frame has any effect.
    pub fn any(&self) -> bool {
        *self != Self::default()
    }
}

// Bits of `EffectsUniform::flags[0]`, as in post_effects.wgsl.
const FX_GRADE: u32 = 1;
const FX_VIGNETTE: u32 = 2;
const FX_GRAIN: u32 = 4;
const FX_ABERRATION: u32 = 8;
const FX_SHARPEN: u32 = 16;
const FX_AUTO: u32 = 32;
const FX_LUT: u32 = 64;
const FX_FILTER: u32 = 128;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug, PartialEq)]
struct EffectsUniform {
    grade: [f32; 4],
    balance: [f32; 4],
    look: [f32; 4],
    lens: [f32; 4],
    flags: [u32; 4],
    /// Colour filter rows (the fourth lane is unused).
    filter: [[f32; 4]; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct AdaptUniform {
    range: [f32; 4],
    speed: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ShaderUniform {
    /// width, height, 1 / width, 1 / height
    size: [f32; 4],
    /// game seconds, 0, 0, 0
    time: [f32; 4],
    values: [[f32; 4]; MAX_POST_PARAMS / 4],
}

/// White balance multipliers for a temperature and tint from -1 to 1, scaled so the
/// luminance of white stays 1.
pub(crate) fn white_balance(temperature: f32, tint: f32) -> [f32; 3] {
    let t = temperature.clamp(-1.0, 1.0) * 0.3;
    let g = tint.clamp(-1.0, 1.0) * 0.3;
    let m = [1.0 + t, 1.0 - g, 1.0 - t];
    let l = 0.2126 * m[0] + 0.7152 * m[1] + 0.0722 * m[2];
    [m[0] / l, m[1] / l, m[2] / l]
}

/// Frame of the grain pattern: 24 a second of game time, so a paused game keeps its grain.
fn grain_seed(time: f64) -> u32 {
    ((time.max(0.0) * 24.0) as u64 % 0x00ff_ffff) as u32
}

fn effects_uniform(e: &Effects, lut_squares: Option<u32>, time: f64) -> EffectsUniform {
    let mut u = EffectsUniform {
        grade: [1.0, 1.0, 1.0, 0.0],
        balance: [1.0; 4],
        look: [0.0, 1.0, 0.0, 1.0],
        lens: [0.0; 4],
        flags: [0; 4],
        filter: [[0.0; 4]; 3],
    };
    if let Some(g) = &e.grading {
        let b = white_balance(g.temperature, g.tint);
        u.grade = [g.exposure.exp2(), g.contrast.max(0.0), g.saturation.max(0.0), 0.0];
        u.balance = [b[0], b[1], b[2], 1.0];
        u.flags[0] |= FX_GRADE;
        if let Some(n) = lut_squares {
            u.grade[3] = n as f32;
            u.flags[0] |= FX_LUT;
        }
    }
    if let Some(v) = e.vignette {
        // Smoothness 0 darkens only near the corners (a steep power), 1 from the centre.
        let power = 8.0 - 7.0 * v.smoothness.clamp(0.0, 1.0);
        u.look[0] = v.intensity.clamp(0.0, 1.0);
        u.look[1] = power;
        u.flags[0] |= FX_VIGNETTE;
    }
    if let Some(g) = e.grain {
        u.look[2] = g.intensity.clamp(0.0, 1.0);
        u.look[3] = g.size.max(1.0);
        u.lens[2] = f32::from_bits(grain_seed(time));
        u.flags[0] |= FX_GRAIN;
    }
    if let Some(c) = e.aberration {
        // At 1 the corner (uv offset 0.5 from the centre) moves by 1% of the image.
        u.lens[0] = c.intensity.clamp(0.0, 1.0) * 0.02;
        u.flags[0] |= FX_ABERRATION;
    }
    if let Some(s) = e.sharpen {
        u.lens[1] = s.amount.clamp(0.0, 4.0);
        u.flags[0] |= FX_SHARPEN;
    }
    if e.auto_exposure.is_some() {
        u.flags[0] |= FX_AUTO;
    }
    if let Some(m) = e.filter {
        for (row, r) in u.filter.iter_mut().zip(m) {
            *row = [r[0], r[1], r[2], 0.0];
        }
        u.flags[0] |= FX_FILTER;
    }
    u
}

/// Turns a lookup strip (N squares of N by N side by side) into 3D texels: red across,
/// green down, blue from square to square. Returns N.
pub(crate) fn lut_texels(img: &engine_assets::Image) -> Result<(u32, Vec<u8>), String> {
    let n = img.height;
    if !(2..=64).contains(&n) || img.width != n * n {
        return Err(format!(
            "a lookup image is a strip of N squares of N by N pixels (N 2 to 64, so 256 by 16 or 1024 by 32), got {} by {}",
            img.width, img.height
        ));
    }
    let n_us = n as usize;
    let mut out = vec![0u8; n_us * n_us * n_us * 4];
    for b in 0..n_us {
        for g in 0..n_us {
            let from = (g * n_us * n_us + b * n_us) * 4;
            let to = (b * n_us * n_us + g * n_us) * 4;
            out[to..to + n_us * 4].copy_from_slice(&img.rgba[from..from + n_us * 4]);
        }
    }
    Ok((n, out))
}

/// Bindings a post shader sees before its own source (decision 0389). `DEPTH_TYPE` is
/// replaced by the depth texture type of the renderer's sample count.
const SHADER_PRELUDE: &str = "
// ---- post shader bindings (decision 0389) ----
struct PostIn {
    uv: vec2<f32>,
    pixel: vec2<f32>,
    size: vec2<f32>,
    color: vec3<f32>,
    depth: f32,
    time: f32,
};
struct PostParamsU {
    size: vec4<f32>,
    time: vec4<f32>,
    values: array<vec4<f32>, 4>,
};
@group(0) @binding(0) var post_scene: texture_2d<f32>;
@group(0) @binding(1) var post_depth: DEPTH_TYPE;
@group(0) @binding(2) var post_samp: sampler;
@group(0) @binding(3) var<uniform> post_params: PostParamsU;

fn scene_color(pixel: vec2<i32>) -> vec3<f32> {
    let q = clamp(pixel, vec2<i32>(0), vec2<i32>(textureDimensions(post_scene)) - 1);
    return textureLoad(post_scene, q, 0).rgb;
}
fn scene_color_uv(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(post_scene, post_samp, uv, 0.0).rgb;
}
fn scene_depth(pixel: vec2<i32>) -> f32 {
    let q = clamp(pixel, vec2<i32>(0), vec2<i32>(textureDimensions(post_depth)) - 1);
    return textureLoad(post_depth, q, 0);
}

struct PostFullOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};
@vertex
fn vs_post(@builtin(vertex_index) i: u32) -> PostFullOut {
    var out: PostFullOut;
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    out.clip = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}
@fragment
fn fs_post(f: PostFullOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(f.clip.xy);
    var i: PostIn;
    i.uv = f.uv;
    i.pixel = f.clip.xy;
    i.size = post_params.size.xy;
    i.color = scene_color(px);
    i.depth = scene_depth(px);
    i.time = post_params.time.x;
    return vec4<f32>(max(post(i), vec3<f32>(0.0)), 1.0);
}
// ---- game source ----
";

/// The composed post shader source, the line where the game's source starts and the line
/// where the `// @include` block `snippets` starts (decision 0751).
pub(crate) fn compose_shader(source: &str, snippets: &str, multisampled: bool) -> (String, usize, usize) {
    let depth = if multisampled {
        "texture_depth_multisampled_2d"
    } else {
        "texture_depth_2d"
    };
    let prelude = SHADER_PRELUDE.replace("DEPTH_TYPE", depth);
    let block_line = prelude.lines().count() + 1;
    let line = block_line + snippets.lines().count();
    (format!("{prelude}{snippets}{source}"), line, block_line)
}

/// Auto exposure state of one size: the meter grid and two frames of adapted exposure.
struct ExposureTargets {
    meter: wgpu::TextureView,
    /// Groups of the meter pass (reads the HDR image) and of the adapt pass per parity
    /// (reads the meter and the other history image).
    meter_group: wgpu::BindGroup,
    adapt_groups: [wgpu::BindGroup; 2],
    history: [wgpu::TextureView; 2],
}

/// The images a post shader reads, for one size.
pub(crate) struct ShaderTargets {
    /// Multisampled scene colour when the renderer multisamples (resolved into `pre`).
    pub msaa: Option<wgpu::TextureView>,
    /// The scene light the post shader reads; it writes the HDR image.
    pub pre: wgpu::TextureView,
    /// The scene depth, readable by the shader; the frame's passes of this view use it in
    /// place of the target's depth.
    pub depth: wgpu::TextureView,
    group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
}

/// What one target size keeps for the effects (inside `post::PostTargets`).
#[derive(Default)]
pub(crate) struct EffectTargets {
    exposure: Option<ExposureTargets>,
    pub shader: Option<ShaderTargets>,
    /// Group 1 of the effects pass per parity, and the lookup serial it was made with.
    groups: Option<([wgpu::BindGroup; 2], u64)>,
}

/// A loaded lookup image: its path, and the 3D texture with its N or the error.
struct Lookup {
    path: String,
    loaded: Result<(wgpu::TextureView, u32), String>,
}

/// What a full-screen pipeline writes: format, depth state and sample count.
struct Output {
    format: wgpu::TextureFormat,
    depth: Option<wgpu::DepthStencilState>,
    samples: u32,
}

/// A post shader by name: its source and the pipeline or the error.
struct CompiledShader {
    name: String,
    source: Arc<str>,
    pipeline: Result<wgpu::RenderPipeline, String>,
    /// The `game:` snippets it included, as they were (decision 0751).
    stamp: crate::shader_lib::Stamp,
}

pub(crate) struct EffectsGpu {
    composite: wgpu::RenderPipeline,
    fx_layout: wgpu::BindGroupLayout,
    fx_uniform: wgpu::Buffer,
    fx_written: Option<EffectsUniform>,
    sampler: wgpu::Sampler,
    /// The lookup image of the frame's `ColorGrading`.
    lut: Option<Lookup>,
    lut_serial: u64,
    dummy_lut: wgpu::TextureView,
    dummy_exposure: wgpu::TextureView,
    meter: wgpu::RenderPipeline,
    adapt: wgpu::RenderPipeline,
    meter_layout: wgpu::BindGroupLayout,
    adapt_layout: wgpu::BindGroupLayout,
    adapt_uniform: wgpu::Buffer,
    shader_layout: wgpu::BindGroupLayout,
    shader_pipeline_layout: wgpu::PipelineLayout,
    shader: Option<CompiledShader>,
    sample_count: u32,
    /// Which history image the adapt pass writes this frame (flips every frame).
    parity: usize,
    last_time: Option<f64>,
}

const METER: u32 = 32;
const ADAPTED_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Float;
const METER_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;

fn texture_entry(
    binding: u32,
    filterable: bool,
    dim: wgpu::TextureViewDimension,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: dim,
            multisampled: false,
        },
        count: None,
    }
}

fn uniform_entry(binding: u32, size: usize) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: NonZeroU64::new(size as u64),
        },
        count: None,
    }
}

fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

fn texture_2d(
    device: &wgpu::Device,
    label: &str,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    samples: u32,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn lut_texture(device: &wgpu::Device, queue: &wgpu::Queue, n: u32, texels: &[u8]) -> wgpu::TextureView {
    let size = wgpu::Extent3d {
        width: n,
        height: n,
        depth_or_array_layers: n,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("lookup"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        // Raw values: the shader encodes to sRGB before the lookup and decodes after, so an
        // identity strip interpolates exactly between its entries.
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        texture.as_image_copy(),
        texels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * n),
            rows_per_image: Some(n),
        },
        size,
    );
    texture.create_view(&Default::default())
}

fn full_screen(
    pipes: &crate::pipeline_maker::PipelineMaker,
    label: &str,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    (vs, fs): (&str, &str),
    out: Output,
) -> wgpu::RenderPipeline {
    let Output {
        format,
        depth,
        samples,
    } = out;
    pipes.render(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(vs),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: depth,
        multisample: wgpu::MultisampleState {
            count: samples,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fs),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn buffer(device: &wgpu::Device, label: &str, size: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl EffectsGpu {
    pub fn new(
        pipes: &crate::pipeline_maker::PipelineMaker,
        queue: &wgpu::Queue,
        post_layout: &wgpu::BindGroupLayout,
        color_format: wgpu::TextureFormat,
        sample_count: u32,
        composite_depth: wgpu::DepthStencilState,
    ) -> Self {
        let device = &pipes.device;
        let fx_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("effects"),
            entries: &[
                uniform_entry(0, size_of::<EffectsUniform>()),
                texture_entry(1, true, wgpu::TextureViewDimension::D3),
                sampler_entry(2),
                texture_entry(3, false, wgpu::TextureViewDimension::D2),
            ],
        });
        let source = format!(
            "{}\n{}",
            include_str!("shaders/post.wgsl"),
            include_str!("shaders/post_effects.wgsl")
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post effects"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post effects"),
            bind_group_layouts: &[Some(post_layout), Some(&fx_layout)],
            immediate_size: 0,
        });
        let composite = full_screen(
            pipes,
            "post effects",
            &layout,
            &module,
            ("vs_full", "fs_effects"),
            Output {
                format: color_format,
                depth: Some(composite_depth),
                samples: sample_count,
            },
        );
        let meter_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("exposure meter"),
            entries: &[
                texture_entry(0, true, wgpu::TextureViewDimension::D2),
                sampler_entry(1),
            ],
        });
        let adapt_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("exposure adapt"),
            entries: &[
                texture_entry(0, false, wgpu::TextureViewDimension::D2),
                texture_entry(1, false, wgpu::TextureViewDimension::D2),
                uniform_entry(2, size_of::<AdaptUniform>()),
            ],
        });
        let exposure = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("exposure"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/exposure.wgsl").into()),
        });
        let meter_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("exposure meter"),
            bind_group_layouts: &[Some(&meter_layout)],
            immediate_size: 0,
        });
        // The adapt pass uses group 1 only; group 0 is the meter pass's.
        let adapt_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("exposure adapt"),
            bind_group_layouts: &[None, Some(&adapt_layout)],
            immediate_size: 0,
        });
        let meter = full_screen(
            pipes,
            "exposure meter",
            &meter_pl,
            &exposure,
            ("vs_full", "fs_meter"),
            Output {
                format: METER_FORMAT,
                depth: None,
                samples: 1,
            },
        );
        let adapt = full_screen(
            pipes,
            "exposure adapt",
            &adapt_pl,
            &exposure,
            ("vs_full", "fs_adapt"),
            Output {
                format: ADAPTED_FORMAT,
                depth: None,
                samples: 1,
            },
        );
        let shader_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post shader"),
            entries: &[
                texture_entry(0, true, wgpu::TextureViewDimension::D2),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: sample_count > 1,
                    },
                    count: None,
                },
                sampler_entry(2),
                uniform_entry(3, size_of::<ShaderUniform>()),
            ],
        });
        let shader_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post shader"),
            bind_group_layouts: &[Some(&shader_layout)],
            immediate_size: 0,
        });
        let dummy_lut = lut_texture(device, queue, 1, &[255; 4]);
        let dummy_exposure = texture_2d(device, "no adapted exposure", (1, 1), ADAPTED_FORMAT, 1);
        Self {
            composite,
            fx_uniform: buffer(device, "effects", size_of::<EffectsUniform>()),
            fx_layout,
            fx_written: None,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("effects"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            lut: None,
            lut_serial: 0,
            dummy_lut,
            dummy_exposure,
            meter,
            adapt,
            meter_layout,
            adapt_layout,
            adapt_uniform: buffer(device, "exposure adapt", size_of::<AdaptUniform>()),
            shader_layout,
            shader_pipeline_layout,
            shader: None,
            sample_count,
            parity: 0,
            last_time: None,
        }
    }

    /// Loads the lookup image and compiles the post shader when they change. Returns
    /// (resource, message) for each problem; the effect is then left out of the frame.
    pub fn sync(
        &mut self,
        pipes: &crate::pipeline_maker::PipelineMaker,
        queue: &wgpu::Queue,
        effects: &Effects,
        base_dir: &std::path::Path,
        shader_source: Option<Result<Arc<str>, String>>,
        stored: &std::collections::BTreeMap<String, Arc<str>>,
    ) -> Vec<(&'static str, String)> {
        let mut problems = Vec::new();
        let lookup = effects.grading.as_ref().map_or("", |g| g.lookup.as_str());
        if lookup.is_empty() {
            self.lut = None;
        } else {
            if self.lut.as_ref().is_none_or(|l| l.path != lookup) {
                let loaded = engine_assets::load_image(lookup, base_dir)
                    .and_then(|img| lut_texels(&img))
                    .map(|(n, texels)| (lut_texture(&pipes.device, queue, n, &texels), n));
                self.lut = Some(Lookup {
                    path: lookup.to_string(),
                    loaded,
                });
                self.lut_serial += 1;
            }
            if let Some(Lookup { loaded: Err(msg), .. }) = &self.lut {
                problems.push(("ColorGrading", msg.clone()));
            }
        }
        match &effects.shader {
            None => self.shader = None,
            Some(p) => {
                // `None`: the file this shader came from is already compiled.
                match shader_source.unwrap_or_else(|| self.cached_source()) {
                    Err(msg) => {
                        self.shader = None;
                        problems.push(("PostShader", msg));
                    }
                    Ok(source) => {
                        let same = self.shader.as_ref().is_some_and(|c| {
                            c.name == p.shader
                                && (Arc::ptr_eq(&c.source, &source) || *c.source == *source)
                                && crate::shader_lib::stamp_is_current(&c.stamp, stored)
                        });
                        if !same {
                            let pipeline = self.compile(pipes, &source, stored, base_dir);
                            self.shader = Some(CompiledShader {
                                name: p.shader.clone(),
                                stamp: crate::shader_lib::stamp(&source, stored),
                                source,
                                pipeline,
                            });
                        }
                        if let Some(CompiledShader {
                            pipeline: Err(msg), ..
                        }) = &self.shader
                        {
                            problems.push(("PostShader", msg.clone()));
                        }
                    }
                }
            }
        }
        problems
    }

    fn compile(
        &self,
        pipes: &crate::pipeline_maker::PipelineMaker,
        source: &str,
        stored: &std::collections::BTreeMap<String, Arc<str>>,
        base_dir: &std::path::Path,
    ) -> Result<wgpu::RenderPipeline, String> {
        let included = crate::shader_lib::resolve(source, stored, base_dir)?;
        let (wgsl, line, block_line) = compose_shader(source, &included.block, self.sample_count > 1);
        let device = &pipes.device;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post shader"),
            source: wgpu::ShaderSource::Wgsl(wgsl.as_str().into()),
        });
        let pipeline = full_screen(
            pipes,
            "post shader",
            &self.shader_pipeline_layout,
            &module,
            ("vs_post", "fs_post"),
            Output {
                format: HDR_FORMAT,
                depth: None,
                samples: 1,
            },
        );
        match pollster::block_on(scope.pop()) {
            Some(err) => Err(included.explain(
                &format!("{err} (the game source starts at line {line} of the composed shader)"),
                block_line,
            )),
            None => Ok(pipeline),
        }
    }

    /// True when a post shader of this name is compiled (or failed to).
    pub fn has_shader(&self, name: &str) -> bool {
        self.shader.as_ref().is_some_and(|c| c.name == name)
    }

    fn cached_source(&self) -> Result<Arc<str>, String> {
        self.shader
            .as_ref()
            .map(|c| Arc::clone(&c.source))
            .ok_or_else(|| "no post shader".to_string())
    }

    /// True when the frame runs a post shader that compiled.
    pub fn shader_ready(&self, effects: &Effects) -> bool {
        effects.shader.is_some() && matches!(self.shader, Some(CompiledShader { pipeline: Ok(_), .. }))
    }

    fn lut_view(&self) -> Option<(&wgpu::TextureView, u32)> {
        match &self.lut {
            Some(Lookup {
                loaded: Ok((view, n)),
                ..
            }) => Some((view, *n)),
            _ => None,
        }
    }

    /// Writes the frame's settings and makes the per-size images and groups. `targets` are
    /// the HDR images of this frame's sizes with their effect state.
    pub fn prepare<'a>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        effects: &Effects,
        time: f64,
        targets: impl Iterator<Item = (&'a wgpu::TextureView, (u32, u32), &'a mut EffectTargets)>,
    ) {
        self.parity ^= 1;
        let lut_n = self.lut_view().map(|(_, n)| n);
        let u = effects_uniform(effects, lut_n, time);
        if self.fx_written != Some(u) {
            queue.write_buffer(&self.fx_uniform, 0, bytemuck::bytes_of(&u));
            self.fx_written = Some(u);
        }
        // Seconds since the last frame, in game time: a paused game holds its exposure.
        // Time running backwards (a scene loaded again) starts over.
        let (dt, restart) = match self.last_time {
            Some(last) if time >= last => (((time - last) as f32).min(0.5), false),
            _ => (0.0, true),
        };
        self.last_time = Some(time);
        if let Some(a) = effects.auto_exposure {
            let au = AdaptUniform {
                range: [a.min, a.max, a.compensation, dt],
                speed: [
                    a.speed_up.max(0.0),
                    a.speed_down.max(0.0),
                    f32::from(u8::from(restart)),
                    0.0,
                ],
            };
            queue.write_buffer(&self.adapt_uniform, 0, bytemuck::bytes_of(&au));
        }
        let shader = self.shader_ready(effects);
        for (hdr, size, t) in targets {
            let mut stale = false;
            if effects.auto_exposure.is_some() && t.exposure.is_none() {
                t.exposure = Some(self.exposure_targets(device, hdr));
                stale = true;
            }
            if shader && t.shader.is_none() {
                t.shader = Some(self.shader_targets(device, size));
            }
            if let Some(s) = &t.shader {
                let su = ShaderUniform {
                    size: [
                        size.0 as f32,
                        size.1 as f32,
                        1.0 / size.0 as f32,
                        1.0 / size.1 as f32,
                    ],
                    time: [time as f32, 0.0, 0.0, 0.0],
                    values: shader_values(effects),
                };
                queue.write_buffer(&s.uniform, 0, bytemuck::bytes_of(&su));
            }
            if stale
                || t.groups
                    .as_ref()
                    .is_none_or(|(_, serial)| *serial != self.lut_serial)
            {
                t.groups = Some((self.fx_groups(device, t.exposure.as_ref()), self.lut_serial));
            }
        }
    }

    fn exposure_targets(&self, device: &wgpu::Device, hdr: &wgpu::TextureView) -> ExposureTargets {
        let meter = texture_2d(device, "exposure meter", (METER, METER), METER_FORMAT, 1);
        let history = [
            texture_2d(device, "adapted exposure", (1, 1), ADAPTED_FORMAT, 1),
            texture_2d(device, "adapted exposure", (1, 1), ADAPTED_FORMAT, 1),
        ];
        let meter_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("exposure meter"),
            layout: &self.meter_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(hdr),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        // Group `k` writes history[k] and reads the other one.
        let adapt_group = |k: usize| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("exposure adapt"),
                layout: &self.adapt_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&meter),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&history[1 - k]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.adapt_uniform.as_entire_binding(),
                    },
                ],
            })
        };
        ExposureTargets {
            meter_group,
            adapt_groups: [adapt_group(0), adapt_group(1)],
            meter,
            history,
        }
    }

    fn shader_targets(&self, device: &wgpu::Device, size: (u32, u32)) -> ShaderTargets {
        let samples = self.sample_count;
        let pre = texture_2d(device, "post shader scene", size, HDR_FORMAT, 1);
        let msaa =
            (samples > 1).then(|| texture_2d(device, "post shader scene msaa", size, HDR_FORMAT, samples));
        let depth = texture_2d(
            device,
            "post shader depth",
            size,
            crate::renderer::DEPTH_FORMAT,
            samples,
        );
        let uniform = buffer(device, "post shader", size_of::<ShaderUniform>());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post shader"),
            layout: &self.shader_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&pre),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&depth),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        ShaderTargets {
            msaa,
            pre,
            depth,
            group,
            uniform,
        }
    }

    fn fx_groups(&self, device: &wgpu::Device, exposure: Option<&ExposureTargets>) -> [wgpu::BindGroup; 2] {
        let lut = self.lut_view().map_or(&self.dummy_lut, |(v, _)| v);
        let group = |k: usize| {
            let adapted = exposure.map_or(&self.dummy_exposure, |e| &e.history[k]);
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("effects"),
                layout: &self.fx_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.fx_uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(lut),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(adapted),
                    },
                ],
            })
        };
        [group(0), group(1)]
    }

    /// Runs the post shader of a size: the scene light in `pre` to the HDR image. Returns
    /// the passes recorded.
    pub fn draw_shader(
        &self,
        t: &EffectTargets,
        hdr: &wgpu::TextureView,
        encoder: &mut wgpu::CommandEncoder,
    ) -> u32 {
        let (Some(s), Some(CompiledShader { pipeline: Ok(p), .. })) = (&t.shader, &self.shader) else {
            return 0;
        };
        full_screen_pass(encoder, "post shader", hdr, p, &[(0, &s.group)]);
        1
    }

    /// Measures the HDR image and adapts the exposure (the first view of each size in a
    /// frame). Returns the passes recorded.
    pub fn draw_exposure(&self, t: &EffectTargets, encoder: &mut wgpu::CommandEncoder) -> u32 {
        let Some(e) = &t.exposure else { return 0 };
        full_screen_pass(
            encoder,
            "exposure meter",
            &e.meter,
            &self.meter,
            &[(0, &e.meter_group)],
        );
        let k = self.parity;
        full_screen_pass(
            encoder,
            "exposure adapt",
            &e.history[k],
            &self.adapt,
            &[(1, &e.adapt_groups[k])],
        );
        2
    }

    /// The effects pass into the current (final) pass, in place of the bloom composite.
    pub fn composite(&self, t: &EffectTargets, post_group: &wgpu::BindGroup, pass: &mut wgpu::RenderPass) {
        let Some((groups, _)) = &t.groups else { return };
        pass.set_pipeline(&self.composite);
        pass.set_bind_group(0, post_group, &[]);
        pass.set_bind_group(1, &groups[self.parity], &[]);
        pass.draw(0..3, 0..1);
    }
}

fn shader_values(effects: &Effects) -> [[f32; 4]; MAX_POST_PARAMS / 4] {
    let mut v = [[0.0; 4]; MAX_POST_PARAMS / 4];
    if let Some(p) = &effects.shader {
        for (i, x) in p.params.iter().take(MAX_POST_PARAMS).enumerate() {
            v[i / 4][i % 4] = *x;
        }
    }
    v
}

fn full_screen_pass(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    target: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    groups: &[(u32, &wgpu::BindGroup)],
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                // Every pixel is written.
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    for (index, group) in groups {
        pass.set_bind_group(*index, *group, &[]);
    }
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_balance_keeps_white_at_luminance_one() {
        for (t, g) in [(0.0, 0.0), (1.0, 0.0), (-1.0, 0.5), (0.3, -1.0)] {
            let m = white_balance(t, g);
            let l = 0.2126 * m[0] + 0.7152 * m[1] + 0.0722 * m[2];
            assert!((l - 1.0).abs() < 1e-5);
        }
        assert_eq!(white_balance(0.0, 0.0), [1.0, 1.0, 1.0]);
        let warm = white_balance(1.0, 0.0);
        assert!(warm[0] > warm[2]);
    }

    #[test]
    fn a_lookup_strip_becomes_a_cube() {
        // 2 squares of 2 by 2: pixel (x, y) holds (x % 2, y, x / 2) as red, green, blue.
        let mut rgba = Vec::new();
        for y in 0..2u8 {
            for x in 0..4u8 {
                rgba.extend_from_slice(&[x % 2, y, x / 2, 255]);
            }
        }
        let img = engine_assets::Image {
            width: 4,
            height: 2,
            rgba,
            srgb: true,
        };
        let (n, texels) = lut_texels(&img).unwrap();
        assert_eq!(n, 2);
        for b in 0..2u8 {
            for g in 0..2u8 {
                for r in 0..2u8 {
                    let i = (b as usize * 4 + g as usize * 2 + r as usize) * 4;
                    assert_eq!(&texels[i..i + 3], &[r, g, b]);
                }
            }
        }
        let bad = engine_assets::Image {
            width: 5,
            height: 2,
            rgba: vec![0; 40],
            srgb: true,
        };
        assert!(lut_texels(&bad).is_err());
    }

    #[test]
    fn neutral_effects_are_absent() {
        let mut world = bevy_ecs::world::World::new();
        world.insert_resource(Vignette {
            intensity: 0.0,
            smoothness: 0.5,
        });
        world.insert_resource(AutoExposure {
            min: 0.0,
            max: 0.0,
            compensation: 0.0,
            speed_up: 2.0,
            speed_down: 1.0,
        });
        world.insert_resource(PostShader::default());
        assert!(!Effects::from_world(&world).any());
        world.insert_resource(Sharpen { amount: 0.3 });
        assert!(Effects::from_world(&world).any());
    }

    #[test]
    fn the_shader_prelude_names_the_game_source_line() {
        let (wgsl, line, _) = compose_shader("fn post(i: PostIn) -> vec3<f32> { return i.color; }", "", true);
        assert_eq!(
            wgsl.lines().nth(line - 1),
            Some("fn post(i: PostIn) -> vec3<f32> { return i.color; }")
        );
        assert!(wgsl.contains("texture_depth_multisampled_2d"));
    }
}
