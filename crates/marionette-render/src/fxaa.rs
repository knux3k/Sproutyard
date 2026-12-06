//! Post anti-aliasing for frames drawn without multisampling (REN-2, decision 0383): with
//! `AntiAliasing.post` on a 1x renderer, a view's world is drawn into an image of this
//! module, and one FXAA pass (`shaders/fxaa.wgsl`) writes it into the view's target before
//! sprites and UI. Without it nothing here exists and the frame takes the old path.
//!
//! Ownership: [`Fxaa`] (one per renderer, made on the first frame that asks) owns the
//! pipeline, the sampler and one image with its bind group per target size; sizes no view
//! asked for in a frame are freed. Draws borrow it for the frame.

use std::collections::BTreeMap;

/// The world image of one target size and the bind group that reads it.
struct EdgeImage {
    view: wgpu::TextureView,
    group: wgpu::BindGroup,
    used: bool,
}

pub(crate) struct Fxaa {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    pipeline: wgpu::RenderPipeline,
    format: wgpu::TextureFormat,
    images: BTreeMap<(u32, u32), EdgeImage>,
}

impl Fxaa {
    /// The pass writes `format` with one sample and no depth attachment.
    pub fn new(pipes: &crate::pipeline_maker::PipelineMaker, format: wgpu::TextureFormat) -> Self {
        let device = &pipes.device;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fxaa"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fxaa"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/fxaa.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fxaa"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let srgb = [("SRGB", if format.is_srgb() { 1.0 } else { 0.0 })];
        let pipeline = pipes.render(&wgpu::RenderPipelineDescriptor {
            label: Some("fxaa"),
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
                entry_point: Some("fs_fxaa"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &srgb,
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("fxaa"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            layout,
            pipeline,
            format,
            images: BTreeMap::new(),
        }
    }

    /// Makes sure an image exists for every size in `sizes`; frees sizes not asked for.
    pub fn prepare(&mut self, device: &wgpu::Device, sizes: &[(u32, u32)]) {
        for image in self.images.values_mut() {
            image.used = false;
        }
        for &size in sizes {
            if let Some(image) = self.images.get_mut(&size) {
                image.used = true;
                continue;
            }
            let image = self.build(device, size);
            self.images.insert(size, image);
        }
        self.images.retain(|_, image| image.used);
    }

    fn build(&self, device: &wgpu::Device, size: (u32, u32)) -> EdgeImage {
        let view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("fxaa source"),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fxaa"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        EdgeImage {
            view,
            group,
            used: true,
        }
    }

    /// The image a view of `size` draws its world into (prepared this frame).
    pub fn image(&self, size: (u32, u32)) -> Option<&wgpu::TextureView> {
        self.images.get(&size).map(|i| &i.view)
    }

    /// Records the pass: `size`'s image, anti-aliased, into `target` (every pixel written).
    /// Returns the draw calls recorded.
    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        size: (u32, u32),
        target: &wgpu::TextureView,
    ) -> u32 {
        let Some(image) = self.images.get(&size) else {
            return 0;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("fxaa"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &image.group, &[]);
        pass.draw(0..3, 0..1);
        1
    }
}
