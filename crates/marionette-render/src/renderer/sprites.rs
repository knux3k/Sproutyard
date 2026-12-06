//! Sprites (decision 0405): textured quads in the world, batched by image into one vertex
//! and index buffer, drawn after the models into the final target.
//!
//! `Sprites` owns the pipeline and the buffers; the batches `prepare` returns borrow the
//! image names from the frame.

use super::images::GpuTexture;
use super::shared::{Shared, write_growable};
use super::{At, FramePlan, RenderStats, Renderer, Target, View};
use crate::extract::FrameData;
use bytemuck::{Pod, Zeroable};
use std::collections::BTreeMap;

/// Vertex of sprites and screen UI.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct SpriteVertex {
    pub position: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

/// Runs of consecutive sprites with the same image: index range in the sprite buffers.
pub(super) type SpriteBatches<'a> = Vec<(&'a str, std::ops::Range<u32>)>;

pub(super) struct Sprites {
    pipeline: wgpu::RenderPipeline,
    vertices: Option<wgpu::Buffer>,
    indices: Option<wgpu::Buffer>,
}

impl Sprites {
    pub fn new(shader: &SpriteShader, multisample: wgpu::MultisampleState) -> Self {
        Self {
            pipeline: shader.pipeline("sprite", Some(super::depth_stencil(false)), multisample),
            vertices: None,
            indices: None,
        }
    }
}

/// The sprite shader and its layout, shared by the sprite and screen UI pipelines; dropped
/// once they are built.
pub(super) struct SpriteShader<'s> {
    shared: &'s Shared,
    color_format: wgpu::TextureFormat,
    module: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
}

impl<'s> SpriteShader<'s> {
    pub fn new(shared: &'s Shared, color_format: wgpu::TextureFormat) -> Self {
        let device = &shared.device;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sprite"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/sprite.wgsl").into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sprite"),
            bind_group_layouts: &[Some(&shared.view_layout), Some(&shared.sprite_tex_layout)],
            immediate_size: 0,
        });
        Self {
            shared,
            color_format,
            module,
            layout,
        }
    }

    /// A pipeline of the sprite shader (sprites, and screen UI with its own depth state).
    pub fn pipeline(
        &self,
        label: &str,
        depth: Option<wgpu::DepthStencilState>,
        multisample: wgpu::MultisampleState,
    ) -> wgpu::RenderPipeline {
        sprite_pipeline(self, label, depth, multisample)
    }
}

fn sprite_pipeline(
    shader: &SpriteShader,
    label: &str,
    depth: Option<wgpu::DepthStencilState>,
    multisample: wgpu::MultisampleState,
) -> wgpu::RenderPipeline {
    let (pipes, sprite_shader, sprite_layout, color_format) = (
        &shader.shared.pipes,
        &shader.module,
        &shader.layout,
        shader.color_format,
    );
    let sprite_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x4];
    pipes.render(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(sprite_layout),
        vertex: wgpu::VertexState {
            module: sprite_shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<SpriteVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &sprite_attrs,
            })],
        },
        primitive: wgpu::PrimitiveState::default(), // sprites are visible from both sides
        depth_stencil: depth,
        multisample,
        fragment: Some(wgpu::FragmentState {
            module: sprite_shader,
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
    })
}

/// Builds one vertex and index buffer for the frame's sprites, batched by image.
pub(super) fn prepare<'a>(
    sprites: &mut Sprites,
    shared: &Shared,
    textures: &BTreeMap<String, Result<GpuTexture, String>>,
    frame: &'a FrameData,
    views: &[(View, &Target)],
) -> SpriteBatches<'a> {
    // Sprites and sprite batches (decision 0441): one vertex/index buffer, consecutive
    // quads batched by image.
    let mut sv: Vec<SpriteVertex> = Vec::new();
    let mut si: Vec<u32> = Vec::new();
    let mut batches: Vec<(&str, std::ops::Range<u32>)> = Vec::new();
    let view_projs: Vec<glam::Mat4> = views.iter().map(|(v, _)| v.proj * v.view).collect();
    let size = |image: &str| match textures.get(image) {
        Some(Ok(t)) => Some((t.width, t.height)),
        _ => None,
    };
    let snap = views.first().map(|(v, t)| crate::spritebatch::Snap {
        view_proj: v.proj * v.view,
        width: t.width as f32,
        height: t.height as f32,
    });
    crate::spritebatch::build(frame, size, &view_projs, snap, &mut sv, &mut si, &mut batches);
    if !sv.is_empty() {
        write_growable(
            &shared.device,
            &shared.queue,
            &mut sprites.vertices,
            &sv,
            wgpu::BufferUsages::VERTEX,
        );
        write_growable(
            &shared.device,
            &shared.queue,
            &mut sprites.indices,
            &si,
            wgpu::BufferUsages::INDEX,
        );
    }
    batches
}

/// The sprites into the final target of a view; not into probe captures.
pub(super) fn draw(
    r: &Renderer,
    plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &At,
    stats: &mut RenderStats,
) {
    let sprites = &r.sprites;
    if let (Some(vb), Some(ib), false) = (
        &sprites.vertices,
        &sprites.indices,
        plan.sprites.is_empty() || plan.post.capture,
    ) {
        pass.set_pipeline(&sprites.pipeline);
        pass.set_bind_group(0, at.group, &[at.offset]);
        pass.set_vertex_buffer(0, vb.slice(..));
        pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
        for (image, range) in &plan.sprites {
            if let Some(group) = r.image_group_for(image, plan.pixel_art) {
                pass.set_bind_group(1, group, &[]);
                pass.draw_indexed(range.clone(), 0, 0..1);
                stats.draw_calls += 1;
            }
        }
    }
}
