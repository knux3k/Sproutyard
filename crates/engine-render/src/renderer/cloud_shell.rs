//! The cloud layer seen from inside and above, and rain and snow under it seen from afar
//! (REN-16, decision 0598): a full-screen triangle drawn after the sky, `shaders/cloud_shell.wgsl`
//! appended to the sky's shader (`pbr.wgsl`, `sky.wgsl` and the engine's sky scene), so it
//! reads the same density, cover and light as the sky pass and the lit shader. Each pixel writes
//! the depth where its cloud stands, so nearer ground hides it.
//!
//! It draws only in a frame whose layer can be seen this way: on flat ground an eye at or
//! above the layer's base, or rain or snow in the weather field (shafts); round a world always.
//! Otherwise nothing is made and nothing is drawn. With `CloudQuality::half_resolution` the
//! look goes into a half-size image before each view's world pass (beside ambient occlusion)
//! and is laid over the view in it; single-pass stereo steps aside then.
//!
//! Ownership: the `Renderer` owns one [`CloudShell`]; it owns the shader modules, pipelines
//! (each made on first use) and the half-size images, and `draw` only borrows them. The sky
//! pass owns the pipeline layout and the sky uniform's group this pass binds.

use super::post_chain::PostPlan;
use super::shared::{sampler_entry, texture_entry};
use super::{At, FramePlan, RenderStats, Renderer, Target, View, multiview, sky_dome, variants};
use crate::extract::FrameData;
use std::sync::OnceLock;

const SHELL: &str = include_str!("../shaders/cloud_shell.wgsl");
/// The half-size look (straight colour premultiplied by alpha) and the depth it stands at.
const HALF_COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const HALF_DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;

/// The pass's state (owned by the `Renderer`).
#[derive(Default)]
pub(super) struct CloudShell {
    gpu: Option<ShellGpu>,
    /// This frame draws the shell.
    active: bool,
    /// This frame draws it at half resolution (the images are made).
    half: bool,
}

struct ShellGpu {
    module: wgpu::ShaderModule,
    stereo_module: multiview::LazyModule,
    /// Full resolution into the final and HDR targets, and both eyes in one pass.
    full: [OnceLock<wgpu::RenderPipeline>; 2],
    stereo: OnceLock<wgpu::RenderPipeline>,
    half: Option<HalfGpu>,
}

/// What the half-resolution setting needs, made the first frame that asks.
struct HalfGpu {
    group_layout: wgpu::BindGroupLayout,
    compose_layout: wgpu::PipelineLayout,
    look: wgpu::RenderPipeline,
    compose: [OnceLock<wgpu::RenderPipeline>; 2],
    sampler: wgpu::Sampler,
    images: Option<Images>,
}

/// The half-size images every view of a frame draws into in turn (as ambient occlusion's).
struct Images {
    size: (u32, u32),
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    group: wgpu::BindGroup,
}

/// Decides whether this frame draws the shell, and makes what it needs: the shader the first
/// time, the half-size images when the setting asks (sized for the largest world image).
pub(super) fn prepare(
    r: &mut Renderer,
    frame: &FrameData,
    (views, ui_views, window): (&[(View, &Target)], usize, Option<usize>),
    post: &PostPlan,
) {
    r.cloud_shell.active = false;
    r.cloud_shell.half = false;
    let Some(c) = frame.clouds.as_ref() else {
        return;
    };
    let far = frame.cloud_far.as_ref();
    let shows = c.any() || far.is_some_and(|f| f.cells.iter().any(|x| x[0] > 0.0));
    let rain = far.is_some_and(|f| f.any_rain());
    let seen = c.planet().is_some() || rain || views.iter().any(|(v, _)| v.eye.y >= c.height);
    if !(shows && seen) {
        return;
    }
    let Some((_, group_layout, _)) = r.sky_dome.shell_parts() else {
        return;
    };
    if r.cloud_shell.gpu.is_none() {
        let source = format!(
            "{}\n{}\n{}\n{SHELL}",
            sky_dome::PBR,
            sky_dome::SKY,
            sky_dome::BUILTIN_SCENE
        );
        let module = r
            .shared
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("cloud shell"),
                source: wgpu::ShaderSource::Wgsl(source.as_str().into()),
            });
        r.cloud_shell.gpu = Some(ShellGpu {
            module,
            stereo_module: multiview::LazyModule::new(&source, "cloud shell (stereo)"),
            full: [OnceLock::new(), OnceLock::new()],
            stereo: OnceLock::new(),
            half: None,
        });
    }
    r.cloud_shell.active = true;
    // The largest half-size world image: render scale shrinks screen views (not shots).
    let size = views
        .iter()
        .enumerate()
        .filter(|(i, _)| window != Some(*i))
        .map(|(i, (_, t))| match post.scaled.filter(|_| i < ui_views) {
            Some(s) => super::ambient_occlusion::half(s.internal((t.width, t.height))),
            None => super::ambient_occlusion::half((t.width, t.height)),
        })
        .reduce(|a, b| (a.0.max(b.0), a.1.max(b.1)));
    let (true, false, Some(size)) = (frame.cloud_half, post.capture, size) else {
        return;
    };
    let device = &r.shared.device;
    let Some(gpu) = r.cloud_shell.gpu.as_mut() else {
        return;
    };
    let ShellGpu { module, half, .. } = gpu;
    let half = half.get_or_insert_with(|| {
        let layout = r.sky_dome.shell_parts().map(|p| p.0);
        HalfGpu::new(device, &r.shared, layout, group_layout, module)
    });
    if half.images.as_ref().is_none_or(|i| i.size != size) {
        half.images = Some(Images::new(device, &half.group_layout, &half.sampler, size));
    }
    r.cloud_shell.half = true;
}

impl HalfGpu {
    fn new(
        device: &wgpu::Device,
        shared: &super::shared::Shared,
        sky_layout: Option<&wgpu::PipelineLayout>,
        sky_group_layout: &wgpu::BindGroupLayout,
        module: &wgpu::ShaderModule,
    ) -> Self {
        let group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cloud shell (half)"),
            entries: &[
                texture_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                sampler_entry(2),
            ],
        });
        let compose_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cloud shell (compose)"),
            bind_group_layouts: &[
                Some(&shared.view_layout),
                Some(&shared.lights_layout),
                Some(sky_group_layout),
                Some(&group_layout),
            ],
            immediate_size: 0,
        });
        let targets = [
            Some(wgpu::ColorTargetState {
                format: HALF_COLOR,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            }),
            Some(wgpu::ColorTargetState {
                format: HALF_DEPTH,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            }),
        ];
        let look = shared.pipes.render(&wgpu::RenderPipelineDescriptor {
            label: Some("cloud shell (half)"),
            layout: sky_layout,
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs_sky"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some("fs_cloud_half"),
                compilation_options: Default::default(),
                targets: &targets,
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cloud shell (half)"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            group_layout,
            compose_layout,
            look,
            compose: [OnceLock::new(), OnceLock::new()],
            sampler,
            images: None,
        }
    }
}

impl Images {
    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        size: (u32, u32),
    ) -> Self {
        let image = |label: &str, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let color = image("cloud shell colour", HALF_COLOR);
        let depth = image("cloud shell depth", HALF_DEPTH);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud shell (half)"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&color),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&depth),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        Self {
            size,
            color,
            depth,
            group,
        }
    }
}

/// Whether a frame draws the shell at half resolution: single-pass stereo steps aside then,
/// since each eye needs its own half-size image first.
pub(super) fn needs_two_passes(r: &Renderer) -> bool {
    r.cloud_shell.active && r.cloud_shell.half
}

/// Records the half-size look of one view (world slot `offset`) before its world pass.
pub(super) fn draw_half(
    r: &Renderer,
    encoder: &mut wgpu::CommandEncoder,
    offset: u32,
    stats: &mut RenderStats,
) {
    let shell = &r.cloud_shell;
    let (true, true) = (shell.active, shell.half) else {
        return;
    };
    let Some((half, images)) = shell
        .gpu
        .as_ref()
        .and_then(|g| g.half.as_ref())
        .and_then(|h| Some((h, h.images.as_ref()?)))
    else {
        return;
    };
    let Some((_, _, sky_group)) = r.sky_dome.shell_parts() else {
        return;
    };
    let attachment = |view, clear| {
        Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(clear),
                store: wgpu::StoreOp::Store,
            },
        })
    };
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("cloud shell (half)"),
        color_attachments: &[
            attachment(&images.color, wgpu::Color::TRANSPARENT),
            attachment(&images.depth, wgpu::Color::WHITE),
        ],
        depth_stencil_attachment: None,
        timestamp_writes: r.pass_timer.as_ref().and_then(|t| t.writes("cloud shell (half)")),
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(&half.look);
    pass.set_bind_group(0, &r.shared.view_group, &[offset]);
    pass.set_bind_group(1, &r.lighting.group, &[]);
    pass.set_bind_group(2, sky_group, &[]);
    pass.draw(0..3, 0..1);
    stats.draw_calls += 1;
}

/// Draws the shell into a view's world pass, after the sky.
pub(super) fn draw(
    r: &Renderer,
    _plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &At,
    stats: &mut RenderStats,
) {
    let shell = &r.cloud_shell;
    if !shell.active {
        return;
    }
    let (Some(gpu), Some((layout, _, sky_group))) = (shell.gpu.as_ref(), r.sky_dome.shell_parts()) else {
        return;
    };
    let stereo = at.target == variants::STEREO;
    let half = gpu
        .half
        .as_ref()
        .filter(|_| shell.half && !stereo)
        .and_then(|h| Some((h, h.images.as_ref()?)));
    let target = at.target.min(1);
    let format = [r.color_format, crate::post::HDR_FORMAT][target];
    let pipeline = match (half, stereo) {
        (Some((h, _)), _) => h.compose[target].get_or_init(|| {
            pipeline(
                r,
                &h.compose_layout,
                &gpu.module,
                (format, None),
                ("fs_cloud_compose", true),
            )
        }),
        (None, true) => gpu.stereo.get_or_init(|| {
            let module = gpu.stereo_module.get(&r.shared.device);
            pipeline(
                r,
                layout,
                module,
                (r.color_format, multiview::MASK),
                ("fs_cloud_shell", false),
            )
        }),
        (None, false) => gpu.full[target]
            .get_or_init(|| pipeline(r, layout, &gpu.module, (format, None), ("fs_cloud_shell", false))),
    };
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, at.group, &[at.offset]);
    pass.set_bind_group(1, &r.lighting.group, &[]);
    pass.set_bind_group(2, sky_group, &[]);
    if let Some((_, images)) = half {
        pass.set_bind_group(3, &images.group, &[]);
    }
    pass.draw(0..3, 0..1);
    stats.draw_calls += 1;
}

/// A pipeline that lays the look over a view: depth-tested against what the view drew, not
/// written; blended as straight alpha, or premultiplied for the half-size image.
fn pipeline(
    r: &Renderer,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    (format, multiview_mask): (wgpu::TextureFormat, Option<std::num::NonZeroU32>),
    (fragment, premultiplied): (&str, bool),
) -> wgpu::RenderPipeline {
    let color = wgpu::BlendComponent {
        src_factor: if premultiplied {
            wgpu::BlendFactor::One
        } else {
            wgpu::BlendFactor::SrcAlpha
        },
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    };
    let alpha = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    };
    r.shared.pipes.render(&wgpu::RenderPipelineDescriptor {
        label: Some("cloud shell"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_sky"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(super::depth_stencil(false)),
        multisample: wgpu::MultisampleState {
            count: r.sample_count,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState { color, alpha }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask,
        cache: None,
    })
}
