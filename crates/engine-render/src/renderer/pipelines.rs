//! Pipelines shared by several passes (decision 0405): the lit model and sky pipelines
//! (also built by the ray tracing variant) and depth-only pipelines (shadow maps and the
//! depth prepass).

use super::models::{INSTANCE_ATTRS, InstanceData, MESH_ATTRS, MeshVertex};
use super::{DEPTH_FORMAT, multiview, variants};
use crate::pipeline_maker::PipelineMaker;

/// Lit model pipelines (final format, HDR, stereo) and sky pipelines (final format, HDR;
/// stereo on first use).
pub(crate) struct LitPipelines {
    /// Per material variant (decision 0280) and target.
    pub pbr: variants::VariantPipelines,
    pub sky: [wgpu::RenderPipeline; 2],
    sky_stereo: std::sync::OnceLock<wgpu::RenderPipeline>,
    make_sky_stereo: Box<dyn Fn() -> wgpu::RenderPipeline + Send + Sync>,
}

impl LitPipelines {
    /// The sky drawn into both eyes in one pass (decision 0285).
    pub fn sky_stereo(&self) -> &wgpu::RenderPipeline {
        self.sky_stereo.get_or_init(|| (self.make_sky_stereo)())
    }
}

/// A depth-only pipeline for static meshes (view group only) from vertex entry `entry`:
/// shadow maps, or the depth prepass of ray-traced frames (decision 0093).
/// A prepass runs inside a pass with a color attachment, so it names that format and gets
/// an empty fragment shader that writes no color.
pub(crate) fn depth_targets(color: Option<wgpu::TextureFormat>) -> [Option<wgpu::ColorTargetState>; 1] {
    [color.map(|format| wgpu::ColorTargetState {
        format,
        blend: None,
        write_mask: wgpu::ColorWrites::empty(),
    })]
}

pub(crate) fn depth_fragment<'a>(
    shader: &'a wgpu::ShaderModule,
    targets: &'a [Option<wgpu::ColorTargetState>],
) -> wgpu::FragmentState<'a> {
    wgpu::FragmentState {
        module: shader,
        entry_point: Some("fs_depth"),
        compilation_options: Default::default(),
        targets,
    }
}

pub(crate) fn depth_pipeline(
    pipes: &PipelineMaker,
    shader: &wgpu::ShaderModule,
    view_layout: &wgpu::BindGroupLayout,
    entry: &str,
    depth: wgpu::DepthStencilState,
    multisample: wgpu::MultisampleState,
    (cull_mode, color): (Option<wgpu::Face>, Option<wgpu::TextureFormat>),
) -> wgpu::RenderPipeline {
    depth_pipeline_in(
        pipes,
        shader,
        view_layout,
        entry,
        depth,
        multisample,
        (cull_mode, color),
        None,
    )
}

/// [`depth_pipeline`] into `mask`'s layers.
#[allow(clippy::too_many_arguments)]
pub(crate) fn depth_pipeline_in(
    pipes: &PipelineMaker,
    shader: &wgpu::ShaderModule,
    view_layout: &wgpu::BindGroupLayout,
    entry: &str,
    depth: wgpu::DepthStencilState,
    multisample: wgpu::MultisampleState,
    (cull_mode, color): (Option<wgpu::Face>, Option<wgpu::TextureFormat>),
    // `Some` draws both eyes at once (single-pass stereo, decision 0285).
    mask: Option<std::num::NonZeroU32>,
) -> wgpu::RenderPipeline {
    let layout = pipes
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("depth"),
            bind_group_layouts: &[Some(view_layout)],
            immediate_size: 0,
        });
    let mesh_attrs = MESH_ATTRS;
    let targets = depth_targets(color);
    pipes.render(&wgpu::RenderPipelineDescriptor {
        label: Some("depth"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<MeshVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &mesh_attrs,
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<InstanceData>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &INSTANCE_ATTRS,
                }),
            ],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode,
            ..Default::default()
        },
        depth_stencil: Some(depth),
        multisample,
        fragment: color.map(|_| depth_fragment(shader, &targets)),
        multiview_mask: mask,
        cache: None,
    })
}

/// The lit model and sky pipelines from `shader` (the plain PBR shader or its ray tracing
/// variant) and groups view, lights, material.
pub(crate) fn lit_pipelines(
    pipes: &PipelineMaker,
    (shader, source): (&wgpu::ShaderModule, &str),
    [view_layout, lights_layout, material_layout]: [&wgpu::BindGroupLayout; 3],
    color_format: wgpu::TextureFormat,
    multisample: wgpu::MultisampleState,
) -> LitPipelines {
    let device = &pipes.device;
    let depth_stencil = |write: bool| wgpu::DepthStencilState {
        format: DEPTH_FORMAT,
        depth_write_enabled: Some(write),
        depth_compare: Some(wgpu::CompareFunction::LessEqual),
        stencil: wgpu::StencilState::default(),
        bias: wgpu::DepthBiasState::default(),
    };
    let pbr_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("pbr"),
        bind_group_layouts: &[Some(view_layout), Some(lights_layout), Some(material_layout)],
        immediate_size: 0,
    });
    // The lazy builder keeps its own maker handle (a shared counter, not a copy of state).
    let (dev, plain, opaque_depth) = (pipes.clone(), shader.clone(), depth_stencil(true));
    let formats = [color_format, crate::post::HDR_FORMAT, color_format];
    let stereo = multiview::LazyModule::new(source, "pbr (stereo)");
    let pbr = variants::VariantPipelines::new(Box::new(move |variant, target| {
        let (cull_mode, blend, depth) = variants::state(variant, &opaque_depth);
        let (fragment_entry, multisample) = variants::fragment(variant, multisample);
        let module = if target == variants::STEREO {
            stereo.get(&dev.device)
        } else {
            &plain
        };
        let mesh_attrs = MESH_ATTRS;
        dev.render(&wgpu::RenderPipelineDescriptor {
            label: Some("pbr"),
            layout: Some(&pbr_layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<MeshVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &mesh_attrs,
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<InstanceData>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &INSTANCE_ATTRS,
                    }),
                ],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode,
                ..Default::default()
            },
            depth_stencil: Some(depth),
            multisample,
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some(fragment_entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: formats[target],
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: multiview::mask(target),
            cache: None,
        })
    }));
    // Sky background: full-screen triangle at the far plane, depth-tested, not written.
    let sky_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sky"),
        bind_group_layouts: &[Some(view_layout), Some(lights_layout)],
        immediate_size: 0,
    });
    let sky_for = move |pipes: &PipelineMaker,
                        shader: &wgpu::ShaderModule,
                        format: wgpu::TextureFormat,
                        multiview_mask: Option<std::num::NonZeroU32>| {
        pipes.render(&wgpu::RenderPipelineDescriptor {
            label: Some("sky"),
            layout: Some(&sky_layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_sky"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(depth_stencil(false)),
            multisample,
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_sky"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask,
            cache: None,
        })
    };
    let hdr = crate::post::HDR_FORMAT;
    let sky = [
        sky_for(pipes, shader, color_format, None),
        sky_for(pipes, shader, hdr, None),
    ];
    let (dev, sky_stereo_module) = (pipes.clone(), multiview::LazyModule::new(source, "sky (stereo)"));
    let sky_for = sky_for.clone();
    let make_sky_stereo = Box::new(move || {
        sky_for(
            &dev,
            sky_stereo_module.get(&dev.device),
            color_format,
            multiview::MASK,
        )
    });
    LitPipelines {
        pbr,
        sky,
        sky_stereo: std::sync::OnceLock::new(),
        make_sky_stereo,
    }
}
