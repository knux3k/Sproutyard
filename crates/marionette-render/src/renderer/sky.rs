//! Sky (decision 0066, file split by decision 0405): the environment as the background, a
//! full-screen triangle at the far plane drawn after opaque models and before see-through
//! ones.

use super::{At, FramePlan, RenderStats, Renderer, variants};

/// The sky into a view, when the scene's environment is its background.
pub(super) fn draw(
    _r: &Renderer,
    plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &At,
    stats: &mut RenderStats,
) {
    if !plan.env {
        return;
    }
    let pipeline = if at.target == variants::STEREO {
        plan.lit.sky_stereo()
    } else {
        &plan.lit.sky[at.target]
    };
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, at.group, &[at.offset]);
    pass.set_bind_group(1, plan.lights_group, &[]);
    pass.draw(0..3, 0..1);
    stats.draw_calls += 1;
}
