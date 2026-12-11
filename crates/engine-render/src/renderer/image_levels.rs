//! Smaller levels of game images, made on the GPU (REN-15, decision 0596).
//!
//! A game image stored with `ImageLayout::levels` gets a full chain of levels. Each time
//! level 0 is written, every smaller level is drawn again from the one above it, layer by
//! layer: one small render pass per level and layer, recorded into its own encoder and
//! submitted at once, after the queue's upload of level 0 (a queue keeps that order).
//!
//! Ownership: the maker holds the shader, its group layout and one pipeline per texture
//! format (wgpu handles, reference counted); the textures stay with `LiveImage`. Nothing here
//! exists until an image asks for levels, so a scene without one pays nothing.

use super::shared::Shared;

pub(crate) struct LevelMaker {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    module: wgpu::ShaderModule,
    /// One pipeline per format drawn so far; a short list (at most the seven image formats).
    pipelines: Vec<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
}

impl LevelMaker {
    pub fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("image levels"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("image levels"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("image levels"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/image_levels.wgsl").into()),
        });
        Self {
            layout,
            pipeline_layout,
            module,
            pipelines: Vec::new(),
        }
    }

    fn pipeline(
        &mut self,
        pipes: &crate::pipeline_maker::PipelineMaker,
        format: wgpu::TextureFormat,
    ) -> usize {
        if let Some(i) = self.pipelines.iter().position(|(f, _)| *f == format) {
            return i;
        }
        let pipeline = pipes.render(&wgpu::RenderPipelineDescriptor {
            label: Some("image levels"),
            layout: Some(&self.pipeline_layout),
            vertex: wgpu::VertexState {
                module: &self.module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &self.module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        self.pipelines.push((format, pipeline));
        self.pipelines.len() - 1
    }

    /// Draws levels 1 and on of every layer of `texture` from level 0.
    pub fn make(&mut self, shared: &Shared, texture: &wgpu::Texture) {
        let levels = texture.mip_level_count();
        if levels < 2 {
            return;
        }
        let i = self.pipeline(&shared.pipes, texture.format());
        let pipeline = &self.pipelines[i].1;
        let one = |level: u32, layer: u32| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("image level"),
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_mip_level: level,
                mip_level_count: Some(1),
                base_array_layer: layer,
                array_layer_count: Some(1),
                ..Default::default()
            })
        };
        let mut encoder = shared
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("image levels"),
            });
        for layer in 0..texture.depth_or_array_layers() {
            for level in 1..levels {
                let src = one(level - 1, layer);
                let dst = one(level, layer);
                let group = shared.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("image level"),
                    layout: &self.layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&src),
                    }],
                });
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("image level"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &dst,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &group, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        shared.queue.submit([encoder.finish()]);
    }
}
