//! Image cards for far crowd copies (decision 0469).
//!
//! When a bake with a card layout (`engine_assets::crowd::card_atlas`) is first drawn and its
//! model is loaded, `draw_atlas` draws the model into an atlas: every atlas frame of every clip
//! seen from every direction, one cell each, with an orthographic camera. Two images: base
//! colour with coverage, and the normal seen from the cell's camera with depth and surface
//! (metallic, roughness). One draw per mesh part fills every cell (instances are cells; the
//! vertex stage moves each into its cell), reading the same pose image as the crowd draws.
//! Every frame after, `draw_cards` draws each far copy as two triangles (`crowd_card.wgsl`)
//! that pick the cell nearest the camera's direction and blend the two frames around the
//! copy's clip time; the normal and depth rebuild the surface point, so the card is lit by the
//! same lighting code as the meshes.
//!
//! Ownership: `CardPass` (a field of `Crowds`) owns the atlas pipeline, the card pipelines, the
//! card group layout and the sampler; `GpuCards` (a field of the bake on the GPU) owns its two
//! images and the bind group over them. The atlas is drawn once and never read back by the
//! CPU; its depth image lives only while it is drawn.

use super::crowd::{self, CROWD_ATTRS, CrowdInstance, CrowdPass, GpuBake, PART_STRIDE, bind_part, buffers};
use super::shared::{Shared, ViewUniform};
use super::{RenderStats, Renderer, variants};
use bytemuck::{Pod, Zeroable};
use engine_assets::crowd::CardAtlas;
use wgpu::util::DeviceExt;

/// Formats of the atlas's two images. Base colour is stored as sRGB so dark colours keep
/// their steps in 8 bits; the normal image holds plain numbers.
const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DATA_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// The card uniform (matches `CardU` in `crowd_card.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CardUniform {
    /// Half width, bottom, top (model units), directions.
    shape: [f32; 4],
    /// Cells across a row, one cell's width and height as a share of the atlas, elevations.
    grid: [f32; 4],
    /// The elevations in radians (unused ones repeat the last).
    tilts: [f32; 4],
}

/// A bake's drawn atlas.
pub(crate) struct GpuCards {
    /// The two images, kept with the group that reads them.
    _images: [wgpu::Texture; 2],
    /// Group 3 of the card pipelines: both images, the sampler and the card uniform.
    group: wgpu::BindGroup,
}

/// The atlas and card pipelines, made when the first atlas is drawn.
pub(crate) struct CardPass {
    atlas: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    lit: variants::VariantPipelines,
    sampler: wgpu::Sampler,
}

impl CardPass {
    pub(super) fn new(
        shared: &Shared,
        crowd: &CrowdPass,
        color_format: wgpu::TextureFormat,
        sample_count: u32,
    ) -> Self {
        let device = &shared.device;
        let atlas = atlas_pipeline(shared, crowd);
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty,
            count: None,
        };
        let image = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("crowd cards"),
            entries: &[
                entry(0, image),
                entry(1, image),
                entry(2, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
                entry(
                    3,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: std::num::NonZeroU64::new(size_of::<CardUniform>() as u64),
                    },
                ),
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("crowd cards"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let lit = card_pipelines(shared, &layout, color_format, sample_count);
        Self {
            atlas,
            layout,
            lit,
            sampler,
        }
    }
}

/// The pipeline that draws atlas cells: groups view, none, material, pose image; two targets.
fn atlas_pipeline(shared: &Shared, crowd: &CrowdPass) -> wgpu::RenderPipeline {
    let layout = shared
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("crowd atlas"),
            bind_group_layouts: &[
                Some(&shared.view_layout),
                None,
                Some(&shared.material_layout),
                Some(&crowd.layout),
            ],
            immediate_size: 0,
        });
    let mesh_attrs = super::MESH_ATTRS;
    let target = |format| {
        Some(wgpu::ColorTargetState {
            format,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        })
    };
    shared.pipes.render(&wgpu::RenderPipelineDescriptor {
        label: Some("crowd atlas"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &crowd.shader,
            entry_point: Some("vs_crowd_atlas"),
            compilation_options: Default::default(),
            buffers: &buffers(&mesh_attrs),
        },
        // Both faces: the fragment stage turns a back face's normal toward the camera.
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &crowd.shader,
            entry_point: Some("fs_crowd_atlas"),
            compilation_options: Default::default(),
            targets: &[target(COLOR_FORMAT), target(DATA_FORMAT)],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Lit card pipelines per target: groups view, lights, material (the plain one), cards.
fn card_pipelines(
    shared: &Shared,
    cards: &wgpu::BindGroupLayout,
    color_format: wgpu::TextureFormat,
    sample_count: u32,
) -> variants::VariantPipelines {
    let device = &shared.device;
    let source = [
        include_str!("../shaders/pbr.wgsl"),
        include_str!("../shaders/crowd_card.wgsl"),
    ]
    .join("\n");
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("crowd cards"),
        source: wgpu::ShaderSource::Wgsl(source.as_str().into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("crowd cards"),
        bind_group_layouts: &[
            Some(&shared.view_layout),
            Some(&shared.lights_layout),
            Some(&shared.material_layout),
            Some(cards),
        ],
        immediate_size: 0,
    });
    let multisample = wgpu::MultisampleState {
        count: sample_count,
        mask: !0,
        alpha_to_coverage_enabled: false,
    };
    // The lazy builder keeps its own maker handle (a shared counter, not a copy of state).
    let dev = shared.pipes.clone();
    let stereo = super::multiview::LazyModule::new(&source, "crowd cards (stereo)");
    let formats = [color_format, crate::post::HDR_FORMAT, color_format];
    // Only the plain variant is ever asked for: cards are opaque and face the camera.
    variants::VariantPipelines::new(Box::new(move |_variant, target| {
        let module = if target == variants::STEREO {
            stereo.get(&dev.device)
        } else {
            &shader
        };
        dev.render(&wgpu::RenderPipelineDescriptor {
            label: Some("crowd cards"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs_crowd_card"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<CrowdInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &CROWD_ATTRS,
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: Some(super::depth_stencil(true)),
            multisample,
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some("fs_crowd_card"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: formats[target],
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: super::multiview::mask(target),
            cache: None,
        })
    }))
}

/// The orthographic view of cell (0, 0): model x from `-radius` to `radius` across the cell,
/// y from `top` down to `bottom`, depth 0 at `z = radius` (nearest the camera, which looks
/// down -Z) to 1 at `-radius`. The vertex stage moves each cell into place.
fn cell_view(plan: &CardAtlas) -> glam::Mat4 {
    let (w, h) = (plan.size[0] as f32, plan.size[1] as f32);
    let (cw, ch) = (plan.cell[0] as f32, plan.cell[1] as f32);
    let r = plan.radius;
    let ax = cw / (w * r);
    let ay = 2.0 * ch / (h * (plan.top - plan.bottom));
    glam::Mat4::from_cols(
        glam::Vec4::new(ax, 0.0, 0.0, 0.0),
        glam::Vec4::new(0.0, ay, 0.0, 0.0),
        glam::Vec4::new(0.0, 0.0, -0.5 / r, 0.0),
        glam::Vec4::new(cw / w - 1.0, 1.0 - ay * plan.top, 0.5, 1.0),
    )
}

/// One instance per cell: the copy at the origin turned so the camera sees it from the cell's
/// direction and elevation, posed at the cell's frame, with the cell's top-left pixel. Seen
/// from above means standing the copy on an up tilted toward the camera (+Z); `CardAtlas::tilt`
/// shrinks and moves it so the tilted copy stays inside the cell's box.
fn cell_instances(bake: &GpuBake, plan: &CardAtlas) -> Vec<CrowdInstance> {
    let slots = bake.bake.slots();
    let step = std::f32::consts::TAU / plan.directions as f32;
    let tilts: Vec<([f32; 3], [i16; 4])> = engine_assets::crowd::CARD_ELEVATIONS
        .iter()
        .take(plan.elevations as usize)
        .map(|&deg| {
            let (s, c) = deg.to_radians().sin_cos();
            let up = engine_core::spatial::Vec3 { x: 0.0, y: c, z: s };
            (plan.tilt(deg), crowd::packed_up(up))
        })
        .collect();
    let mut out = Vec::with_capacity(plan.cells() as usize);
    for (clip, (&first, &frames)) in plan.clip_first.iter().zip(&plan.clip_frames).enumerate() {
        for frame in 0..frames {
            let t = plan.frame_time(&bake.bake, clip, frame);
            let (f0, f1, k) = bake.bake.frames_at(clip, t);
            for (e, &([scale, lift, shift], up)) in tilts.iter().enumerate() {
                for d in 0..plan.directions {
                    let cell = ((first + frame) * plan.elevations + e as u32) * plan.directions + d;
                    let [x, y] = plan.cell_corner(cell);
                    // Seen from angle `d * step` about up means turning the copy the other way.
                    out.push(CrowdInstance {
                        place: [0.0, lift, shift, scale],
                        motion: [-(d as f32) * step, k, 0.0, 0.0],
                        frames: [f0 * slots, f1 * slots, x, y],
                        tint: [255; 4],
                        up,
                    });
                }
            }
        }
    }
    out
}

/// Draws the atlas of `bake` (whose plan is set) with `model`'s parts and materials; `None`
/// when it has no plan or no part draws.
pub(super) fn draw_atlas(
    shared: &Shared,
    pass: &CardPass,
    bake: &GpuBake,
    model: &super::GpuModel,
) -> Option<GpuCards> {
    let plan = bake.plan.as_ref()?;
    let device = &shared.device;
    let extent = wgpu::Extent3d {
        width: plan.size[0],
        height: plan.size[1],
        depth_or_array_layers: 1,
    };
    let image = |label, format, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    };
    let sampled = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    let color = image("crowd card colour", COLOR_FORMAT, sampled);
    let data = image("crowd card normal", DATA_FORMAT, sampled);
    let depth = image(
        "crowd card depth",
        DEPTH_FORMAT,
        wgpu::TextureUsages::RENDER_ATTACHMENT,
    );
    let views = [&color, &data, &depth].map(|t| t.create_view(&Default::default()));

    let mut view = ViewUniform::of(cell_view(plan), 0.0);
    let (w, h) = (plan.size[0] as f32, plan.size[1] as f32);
    view.viewport = [w, h, 1.0 / w, 1.0 / h];
    let view_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("crowd atlas view"),
        contents: bytemuck::bytes_of(&view),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let view_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("crowd atlas view"),
        layout: &shared.view_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: view_buffer.as_entire_binding(),
        }],
    });
    let cells = cell_instances(bake, plan);
    let instances = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("crowd atlas cells"),
        contents: bytemuck::cast_slice(&cells),
        usage: wgpu::BufferUsages::VERTEX,
    });
    // The part uniforms hold the materials and first slots the cells are drawn with.
    crowd::write_part_uniforms(&shared.queue, bake, model);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("crowd atlas"),
    });
    let mut drawn = 0;
    {
        let clear = |view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })
        };
        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("crowd atlas"),
            color_attachments: &[clear(&views[0]), clear(&views[1])],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &views[2],
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rp.set_pipeline(&pass.atlas);
        rp.set_bind_group(0, &view_group, &[0]);
        rp.set_vertex_buffer(1, instances.slice(..));
        for (pi, cp) in bake.parts.iter().enumerate() {
            if cp.slot.is_none() {
                continue;
            }
            let Some(b) = bind_part(bake, model, pi, 0) else {
                continue;
            };
            rp.set_bind_group(2, b.material, &[]);
            rp.set_bind_group(3, b.group, &[(pi as u64 * PART_STRIDE) as u32]);
            rp.set_vertex_buffer(0, b.part.vertices.slice(..));
            rp.set_vertex_buffer(2, b.skin.slice(..));
            rp.set_index_buffer(b.indices.0.slice(..), wgpu::IndexFormat::Uint32);
            rp.draw_indexed(0..b.indices.1, 0, 0..cells.len() as u32);
            drawn += 1;
        }
    }
    if drawn == 0 {
        return None;
    }
    shared.queue.submit([encoder.finish()]);

    let mut tilts = [0.0f32; 4];
    for (i, t) in tilts.iter_mut().enumerate() {
        let e = i.min(plan.elevations.saturating_sub(1) as usize);
        *t = engine_assets::crowd::CARD_ELEVATIONS
            .get(e)
            .copied()
            .unwrap_or(0.0)
            .to_radians();
    }
    let uniform = CardUniform {
        shape: [plan.radius, plan.bottom, plan.top, plan.directions as f32],
        grid: [
            plan.columns as f32,
            plan.cell[0] as f32 / w,
            plan.cell[1] as f32 / h,
            plan.elevations as f32,
        ],
        tilts,
    };
    let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("crowd cards"),
        contents: bytemuck::bytes_of(&uniform),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("crowd cards"),
        layout: &pass.layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&views[0]),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&views[1]),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&pass.sampler),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: uniform.as_entire_binding(),
            },
        ],
    });
    Some(GpuCards {
        _images: [color, data],
        group,
    })
}

/// Every crowd's cards of the frame, lit, into a view (groups 0 and 1 already set; the crowd
/// instances in `instances`).
pub(super) fn draw_cards(
    r: &Renderer,
    pass_gpu: &CardPass,
    pass: &mut wgpu::RenderPass,
    target: usize,
    instances: &wgpu::Buffer,
    stats: &mut RenderStats,
) {
    let mut runs = crowd::card_runs(&r.crowds).peekable();
    if runs.peek().is_none() {
        return;
    }
    pass.set_pipeline(pass_gpu.lit.get(0, target));
    pass.set_bind_group(2, &r.plain_material, &[]);
    pass.set_vertex_buffer(0, instances.slice(..));
    for (cards, range) in runs {
        pass.set_bind_group(3, &cards.group, &[]);
        pass.draw(0..4, range);
        stats.draw_calls += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cell_view_maps_the_card_onto_cell_zero() {
        let plan = CardAtlas {
            directions: 8,
            elevations: 1,
            clip_first: vec![0],
            clip_frames: vec![8],
            cell: [32, 64],
            columns: 8,
            size: [256, 512],
            radius: 0.5,
            bottom: -0.1,
            top: 1.9,
        };
        let m = cell_view(&plan);
        let px = |p: glam::Vec3| {
            let c = m * p.extend(1.0);
            // Pixel coordinates in the atlas (y down) and depth.
            ((c.x + 1.0) * 128.0, (1.0 - c.y) * 256.0, c.z)
        };
        let (x, y, z) = px(glam::Vec3::new(-0.5, 1.9, 0.5));
        assert!(x.abs() < 1e-4 && y.abs() < 1e-4 && z.abs() < 1e-6, "{x} {y} {z}");
        let (x, y, z) = px(glam::Vec3::new(0.5, -0.1, -0.5));
        assert!(
            (x - 32.0).abs() < 1e-3 && (y - 64.0).abs() < 1e-3 && (z - 1.0).abs() < 1e-6,
            "{x} {y} {z}"
        );
    }
}
