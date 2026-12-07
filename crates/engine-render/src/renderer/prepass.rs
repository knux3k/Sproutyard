//! Depth prepass (decision 0093, file split by decision 0405): ray-traced frames write the
//! depth of the opaque models in view first, so the costly lit shader runs once per pixel.

use super::{At, FramePlan, RenderStats, Renderer, variants};

/// The prepass into a view; nothing unless the frame is ray traced.
pub(super) fn draw(
    r: &Renderer,
    plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &At,
    stats: &mut RenderStats,
) {
    let Some(depth) = plan.prepass.filter(|_| at.target != variants::STEREO) else {
        return;
    };
    let [p, s] = &depth[at.target];
    plan.meshes
        .draw_prepass(pass, (p, s), (&r.shared.view_group, at.offset, at.layers), stats);
}
