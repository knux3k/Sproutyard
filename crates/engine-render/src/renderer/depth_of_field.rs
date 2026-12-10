//! Depth of field (REN-6, decision 0390): the pass that turns a view's scene light into the
//! HDR image that bloom, auto exposure and the effects read. The world is drawn into this
//! pass's own image and a depth it can read (or, with a post shader, into the shader's, which
//! then writes this pass's image); three full-screen passes (`shaders/depth_of_field.wgsl`)
//! blur it by distance into the HDR image.
//!
//! [`DepthOfField`] owns the pipelines and, per world image size, the images and bind groups
//! ([`Targets`]); views of one size (two eyes) share them, as with bloom's targets, because
//! views are recorded one after the other and each finishes with them before the next. A
//! frame without `DepthOfField` owns no images.

use super::post_chain::PostPlan;
use super::shared::{Shared, sampler_entry, texture_entry, uniform_entry};
use super::{RenderStats, Renderer};
use crate::extract::FrameData;
use crate::post::HDR_FORMAT;
use bytemuck::{Pod, Zeroable};
use std::collections::BTreeMap;

/// Settings of one image size: what `LensU` holds in the shader.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, PartialEq)]
struct LensUniform {
    /// Focus distance (m), aperture and max blur in pixels of this image, unused.
    lens: [f32; 4],
    /// Width, height, 1 / width, 1 / height.
    size: [f32; 4],
}

fn lens_uniform(d: &engine_core::depth_of_field::DepthOfField, (w, h): (u32, u32)) -> LensUniform {
    // The resource is in pixels of a 1080-row image: the same look at every image height.
    let scale = h as f32 / 1080.0;
    LensUniform {
        lens: [d.focus_distance, d.aperture * scale, d.max_blur * scale, 0.0],
        size: [w as f32, h as f32, 1.0 / w as f32, 1.0 / h as f32],
    }
}

/// The pass's GPU state. Pipelines are made on the first frame with depth of field.
pub(super) struct DepthOfField {
    gpu: Option<Gpu>,
}

struct Gpu {
    layout: wgpu::BindGroupLayout,
    prepare: wgpu::RenderPipeline,
    gather: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    /// Fills the bindings a pass does not read (1x1, never sampled).
    stand_in: wgpu::TextureView,
    sample_count: u32,
    targets: BTreeMap<(u32, u32), Targets>,
}

/// The images of one world image size.
pub(super) struct Targets {
    /// Multisampled scene light when the renderer multisamples (resolved into `scene`).
    msaa: Option<wgpu::TextureView>,
    /// The scene light the pass reads.
    scene: wgpu::TextureView,
    /// The world's depth, readable; the view's passes use it in place of the target's depth.
    depth: wgpu::TextureView,
    /// Half size: colour and signed blur, then the far and near fields.
    half: wgpu::TextureView,
    far: wgpu::TextureView,
    near: wgpu::TextureView,
    uniform: wgpu::Buffer,
    written: Option<LensUniform>,
    /// Groups of the three passes, reading this size's own depth.
    groups: [wgpu::BindGroup; 3],
    used: bool,
}

impl Targets {
    /// Where the world of a view goes: colour, its resolve target, and the depth.
    pub fn world(&self) -> (&wgpu::TextureView, Option<&wgpu::TextureView>, &wgpu::TextureView) {
        match &self.msaa {
            Some(m) => (m, Some(&self.scene), &self.depth),
            None => (&self.scene, None, &self.depth),
        }
    }

    /// The image a post shader writes when depth of field follows it.
    pub fn scene(&self) -> &wgpu::TextureView {
        &self.scene
    }
}

impl DepthOfField {
    pub fn new() -> Self {
        Self { gpu: None }
    }

    /// The images of a world image size, when this frame has depth of field.
    pub fn targets(&self, size: (u32, u32)) -> Option<&Targets> {
        self.gpu.as_ref()?.targets.get(&size)
    }
}

fn image(
    device: &wgpu::Device,
    label: &str,
    (w, h): (u32, u32),
    format: wgpu::TextureFormat,
    samples: u32,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: w.max(1),
                height: h.max(1),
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

/// The half-size image a world image of `size` pixels gets (rounded up, at least 1).
fn half((w, h): (u32, u32)) -> (u32, u32) {
    (w.div_ceil(2).max(1), h.div_ceil(2).max(1))
}

/// Sizes the images for this frame's world image sizes and writes their settings, or frees
/// them when the frame has no depth of field. `sizes` are the world image sizes of the
/// frame's views (the HDR path's sizes).
pub(super) fn prepare(r: &mut Renderer, frame: &FrameData, plan: &PostPlan, sizes: &[(u32, u32)]) {
    let Some(d) = frame.depth_of_field.filter(|_| plan.dof) else {
        if !plan.capture {
            // A probe capture keeps the views' images for the next frame.
            if let Some(g) = r.dof.gpu.as_mut() {
                g.targets.clear();
            }
        }
        return;
    };
    let shared = &r.shared;
    let gpu = r.dof.gpu.get_or_insert_with(|| Gpu::new(shared, r.sample_count));
    for t in gpu.targets.values_mut() {
        t.used = false;
    }
    for &size in sizes {
        let t = match gpu.targets.entry(size) {
            std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::btree_map::Entry::Vacant(e) => {
                let t = Targets::new(
                    &shared.device,
                    (&gpu.layout, &gpu.sampler, &gpu.stand_in),
                    gpu.sample_count,
                    size,
                );
                e.insert(t)
            }
        };
        t.used = true;
        let u = lens_uniform(&d, size);
        if t.written != Some(u) {
            shared.queue.write_buffer(&t.uniform, 0, bytemuck::bytes_of(&u));
            t.written = Some(u);
        }
    }
    gpu.targets.retain(|_, t| t.used);
}

/// The sources a pass group binds: depth, then the three textures.
struct Sources<'a> {
    depth: &'a wgpu::TextureView,
    a: &'a wgpu::TextureView,
    b: &'a wgpu::TextureView,
    c: &'a wgpu::TextureView,
}

fn group(
    device: &wgpu::Device,
    (layout, sampler): (&wgpu::BindGroupLayout, &wgpu::Sampler),
    uniform: &wgpu::Buffer,
    s: Sources,
) -> wgpu::BindGroup {
    let tex = |binding, view| wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    };
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("depth of field"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            },
            tex(1, s.depth),
            tex(2, s.a),
            tex(3, s.b),
            tex(4, s.c),
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

impl Targets {
    fn new(
        device: &wgpu::Device,
        (layout, sampler, stand_in): (&wgpu::BindGroupLayout, &wgpu::Sampler, &wgpu::TextureView),
        samples: u32,
        size: (u32, u32),
    ) -> Self {
        let scene = image(device, "depth of field scene", size, HDR_FORMAT, 1);
        let msaa =
            (samples > 1).then(|| image(device, "depth of field scene msaa", size, HDR_FORMAT, samples));
        let depth = image(device, "depth of field depth", size, super::DEPTH_FORMAT, samples);
        let h = half(size);
        let half = image(device, "depth of field half", h, HDR_FORMAT, 1);
        let far = image(device, "depth of field far", h, HDR_FORMAT, 1);
        let near = image(device, "depth of field near", h, HDR_FORMAT, 1);
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("depth of field"),
            size: size_of::<LensUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let groups = [
            pass_group(
                device,
                (layout, sampler, stand_in),
                &uniform,
                Pass::Prepare,
                (&depth, &scene, &half, &far, &near),
            ),
            pass_group(
                device,
                (layout, sampler, stand_in),
                &uniform,
                Pass::Gather,
                (&depth, &scene, &half, &far, &near),
            ),
            pass_group(
                device,
                (layout, sampler, stand_in),
                &uniform,
                Pass::Composite,
                (&depth, &scene, &half, &far, &near),
            ),
        ];
        Self {
            msaa,
            scene,
            depth,
            half,
            far,
            near,
            uniform,
            written: None,
            groups,
            used: true,
        }
    }
}

#[derive(Clone, Copy)]
enum Pass {
    Prepare,
    Gather,
    Composite,
}

/// The group of one pass. A pass never binds an image it writes: the stand-in fills those.
fn pass_group(
    device: &wgpu::Device,
    (layout, sampler, stand_in): (&wgpu::BindGroupLayout, &wgpu::Sampler, &wgpu::TextureView),
    uniform: &wgpu::Buffer,
    pass: Pass,
    (depth, scene, half, far, near): (
        &wgpu::TextureView,
        &wgpu::TextureView,
        &wgpu::TextureView,
        &wgpu::TextureView,
        &wgpu::TextureView,
    ),
) -> wgpu::BindGroup {
    let (a, b, c) = match pass {
        Pass::Prepare => (scene, stand_in, stand_in),
        Pass::Gather => (half, stand_in, stand_in),
        Pass::Composite => (scene, far, near),
    };
    group(device, (layout, sampler), uniform, Sources { depth, a, b, c })
}

impl Gpu {
    fn new(shared: &Shared, sample_count: u32) -> Self {
        let device = &shared.device;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("depth of field"),
            entries: &[
                uniform_entry(
                    0,
                    wgpu::ShaderStages::FRAGMENT,
                    false,
                    size_of::<LensUniform>() as u64,
                ),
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
                texture_entry(2),
                texture_entry(3),
                texture_entry(4),
                sampler_entry(5),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("depth of field"),
            bind_group_layouts: &[Some(&shared.view_layout), Some(&layout)],
            immediate_size: 0,
        });
        let depth_type = if sample_count > 1 {
            "texture_depth_multisampled_2d"
        } else {
            "texture_depth_2d"
        };
        let source = include_str!("../shaders/depth_of_field.wgsl").replace("DEPTH_TYPE", depth_type);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("depth of field"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let target = Some(wgpu::ColorTargetState {
            format: HDR_FORMAT,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        });
        let full = |entry: &str, targets: &[Option<wgpu::ColorTargetState>]| {
            shared.pipes.render(&wgpu::RenderPipelineDescriptor {
                label: Some("depth of field"),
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
                    targets,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("depth of field"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            prepare: full("fs_prepare", std::slice::from_ref(&target)),
            gather: full("fs_gather", &[target.clone(), target.clone()]),
            composite: full("fs_composite", std::slice::from_ref(&target)),
            layout,
            sampler,
            stand_in: image(device, "depth of field (unused)", (1, 1), HDR_FORMAT, 1),
            sample_count,
            targets: BTreeMap::new(),
        }
    }
}

/// Records the depth of field of one view (world slot `offset`) after its world: the scene
/// light of size `size` into `out`, the view's HDR image. `shader_depth` is the depth a post
/// shader's frame drew the world with, when one ran (it wrote this pass's scene image).
pub(super) fn draw(
    r: &Renderer,
    encoder: &mut wgpu::CommandEncoder,
    (offset, size): (u32, (u32, u32)),
    (shader_depth, out): (Option<&wgpu::TextureView>, &wgpu::TextureView),
    stats: &mut RenderStats,
) {
    let Some((gpu, t)) = r.dof.gpu.as_ref().and_then(|g| Some((g, g.targets.get(&size)?))) else {
        return;
    };
    // With a post shader the world's depth is the shader's: groups reading it, made for this
    // frame only (a post shader with depth of field is rare; the usual case is cached).
    let made: Option<[wgpu::BindGroup; 3]> = shader_depth.map(|depth| {
        let images = (depth, &t.scene, &t.half, &t.far, &t.near);
        let parts = (&gpu.layout, &gpu.sampler, &gpu.stand_in);
        let device = &r.shared.device;
        [
            pass_group(device, parts, &t.uniform, Pass::Prepare, images),
            pass_group(device, parts, &t.uniform, Pass::Gather, images),
            pass_group(device, parts, &t.uniform, Pass::Composite, images),
        ]
    });
    let groups = made.as_ref().unwrap_or(&t.groups);
    let timer = |label| r.pass_timer.as_ref().and_then(|p| p.writes(label));
    let passes: [(
        &str,
        &wgpu::RenderPipeline,
        &wgpu::BindGroup,
        &[&wgpu::TextureView],
    ); 3] = [
        ("depth of field prepare", &gpu.prepare, &groups[0], &[&t.half]),
        (
            "depth of field gather",
            &gpu.gather,
            &groups[1],
            &[&t.far, &t.near],
        ),
        ("depth of field", &gpu.composite, &groups[2], &[out]),
    ];
    for (label, pipeline, group, targets) in passes {
        let attachments: Vec<Option<wgpu::RenderPassColorAttachment>> = targets
            .iter()
            .map(|view| {
                Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        // Every pixel is written.
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })
            })
            .collect();
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &attachments,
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
    fn lens_pixels_follow_the_image_height() {
        let d = engine_core::depth_of_field::DepthOfField {
            focus_distance: 3.0,
            aperture: 8.0,
            max_blur: 16.0,
        };
        let full = lens_uniform(&d, (1920, 1080));
        assert_eq!(full.lens, [3.0, 8.0, 16.0, 0.0]);
        let small = lens_uniform(&d, (640, 360));
        assert_eq!(small.lens[1], 8.0 / 3.0);
        assert_eq!(small.size, [640.0, 360.0, 1.0 / 640.0, 1.0 / 360.0]);
        assert_eq!(half((641, 361)), (321, 181));
    }
}
