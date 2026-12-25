//! Image cards for far crowd copies (decision 0469).
//!
//! When a bake with a card layout (`engine_assets::crowd::card_atlas`) is first drawn and its
//! model is loaded, `draw_atlas` draws the model into an atlas: every atlas frame of every clip
//! seen from every direction, one cell each, with an orthographic camera. Two images: base
//! colour with coverage, and the normal seen from the cell's camera with depth and surface
//! (metallic, roughness), and a one-byte image of which part each texel shows (decision 0825). One draw per mesh part fills every cell (instances are cells; the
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
/// The part image: which part each texel shows, plus one (decision 0825), so a card can lay a
/// copy's second colour on the parts its crowd names. One byte a texel. Drawn as an image,
/// then copied into a storage buffer the cards read: the card pipeline is at the device's
/// limit of sampled images in the fragment stage.
const PART_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Uint;

/// Bytes of one part-image row in the buffer: the copy's row alignment.
fn part_row(width: u32) -> u32 {
    width.max(1).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT
}
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// The card uniform (matches `CardU` in `crowd_card.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CardUniform {
    /// Half width, bottom, top (model units), directions.
    shape: [f32; 4],
    /// The level sheet: cells across a row, one cell's width and height as a share of the
    /// sheet, elevations.
    grid: [f32; 4],
    /// The high sheet the same way; unused.
    high: [f32; 4],
    /// The elevations in radians (unused ones repeat the last).
    tilts: [f32; 4],
    /// Per elevation, how its view fits the cell (`CardAtlas::tilt`): scale, lift, shift, unused.
    fits: [[f32; 4]; 4],
    /// The part buffer: bytes per level-sheet row, where the high sheet starts, bytes per
    /// high-sheet row; unused.
    parts: [u32; 4],
}

/// A bake's drawn atlas.
pub(crate) struct GpuCards {
    /// The level sheet's two images (colour, normal) and the high sheet's, and both sheets'
    /// part images in one buffer, kept with the group that reads them.
    _images: [wgpu::Texture; 4],
    _parts: wgpu::Buffer,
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
                entry(4, image),
                entry(5, image),
                entry(
                    6,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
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
            targets: &[target(COLOR_FORMAT), target(DATA_FORMAT), target(PART_FORMAT)],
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

/// The orthographic view of cell (0, 0) of a sheet of `size` pixels with cells of `cell`:
/// model x from `-radius` to `radius` across the cell, y from `top` down to `bottom`, depth 0
/// at `z = radius` (nearest the camera, which looks down -Z) to 1 at `-radius`. The vertex
/// stage moves each cell into place.
fn cell_view(plan: &CardAtlas, cell: [u32; 2], size: [u32; 2]) -> glam::Mat4 {
    let (w, h) = (size[0] as f32, size[1] as f32);
    let (cw, ch) = (cell[0] as f32, cell[1] as f32);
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

/// One instance per cell of each sheet (level, then high): the copy at the origin turned so
/// the camera sees it from the cell's direction and elevation, posed at the cell's frame, with
/// the cell's top-left pixel. Seen from above means standing the copy on an up tilted toward
/// the camera (+Z); `CardAtlas::tilt` shrinks and moves it so it stays inside the cell's box.
fn cell_instances(bake: &GpuBake, plan: &CardAtlas) -> [Vec<CrowdInstance>; 2] {
    let slots = bake.bake.slots();
    let step = std::f32::consts::TAU / plan.directions as f32;
    let tilts: Vec<([f32; 3], [i16; 4])> = engine_assets::crowd::CARD_ELEVATIONS
        .iter()
        .take(plan.elevations as usize)
        .enumerate()
        .map(|(row, &deg)| {
            let (s, c) = deg.to_radians().sin_cos();
            let up = engine_core::spatial::Vec3 { x: 0.0, y: c, z: s };
            (plan.tilt(row), crowd::packed_up(up))
        })
        .collect();
    let high_rows = plan.elevations.saturating_sub(1);
    let mut out = [
        Vec::with_capacity(plan.cells() as usize),
        Vec::with_capacity(plan.high_cells() as usize),
    ];
    for (clip, (&first, &frames)) in plan.clip_first.iter().zip(&plan.clip_frames).enumerate() {
        for frame in 0..frames {
            let t = plan.frame_time(&bake.bake, clip, frame);
            let (f0, f1, k) = bake.bake.frames_at(clip, t);
            let at = first + frame;
            for (e, &([scale, lift, shift], up)) in tilts.iter().enumerate() {
                for d in 0..plan.directions {
                    let ([x, y], sheet) = if e == 0 {
                        (plan.cell_corner(at * plan.directions + d), 0)
                    } else {
                        let row = e as u32 - 1;
                        (plan.high_corner((at * high_rows + row) * plan.directions + d), 1)
                    };
                    // Seen from angle `d * step` about up means turning the copy the other way.
                    out[sheet].push(CrowdInstance {
                        place: [0.0, lift, shift, scale],
                        motion: [-(d as f32) * step, k, 0.0, 0.0],
                        frames: [f0 * slots, f1 * slots, x, y],
                        tint: [255; 4],
                        up,
                        look: crowd::PLAIN_LOOK,
                    });
                }
            }
        }
    }
    out
}

/// A sheet's three images (colour, normal, part), drawn: `cells` into `size` pixels with cells of
/// `cell`. `None` when no part draws. The depth image lives only while it is drawn.
fn draw_sheet(
    shared: &Shared,
    pass: &CardPass,
    bake: &GpuBake,
    model: &super::GpuModel,
    plan: &CardAtlas,
    (cell, size): ([u32; 2], [u32; 2]),
    cells: &[CrowdInstance],
) -> Option<[wgpu::Texture; 3]> {
    let device = &shared.device;
    let extent = wgpu::Extent3d {
        width: size[0].max(1),
        height: size[1].max(1),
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
    let part = image(
        "crowd card part",
        PART_FORMAT,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    if cells.is_empty() {
        // A bake without high rows still binds a (blank) high sheet.
        return Some([color, data, part]);
    }
    let depth = image(
        "crowd card depth",
        DEPTH_FORMAT,
        wgpu::TextureUsages::RENDER_ATTACHMENT,
    );
    let views = [&color, &data, &part, &depth].map(|t| t.create_view(&Default::default()));

    let mut view = ViewUniform::of(cell_view(plan, cell, size), 0.0);
    let (w, h) = (extent.width as f32, extent.height as f32);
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
    let instances = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("crowd atlas cells"),
        contents: bytemuck::cast_slice(cells),
        usage: wgpu::BufferUsages::VERTEX,
    });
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
            color_attachments: &[clear(&views[0]), clear(&views[1]), clear(&views[2])],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &views[3],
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
    Some([color, data, part])
}

/// Draws the atlas of `bake` (whose plan is set) with `model`'s parts and materials: the level
/// sheet, then the high sheet; `None` when it has no plan or no part draws.
pub(super) fn draw_atlas(
    shared: &Shared,
    pass: &CardPass,
    bake: &GpuBake,
    model: &super::GpuModel,
) -> Option<GpuCards> {
    let plan = bake.plan.as_ref()?;
    let device = &shared.device;
    // The part uniforms hold the materials and first slots the cells are drawn with.
    crowd::write_part_uniforms(&shared.queue, bake, model);
    let [level_cells, high_cells] = cell_instances(bake, plan);
    let [color, data, part] = draw_sheet(
        shared,
        pass,
        bake,
        model,
        plan,
        (plan.cell, plan.size),
        &level_cells,
    )?;
    let [high_color, high_data, high_part] = draw_sheet(
        shared,
        pass,
        bake,
        model,
        plan,
        (plan.high_cell, plan.high_size),
        &high_cells,
    )?;

    let mut tilts = [0.0f32; 4];
    let mut fits = [[1.0, 0.0, 0.0, 0.0]; 4];
    for (i, (t, f)) in tilts.iter_mut().zip(fits.iter_mut()).enumerate() {
        let e = i.min(plan.elevations.saturating_sub(1) as usize);
        *t = engine_assets::crowd::CARD_ELEVATIONS
            .get(e)
            .copied()
            .unwrap_or(0.0)
            .to_radians();
        let [k, lift, shift] = plan.tilt(e);
        *f = [k, lift, shift, 0.0];
    }
    let share = |cell: [u32; 2], size: [u32; 2]| {
        [
            cell[0] as f32 / size[0].max(1) as f32,
            cell[1] as f32 / size[1].max(1) as f32,
        ]
    };
    let [lw, lh] = share(plan.cell, plan.size);
    let [hw, hh] = share(plan.high_cell, plan.high_size);
    let uniform = CardUniform {
        shape: [plan.radius, plan.bottom, plan.top, plan.directions as f32],
        grid: [plan.columns as f32, lw, lh, plan.elevations as f32],
        high: [plan.high_columns as f32, hw, hh, 0.0],
        tilts,
        fits,
        parts: [
            part_row(plan.size[0]),
            part_row(plan.size[0]) * plan.size[1].max(1),
            part_row(plan.high_size[0]),
            0,
        ],
    };
    let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("crowd cards"),
        contents: bytemuck::bytes_of(&uniform),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let parts = copy_parts(shared, [(&part, plan.size), (&high_part, plan.high_size)]);
    let images = [color, data, high_color, high_data];
    let views = images.each_ref().map(|t| t.create_view(&Default::default()));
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
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(&views[2]),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::TextureView(&views[3]),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: parts.as_entire_binding(),
            },
        ],
    });
    Some(GpuCards {
        _images: images,
        _parts: parts,
        group,
    })
}

/// Both sheets' part images in one storage buffer: the level sheet's rows, then the high
/// sheet's, each row padded to [`part_row`] bytes. The images are dropped after.
fn copy_parts(shared: &Shared, sheets: [(&wgpu::Texture, [u32; 2]); 2]) -> wgpu::Buffer {
    let rows = sheets.map(|(_, size)| (part_row(size[0]), size[1].max(1)));
    let total: u64 = rows.iter().map(|&(row, h)| u64::from(row) * u64::from(h)).sum();
    let buffer = shared.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("crowd card parts"),
        size: total,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = shared
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("crowd card parts"),
        });
    let mut offset = 0u64;
    for ((texture, _), (row, h)) in sheets.into_iter().zip(rows) {
        let size = texture.size();
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(h),
                },
            },
            size,
        );
        offset += u64::from(row) * u64::from(h);
    }
    shared.queue.submit([encoder.finish()]);
    buffer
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
            high_cell: [16, 32],
            high_columns: 16,
            high_size: [256, 256],
            clip_first: vec![0],
            clip_frames: vec![8],
            cell: [32, 64],
            columns: 8,
            size: [256, 512],
            radius: 0.5,
            bottom: -0.1,
            top: 1.9,
            tilts: vec![[1.0, 0.0, 0.0]],
        };
        let m = cell_view(&plan, plan.cell, plan.size);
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
