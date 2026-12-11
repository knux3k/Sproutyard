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
    lu: &super::lights::LightsUniform,
) {
    let list: &[crate::extract::ParticleDraw] = if post.capture { &[] } else { &frame.particles };
    particles.upload(
        &shared.device,
        &shared.queue,
        list,
        frame,
        frame.exposure.filter(|_| !post.hdr()),
        fog(lu),
    );
}

/// Height fog for particles (decision 0397), from the finished lights uniform: its fog
/// colors are already those of the target (mapped for bloom by `post_chain::prepare`).
/// Plain `Fog` alone leaves particles unfogged, as before.
fn fog(lu: &super::lights::LightsUniform) -> Option<crate::particles::ParticleFog> {
    use super::lights::{FLAG_FOG, FLAG_FOG_HEIGHT};
    let flags = lu.count[2];
    if flags & FLAG_FOG == 0 || flags & FLAG_FOG_HEIGHT == 0 {
        return None;
    }
    let toward = -glam::Vec3::from_slice(&lu.direction[0][..3]).normalize_or_zero();
    Some(crate::particles::ParticleFog {
        fog: lu.fog,
        base: lu.fog_height[0],
        falloff: lu.fog_height[1],
        sun_tint: [lu.fog_sun[0], lu.fog_sun[1], lu.fog_sun[2]],
        sun: (lu.count[0] > 0 && toward != glam::Vec3::ZERO).then_some(toward.to_array()),
    })
}

/// The particles into a view; not into probe captures. `soft` is the view's depth copy when
/// the world pass split for it (REN-13); soft emitters draw plain without one.
pub(super) fn draw(
    r: &Renderer,
    plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &At,
    soft: Option<&wgpu::BindGroup>,
    stats: &mut RenderStats,
) {
    if plan.post.capture {
        return;
    }
    stats.draw_calls += r
        .particles
        .draw(pass, (at.group, at.offset), at.target, soft, |img| {
            r.image_group(img)
        });
}
