//! Particles (decision 0282, file split by decision 0405): the emitters' sprites, after the
//! see-through models. `crate::particles` owns their buffers and pipelines.

use super::{At, FramePlan, RenderStats, Renderer};
use crate::extract::FrameData;

/// Uploads the frame's particles: none into probe captures. Into the HDR target they write
/// linear light; into the final target they are tone mapped like models.
pub(super) fn prepare(
    particles: &mut crate::particles::Particles,
    shared: &super::shared::Shared,
    frame: &FrameData,
    post: &super::post_chain::PostPlan,
) {
    let list: &[crate::extract::ParticleDraw] = if post.capture { &[] } else { &frame.particles };
    particles.upload(
        &shared.device,
        &shared.queue,
        list,
        frame.time_f64,
        frame.exposure.filter(|_| post.bloom.is_none()),
    );
}

/// The particles into a view; not into probe captures.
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
        .particles
        .draw(pass, at.group, at.offset, at.target, |img| r.image_group(img));
}
