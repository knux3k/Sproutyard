//! Screen drawings modules make (decision 0524): widget panels placed by a `UiNode`, drawn in
//! screen pixels with the distance-field shader of world quads (`shaders/worldquads.wgsl`), so
//! a panel's text looks the same on the screen as in the world.
//!
//! Ownership: [`ScreenQuadPass`] owns its two pipelines (main pass and the single-sampled
//! output pass of render scale) and this frame's vertex and index buffers. The screen UI
//! builder lends it each extracted `UiLook::Quads` once per view ([`ScreenQuadPass::push`]),
//! then calls [`ScreenQuadPass::upload`] once and [`ScreenQuadPass::draw`] per batch. Kept out
//! of `renderer.rs` and `renderer/ui.rs` so the existing UI paths stay as they were.

use crate::renderer::write_growable;
use bytemuck::{Pod, Zeroable};
use marionette_core::ui::Turn;
use marionette_core::ui_screen::ScreenQuad;
use std::ops::Range;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    position: [f32; 3],
    uv: [f32; 2],
    color: [f32; 4],
}

/// One drawing placed on the target: where its units land and how it is cut and turned.
pub(crate) struct Placed<'a> {
    pub quads: &'a [ScreenQuad],
    /// Target pixels of the drawing's top-left corner, and target pixels per unit.
    pub origin: [f32; 2],
    pub scale: f32,
    /// Only the part inside this rectangle (x, y, w, h in target pixels) is drawn.
    pub clip: Option<(f32, f32, f32, f32)>,
    pub turn: Option<Turn>,
}

pub(crate) struct ScreenQuadPass {
    pipeline: wgpu::RenderPipeline,
    output_pipeline: wgpu::RenderPipeline,
    vertices: Option<wgpu::Buffer>,
    indices: Option<wgpu::Buffer>,
    scratch_v: Vec<Vertex>,
    scratch_i: Vec<u32>,
}

fn pipeline(
    pipes: &crate::pipeline_maker::PipelineMaker,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    color_format: wgpu::TextureFormat,
    depth: Option<wgpu::DepthStencilState>,
    multisample: wgpu::MultisampleState,
) -> wgpu::RenderPipeline {
    let attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x4];
    pipes.render(&wgpu::RenderPipelineDescriptor {
        label: Some("screen quads"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attrs,
            })],
        },
        // Screen y points down, which flips the winding: draw both faces, as screen UI does.
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: depth,
        multisample,
        fragment: Some(wgpu::FragmentState {
            module: shader,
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

impl ScreenQuadPass {
    /// `over` is the screen UI's depth state (drawn over everything); the output pipeline has
    /// no depth and one sample, like the other UI output pipelines.
    pub(crate) fn new(
        pipes: &crate::pipeline_maker::PipelineMaker,
        view_layout: &wgpu::BindGroupLayout,
        tex_layout: &wgpu::BindGroupLayout,
        color_format: wgpu::TextureFormat,
        over: wgpu::DepthStencilState,
        multisample: wgpu::MultisampleState,
    ) -> Self {
        let device = &pipes.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("screen quads"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/worldquads.wgsl").into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("screen quads"),
            bind_group_layouts: &[Some(view_layout), Some(tex_layout)],
            immediate_size: 0,
        });
        Self {
            pipeline: pipeline(pipes, &layout, &shader, color_format, Some(over), multisample),
            output_pipeline: pipeline(
                pipes,
                &layout,
                &shader,
                color_format,
                None,
                wgpu::MultisampleState::default(),
            ),
            vertices: None,
            indices: None,
            scratch_v: Vec::new(),
            scratch_i: Vec::new(),
        }
    }

    /// Starts a frame: forgets the last frame's quads.
    pub(crate) fn clear(&mut self) {
        self.scratch_v.clear();
        self.scratch_i.clear();
    }

    /// Adds one drawing; returns the index range to draw it with.
    pub(crate) fn push(&mut self, d: &Placed) -> Range<u32> {
        let start = self.scratch_i.len() as u32;
        let [ox, oy] = d.origin;
        for q in d.quads {
            let [x, y, w, h] = q.rect;
            let (x0, y0) = (ox + x * d.scale, oy + y * d.scale);
            let (x1, y1) = (x0 + w * d.scale, y0 + h * d.scale);
            let [u0, v0, u1, v1] = q.uv;
            // Texture corners at the top-left and bottom-right: v0 is the bottom edge.
            let (tl, br) = ([u0, v1], [u1, v0]);
            let ([x0, y0, x1, y1], tl, br) = match d.clip {
                Some(c) => match marionette_core::ui::clip_quad([x0, y0, x1, y1], tl, br, c) {
                    Some(cut) => cut,
                    None => continue,
                },
                None => ([x0, y0, x1, y1], tl, br),
            };
            let base = self.scratch_v.len() as u32;
            for (px, py, u, v) in [
                (x0, y0, tl[0], tl[1]),
                (x1, y0, br[0], tl[1]),
                (x1, y1, br[0], br[1]),
                (x0, y1, tl[0], br[1]),
            ] {
                let (px, py) = match &d.turn {
                    Some(t) => t.apply(px, py),
                    None => (px, py),
                };
                self.scratch_v.push(Vertex {
                    position: [px, py, 0.0],
                    uv: [u, v],
                    color: q.color,
                });
            }
            self.scratch_i
                .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        start..self.scratch_i.len() as u32
    }

    pub(crate) fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if self.scratch_i.is_empty() {
            return;
        }
        write_growable(
            device,
            queue,
            &mut self.vertices,
            &self.scratch_v,
            wgpu::BufferUsages::VERTEX,
        );
        write_growable(
            device,
            queue,
            &mut self.indices,
            &self.scratch_i,
            wgpu::BufferUsages::INDEX,
        );
    }

    /// Draws `range` with the image bind group `texture`; returns the draw calls made.
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass,
        (view_group, view_offset): (&wgpu::BindGroup, u32),
        texture: &wgpu::BindGroup,
        range: Range<u32>,
        output: bool,
    ) -> u32 {
        let (Some(vb), Some(ib)) = (&self.vertices, &self.indices) else {
            return 0;
        };
        if range.is_empty() {
            return 0;
        }
        pass.set_pipeline(if output {
            &self.output_pipeline
        } else {
            &self.pipeline
        });
        pass.set_bind_group(0, view_group, &[view_offset]);
        pass.set_bind_group(1, texture, &[]);
        pass.set_vertex_buffer(0, vb.slice(..));
        pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(range, 0, 0..1);
        1
    }
}
