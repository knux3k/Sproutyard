//! World-space panels (file split by decision 0405): quads a module draws in the world, over
//! the models in the final target. `crate::worldquads` owns their buffers and pipeline; the
//! pass list uploads them with `WorldQuadPass::upload`.

use super::{At, FramePlan, RenderStats, Renderer};

/// The panels in the final format only (not into probe captures).
pub(super) fn draw(
    r: &Renderer,
    plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &At,
    stats: &mut RenderStats,
) {
    if plan.post.capture {
        return;
    }
    stats.draw_calls += r
        .world_quads
        .draw(pass, at.group, at.offset, |image| r.image_group(image));
}
