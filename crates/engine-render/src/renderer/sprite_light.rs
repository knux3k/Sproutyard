//! The lit sprite pipeline (TWO-3, decisions 0444 and 0445): sprites and tile map batches on
//! lit layers are drawn with `sprite_light.wgsl`, which reads the frame's 2D lights from
//! storage buffers (group 2) and a normal map (group 3).
//!
//! Ownership: `LitSprites` (inside `Sprites`, owned by the `Renderer`) owns the pipeline, the
//! buffers, the CPU arrays they are filled from ([`Light2dGpu`], reused every frame) and the
//! flat stand-in normal map. `prepare` borrows the frame's lights; `bind` and `flat_normal`
//! lend groups to one pass.

use super::shared::{Shared, growable};
use super::sprites::SpriteVertex;
use crate::light2d::{Light2dFrame, Light2dGpu, Params};

pub(super) struct LitSprites {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    lights: Option<wgpu::Buffer>,
    shadow: Option<wgpu::Buffer>,
    cells: Option<wgpu::Buffer>,
    lists: Option<wgpu::Buffer>,
    /// Remade when a storage buffer is replaced by a larger one.
    group: Option<wgpu::BindGroup>,
    gpu: Light2dGpu,
    /// A 1 x 1 normal map without alpha: the shader shades such a pixel flat.
    flat: wgpu::BindGroup,
}

impl LitSprites {
    pub fn new(
        shared: &Shared,
        color_format: wgpu::TextureFormat,
        multisample: wgpu::MultisampleState,
    ) -> Self {
        let device = &shared.device;
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let storage = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: fragment,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sprite lights"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: fragment,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                storage(1),
                storage(2),
                storage(3),
                storage(4),
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sprite light"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/sprite_light.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sprite light"),
            bind_group_layouts: &[
                Some(&shared.view_layout),
                Some(&shared.sprite_tex_layout),
                Some(&layout),
                Some(&shared.sprite_tex_layout),
            ],
            immediate_size: 0,
        });
        let attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x4];
        let pipeline = shared.pipes.render(&wgpu::RenderPipelineDescriptor {
            label: Some("sprite light"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<SpriteVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attrs,
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(super::depth_stencil(false)),
            multisample,
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sprite light params"),
            size: size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            layout,
            params,
            lights: None,
            shadow: None,
            cells: None,
            lists: None,
            group: None,
            gpu: Light2dGpu::default(),
            flat: flat_normal(shared),
        }
    }

    /// Builds the frame's arrays and writes them to the GPU.
    pub fn prepare(&mut self, shared: &Shared, f: &Light2dFrame) {
        self.gpu.build(f);
        let storage = wgpu::BufferUsages::STORAGE;
        let (device, queue) = (&shared.device, &shared.queue);
        let mut replaced = self.group.is_none();
        let mut put = |slot: &mut Option<wgpu::Buffer>, bytes: &[u8]| {
            let before = slot.as_ref().map(wgpu::Buffer::size);
            let b = growable(device, slot, bytes.len() as u64, storage);
            replaced |= before != Some(b.size());
            queue.write_buffer(b, 0, bytes);
        };
        put(&mut self.lights, bytemuck::cast_slice(&self.gpu.lights));
        put(&mut self.shadow, bytemuck::cast_slice(&self.gpu.shadow));
        put(&mut self.cells, bytemuck::cast_slice(&self.gpu.cells));
        put(&mut self.lists, bytemuck::cast_slice(&self.gpu.index));
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&self.gpu.params));
        if !replaced {
            return;
        }
        let (Some(l), Some(s), Some(c), Some(i)) = (&self.lights, &self.shadow, &self.cells, &self.lists)
        else {
            return;
        };
        fn entry(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            }
        }
        self.group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sprite lights"),
            layout: &self.layout,
            entries: &[
                entry(0, &self.params),
                entry(1, l),
                entry(2, s),
                entry(3, c),
                entry(4, i),
            ],
        }));
    }

    /// Switches `pass` to the lit pipeline with the frame's lights.
    pub fn bind(&self, pass: &mut wgpu::RenderPass) {
        pass.set_pipeline(&self.pipeline);
        if let Some(g) = &self.group {
            pass.set_bind_group(2, g, &[]);
        }
    }

    /// The stand-in for sprites without a normal map.
    pub fn flat_normal(&self) -> &wgpu::BindGroup {
        &self.flat
    }
}

/// A 1 x 1 texture with alpha 0 and its group in the sprite texture layout.
fn flat_normal(shared: &Shared) -> wgpu::BindGroup {
    let device = &shared.device;
    let size = wgpu::Extent3d {
        width: 1,
        height: 1,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("flat normal"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    shared.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &[128, 128, 255, 0],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        size,
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("flat normal"),
        ..Default::default()
    });
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("flat normal"),
        layout: &shared.sprite_tex_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
        ],
    })
}
