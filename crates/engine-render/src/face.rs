//! The game's own face (SHP-3, decision 0614): the window icon and the splash image.
//!
//! Both come from PNG files the packaged game names in its manifest. Neither is on a hot
//! path: the icon is decoded once when the window opens and the splash is drawn once, as soon
//! as the surface exists and before the renderer or the scene is built, so the player sees it
//! until the first frame replaces it.
//!
//! Ownership: [`Face`] holds only paths. [`draw_splash`] creates its pipeline, texture and
//! sampler on the stack and drops them when it returns (the present keeps what it needs).

use crate::gpu::Gpu;
use std::path::{Path, PathBuf};

/// Files that dress the window; both are optional.
#[derive(Debug, Clone, Default)]
pub struct Face {
    /// PNG for the window and task bar icon.
    pub icon: Option<PathBuf>,
    /// PNG shown until the first frame is ready.
    pub splash: Option<PathBuf>,
}

fn read_png(path: &Path) -> Result<engine_assets::Image, String> {
    let bytes = engine_host::files::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    engine_assets::decode_png(&bytes).map_err(|e| format!("cannot decode {}: {e}", path.display()))
}

/// The window icon from a PNG file.
pub fn window_icon(path: &Path) -> Result<winit::window::Icon, String> {
    let img = read_png(path)?;
    winit::window::Icon::from_rgba(img.rgba, img.width, img.height)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Draws the splash image, as large as fits with its own proportions, on a black window and
/// presents it. A problem (missing file, lost surface) returns its message; the caller logs it
/// and goes on, since a splash is never worth stopping the game for.
pub fn draw_splash(
    gpu: &Gpu,
    surface: &wgpu::Surface<'_>,
    config: &wgpu::SurfaceConfiguration,
    path: &Path,
) -> Result<(), String> {
    let mut img = read_png(path)?;
    engine_assets::import_settings::limit_size(&mut img, engine_assets::MAX_TEXTURE_SIDE);
    let frame = match surface.get_current_texture() {
        wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
        _ => return Err("the window had no surface to draw the splash on".into()),
    };
    let view = frame.texture.create_view(&Default::default());
    draw_into(gpu, &view, config.format, (config.width, config.height), &img);
    gpu.queue.present(frame);
    Ok(())
}

/// Draws `img` into `view` (of `format`, `size` pixels) over black, as large as fits with its
/// own proportions, and submits the work.
pub fn draw_into(
    gpu: &Gpu,
    view: &wgpu::TextureView,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    img: &engine_assets::Image,
) {
    let device = &gpu.device;
    // The target is sRGB when the window picked such a format; then the texture is sRGB too and
    // the hardware converts, else the bytes go through as they are.
    let tex_format = if format.is_srgb() {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let extent = wgpu::Extent3d {
        width: img.width,
        height: img.height,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("splash"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: tex_format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    gpu.queue.write_texture(
        texture.as_image_copy(),
        &img.rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * img.width),
            rows_per_image: Some(img.height),
        },
        extent,
    );
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("splash"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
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
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("splash"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("splash"),
        layout: &layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
        ],
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("splash"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/splash.wgsl").into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("splash"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let constants = [
        ("SURF_W", f64::from(size.0.max(1))),
        ("SURF_H", f64::from(size.1.max(1))),
    ];
    let pipeline =
        crate::pipeline_maker::PipelineMaker::new(device).render(&wgpu::RenderPipelineDescriptor {
            label: Some("splash"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_splash"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    ..Default::default()
                },
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_splash"),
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
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("splash"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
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
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..4, 0..1);
    }
    gpu.queue.submit([encoder.finish()]);
}
