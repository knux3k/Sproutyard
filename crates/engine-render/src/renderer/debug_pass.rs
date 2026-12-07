//! The overdraw and wireframe debug views' own pass (decision 0420), over the lit pass's
//! picture of the view (which those views turn black or dim, `debug_color` in `pbr.wgsl`).
//!
//! It draws every static model instance the view drew again, with the shadow vertex shader
//! (position only) and a constant fragment: added up with the depth test off for overdraw,
//! as lines nudged toward the camera for wireframe. Skinned models are not drawn again: their
//! deformed vertices live in the deforming pass's buffers. The pipelines are made on first
//! use, so a renderer that never draws a debug view never builds them.

use super::models::{INSTANCE_ATTRS, InstanceData, MESH_ATTRS, MeshVertex};
use super::{At, DEPTH_FORMAT, FramePlan, RenderStats, Renderer, variants};
use crate::DebugView;
use std::sync::OnceLock;

#[derive(Default)]
pub(super) struct DebugPass {
    overdraw: OnceLock<wgpu::RenderPipeline>,
    wire: OnceLock<wgpu::RenderPipeline>,
}

/// The overlay of the overdraw or wireframe view; nothing for the other views or none.
pub(super) fn draw(
    r: &Renderer,
    plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &At,
    stats: &mut RenderStats,
) {
    // Debug frames are stripped of bloom and render scale, so the view draws to the final
    // target; any other target is a frame drawn some other way, which gets no overlay.
    if at.target != variants::FINAL {
        return;
    }
    let pipeline = match r.debug {
        Some(DebugView::Overdraw) => r.debug_pass.overdraw.get_or_init(|| pipeline(r, false)),
        Some(DebugView::Wireframe) => r.debug_pass.wire.get_or_init(|| pipeline(r, true)),
        _ => return,
    };
    let Some(instances) = plan.meshes.instances else {
        return;
    };
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, at.group, &[at.offset]);
    pass.set_vertex_buffer(1, instances.slice(..));
    for call in plan
        .meshes
        .calls
        .iter()
        .filter(|c| c.seen > 0 && c.layers & at.layers != 0)
    {
        pass.set_vertex_buffer(0, call.part.vertices.slice(..));
        pass.set_index_buffer(call.indices.0.slice(..), wgpu::IndexFormat::Uint32);
        let start = call.instances.start;
        pass.draw_indexed(0..call.indices.1, 0, start..start + call.seen);
        stats.draw_calls += 1;
    }
}

/// Overdraw: additive, no depth test, both faces. Wireframe: lines, depth tested against
/// the lit pass with a bias toward the camera so a surface's own edges pass, back faces off.
fn pipeline(r: &Renderer, wire: bool) -> wgpu::RenderPipeline {
    let device = &r.shared.device;
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("debug view"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/pbr.wgsl").into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("debug view"),
        bind_group_layouts: &[Some(&r.shared.view_layout)],
        immediate_size: 0,
    });
    let (polygon_mode, cull_mode, depth, blend, entry) = if wire {
        (
            wgpu::PolygonMode::Line,
            Some(wgpu::Face::Back),
            wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: wgpu::DepthBiasState {
                    constant: -2,
                    slope_scale: -1.0,
                    clamp: 0.0,
                },
            },
            None,
            "fs_debug_wire",
        )
    } else {
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        (
            wgpu::PolygonMode::Fill,
            None,
            wgpu::DepthStencilState {
                depth_compare: Some(wgpu::CompareFunction::Always),
                ..super::depth_stencil(false)
            },
            Some(wgpu::BlendState {
                color: add,
                alpha: add,
            }),
            "fs_debug_overdraw",
        )
    };
    r.shared.pipes.render(&wgpu::RenderPipelineDescriptor {
        label: Some("debug view"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_shadow"),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<MeshVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &MESH_ATTRS,
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<InstanceData>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &INSTANCE_ATTRS,
                }),
            ],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode,
            polygon_mode,
            ..Default::default()
        },
        depth_stencil: Some(depth),
        multisample: wgpu::MultisampleState {
            count: r.sample_count,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: r.color_format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}
