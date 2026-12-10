//! Ambient occlusion on screen (REN-4, decisions 0386 and 0387), the pass that runs before a
//! view's world: the opaque models' depth at half resolution, the occlusion from it, and a
//! blur that keeps edges (`shaders/ambient_occlusion.wgsl`). The lit shader then reads the
//! result through binding 13 of the lights group and darkens ambient, sky and environment
//! light with it, nothing else.
//!
//! Why its own depth pass: the view's depth is multisampled (4x by default) and, without
//! bloom, never stored. A depth-only pass at a quarter of the pixels costs less than
//! resolving it, works the same at every sample count and in either eye, and keeps the
//! multisampled passes as they are.
//!
//! Every view of a frame is drawn into the same three images, stretched over them: views are
//! recorded one after the other, and each view's world pass reads the images before the next
//! view's occlusion overwrites them. A frame without `AmbientOcclusion` owns no images and
//! binds a 1x1 stand-in the shader never reads.
//!
//! [`Occlusion`] owns the images and pipelines; the bind groups borrow its views.

use super::post_chain::PostPlan;
use super::shared::{Shared, texture_entry, uniform_entry};
use super::{FramePlan, RenderStats, Renderer, Target, View, lights};
use crate::extract::FrameData;

/// Format of the occlusion images: light left, depth key (see the shader).
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;

/// The pass's GPU state. Pipelines are made on the first frame that asks for occlusion.
pub(super) struct Occlusion {
    /// Bound while occlusion is off: a 1x1 image of zeros (never read: the flag is off).
    pub stand_in: wgpu::TextureView,
    gpu: Option<OcclusionGpu>,
}

struct OcclusionGpu {
    /// Depth of static and skinned opaque parts, single-sampled (`vs_shadow`, no bias).
    depth_static: wgpu::RenderPipeline,
    depth_skinned: wgpu::RenderPipeline,
    occlusion: wgpu::RenderPipeline,
    blur_x: wgpu::RenderPipeline,
    blur_y: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    images: Option<Images>,
}

/// The frame's half-size images: depth, then occlusion ping-ponged between `a` and `b`
/// (`a` ends with the result, which the lights group binds).
struct Images {
    size: (u32, u32),
    depth: wgpu::TextureView,
    a: wgpu::TextureView,
    b: wgpu::TextureView,
    /// Group 1 of the occlusion passes, reading `a` or `b` as `src_tex`.
    read_a: wgpu::BindGroup,
    read_b: wgpu::BindGroup,
}

impl Occlusion {
    pub fn new(shared: &Shared) -> Self {
        let stand_in = image(&shared.device, "occlusion (off)", (1, 1), FORMAT);
        Self { stand_in, gpu: None }
    }
}

fn image(
    device: &wgpu::Device,
    label: &str,
    (w, h): (u32, u32),
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: w,
                height: h,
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
}

/// The half-size image a view of `size` pixels gets (rounded up, at least 1).
pub(crate) fn half((w, h): (u32, u32)) -> (u32, u32) {
    (w.div_ceil(2).max(1), h.div_ceil(2).max(1))
}

/// Uniform of the occlusion passes: radius, intensity, samples, blur taps.
fn params(ao: &engine_core::occlusion::AmbientOcclusion) -> [f32; 4] {
    [
        ao.radius,
        ao.intensity,
        ao.quality.samples() as f32,
        ao.quality.blur_taps() as f32,
    ]
}

/// Decides whether the frame's views get occlusion, sizes the images for the largest world
/// image among them and sets the lit shader's flag. Returns whether `draw` runs. Rebuilds
/// the lights group when the image it binds changes (turned on or off, resized).
pub(super) fn prepare(
    r: &mut Renderer,
    frame: &FrameData,
    (views, ui_views, window): (&[(View, &Target)], usize, Option<usize>),
    post: &PostPlan,
    lu: &mut lights::LightsUniform,
) -> bool {
    let ao = frame.ambient_occlusion.filter(|_| !post.capture);
    // The largest half-size world image: render scale shrinks screen views (not shots).
    let size = views
        .iter()
        .enumerate()
        .filter(|(i, _)| window != Some(*i))
        .map(|(i, (_, t))| match post.scaled.filter(|_| i < ui_views) {
            Some(s) => half(s.internal((t.width, t.height))),
            None => half((t.width, t.height)),
        })
        .reduce(|a, b| (a.0.max(b.0), a.1.max(b.1)));
    let (Some(ao), Some(size)) = (ao, size) else {
        if post.capture {
            // A probe capture keeps the views' images for the next frame.
            return false;
        }
        if r.occlusion.gpu.as_mut().and_then(|g| g.images.take()).is_some() {
            r.lighting.occlusion_view = r.occlusion.stand_in.clone();
            r.rebuild_lights_group();
        }
        return false;
    };
    let shared = &r.shared;
    let gpu = r
        .occlusion
        .gpu
        .get_or_insert_with(|| OcclusionGpu::new(shared, &r.skinning.layout));
    shared
        .queue
        .write_buffer(&gpu.uniform, 0, bytemuck::bytes_of(&params(&ao)));
    lu.count[2] |= lights::FLAG_AO;
    if gpu.images.as_ref().is_none_or(|i| i.size != size) {
        let images = Images::new(&shared.device, &gpu.layout, &gpu.uniform, size);
        // A handle to the same image (counted by wgpu): the lights group binds it.
        r.lighting.occlusion_view = images.a.clone();
        gpu.images = Some(images);
        r.rebuild_lights_group();
    }
    true
}

impl OcclusionGpu {
    fn new(shared: &Shared, deform_layout: &wgpu::BindGroupLayout) -> Self {
        let device = &shared.device;
        let pbr_source = include_str!("../shaders/pbr.wgsl");
        let pbr = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pbr (occlusion depth)"),
            source: wgpu::ShaderSource::Wgsl(pbr_source.into()),
        });
        let skinned = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pbr skinned (occlusion depth)"),
            source: wgpu::ShaderSource::Wgsl(crate::skinning::skinned_source(pbr_source).into()),
        });
        // No depth bias (unlike shadow maps): the depth must be where the lit pass draws.
        let depth = super::depth_stencil(true);
        let single = wgpu::MultisampleState::default();
        let back = Some(wgpu::Face::Back);
        let depth_static = super::depth_pipeline(
            &shared.pipes,
            &pbr,
            &shared.view_layout,
            "vs_shadow",
            depth.clone(),
            single,
            (back, None),
        );
        let depth_skinned = crate::skinning::depth_pipeline(
            &shared.pipes,
            &skinned,
            [&shared.view_layout, deform_layout],
            "vs_skinned_shadow",
            depth,
            single,
            (super::MESH_VERTEX_STRIDE, back, None),
        );
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("occlusion"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::FRAGMENT, false, 16),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                texture_entry(2),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("occlusion"),
            bind_group_layouts: &[Some(&shared.view_layout), Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("occlusion"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/ambient_occlusion.wgsl").into()),
        });
        let full = |entry: &str| {
            shared.pipes.render(&wgpu::RenderPipelineDescriptor {
                label: Some("occlusion"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_full"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("occlusion"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            depth_static,
            depth_skinned,
            occlusion: full("fs_occlusion"),
            blur_x: full("fs_blur_x"),
            blur_y: full("fs_blur_y"),
            layout,
            uniform,
            images: None,
        }
    }
}

impl Images {
    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniform: &wgpu::Buffer,
        size: (u32, u32),
    ) -> Self {
        let depth = image(device, "occlusion depth", size, super::DEPTH_FORMAT);
        let a = image(device, "occlusion a", size, FORMAT);
        let b = image(device, "occlusion b", size, FORMAT);
        let group = |src: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("occlusion"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(src),
                    },
                ],
            })
        };
        let read_a = group(&a);
        let read_b = group(&b);
        Self {
            size,
            depth,
            a,
            b,
            read_a,
            read_b,
        }
    }
}

/// Records the occlusion of one view (world slot `offset`, render layers `layers`) before
/// its world pass: the depth pass, the occlusion pass into `a`, and the blur through `b` back
/// into `a`.
pub(super) fn draw(
    r: &Renderer,
    plan: &FramePlan,
    encoder: &mut wgpu::CommandEncoder,
    (offset, layers): (u32, u32),
    stats: &mut RenderStats,
) {
    let Some((gpu, images)) = r
        .occlusion
        .gpu
        .as_ref()
        .filter(|_| plan.occlusion)
        .and_then(|g| Some((g, g.images.as_ref()?)))
    else {
        return;
    };
    let timer = |label| r.pass_timer.as_ref().and_then(|t| t.writes(label));
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("occlusion depth"),
        color_attachments: &[],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: &images.depth,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: timer("occlusion depth"),
        occlusion_query_set: None,
        multiview_mask: None,
    });
    plan.meshes.draw_prepass(
        &mut pass,
        (&gpu.depth_static, &gpu.depth_skinned),
        (&r.shared.view_group, offset, layers),
        stats,
    );
    drop(pass);
    // Occlusion into `a` (`read_b` only fills the group's unused source), blur into `b`,
    // blur back into `a`.
    for (label, pipeline, group, target) in [
        ("occlusion", &gpu.occlusion, &images.read_b, &images.a),
        ("occlusion blur", &gpu.blur_x, &images.read_a, &images.b),
        ("occlusion blur", &gpu.blur_y, &images.read_b, &images.a),
    ] {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    // Every pixel is written.
                    load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: timer(label),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &r.shared.view_group, &[offset]);
        pass.set_bind_group(1, group, &[]);
        pass.draw(0..3, 0..1);
        stats.draw_calls += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_size_rounds_up_and_is_never_empty() {
        assert_eq!(half((1920, 1080)), (960, 540));
        assert_eq!(half((321, 181)), (161, 91));
        assert_eq!(half((0, 1)), (1, 1));
    }
}
