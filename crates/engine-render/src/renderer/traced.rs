//! Ray tracing (decision 0093, file split by decision 0405): on devices with ray queries,
//! the frame's instances go into acceleration structures and the lit pass reads them for
//! shadows and reflections. `crate::raytrace` owns the tracer; this file runs its steps.

use super::lights::LightsUniform;
use super::meshes::DrawCall;
use super::{DEPTH_FORMAT, MESH_VERTEX_STRIDE, Renderer};
use crate::extract::FrameData;
use engine_core::spatial::RayTracing;

/// The frame's ray tracing settings when the device can trace rays; makes the tracer on
/// first use and brings the models' structures up to date. Elsewhere the scene's other
/// looks stay as they are.
pub(super) fn prepare(r: &mut Renderer, frame: &FrameData) -> Option<RayTracing> {
    let rt_cfg = frame.ray_tracing.filter(|rt| {
        (rt.shadows || rt.reflections)
            && r.shared
                .device
                .features()
                .contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY)
    });
    if rt_cfg.is_some() && r.rt.is_none() {
        r.rt = Some(crate::raytrace::RayTracer::new(
            &r.shared.pipes,
            crate::raytrace::Setup {
                view_layout: &r.shared.view_layout,
                material_layout: &r.shared.material_layout,
                deform_layout: &r.skinning.layout,
                color_format: r.color_format,
                multisample: wgpu::MultisampleState {
                    count: r.sample_count,
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                },
                depth: wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                },
                mesh_stride: MESH_VERTEX_STRIDE,
            },
        ));
        // Its lit pipelines are a second set of variants: make the wanted ones now, while
        // this frame is still drawing, not one at a time in the frames after (decision 0412).
        r.warm.remake();
        r.warm_pipelines(frame);
    }
    if let Some(rt) = r.rt.as_mut() {
        rt.group = None;
        if rt_cfg.is_some() {
            rt.prepare_models(&r.shared.device, &r.shared.queue, &mut r.models);
        }
    }
    rt_cfg
}

/// Builds the frame's top-level structure and the tracer's lights group. The renderer's
/// fields come one by one: the draw calls borrow its model cache meanwhile.
pub(super) fn trace(
    rt: &mut crate::raytrace::RayTracer,
    r: (
        &super::shared::Shared,
        &super::shadows::Shadows,
        &super::lights::Lighting,
    ),
    (probes, instances): (&crate::probes::Probes, &super::opaque::Instances),
    (calls, plain_material): (&[DrawCall], &wgpu::BindGroup),
    encoder: &mut wgpu::CommandEncoder,
) {
    let (shared, shadows, lighting) = r;
    let Some(ib) = instances.buffer.as_ref() else {
        return;
    };
    rt.frame(
        &shared.device,
        &shared.queue,
        encoder,
        calls,
        &instances.traced,
        plain_material,
        crate::raytrace::LightsResources {
            uniform: &shared.lights_buffer,
            uniform_size: size_of::<LightsUniform>() as u64,
            views: [
                &shadows.sun.array,
                &shadows.local.array,
                lighting.environment_view(),
                &probes.view,
                &lighting.occlusion_view,
                &lighting.decal_images.view,
                &lighting.light_grid.view,
            ],
            samplers: [&shadows.sampler, &lighting.env_sampler, &lighting.decals.sampler],
            instances: ib,
            lists: [
                &lighting.lists.lights,
                &lighting.lists.words,
                &lighting.decals.decals,
                &lighting.decals.words,
                &shared.cloud_far_buffer,
            ],
        },
    );
}
