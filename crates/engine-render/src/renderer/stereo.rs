//! Single-pass stereo (decision 0285, file split by decision 0405): both eyes drawn by one
//! render pass into two-layer targets, every draw recorded once.

use super::shared::{STEREO_SLOT, VIEW_STRIDE};
use super::{At, FramePlan, RenderStats, Renderer, Target, View, multiview, variants};

/// Draws both eyes (the first two views) in one pass when the device can and the frame has
/// nothing that pass does not cover. Returns whether it did (the eyes are then drawn; views
/// after them, camera shots, get their own passes).
pub(super) fn draw(
    r: &Renderer,
    plan: &FramePlan,
    encoder: &mut wgpu::CommandEncoder,
    (views, both): (&[(View, &Target)], Option<&Target>),
    stats: &mut RenderStats,
) -> bool {
    let single = both.filter(|_| {
        views.len() >= 2
            && r.shared.multiview
            && !plan.post.capture
            && !plan.post.hdr()
            && !plan.post.fxaa
            && plan.post.scaled.is_none()
            && !plan.traced
            // Each eye needs its own occlusion image first (REN-4): two passes.
            && !plan.occlusion
            // Reading the scene copies splits each eye's world pass (REN-9): two passes,
            // unless only game shaders read the depth and both eyes' copy is ready (0872).
            && (!plan.see_through.active || plan.see_through.stereo_games)
            // Rain and snow fill a box round each eye (REN-14): two passes.
            && plan.frame.precipitation.is_none()
            // Each eye needs its own half-size cloud image first (REN-16): two passes.
            && !super::cloud_shell::needs_two_passes(r)
            && plan.sprites.is_empty()
            && plan.ui.iter().all(Vec::is_empty)
            && plan.frame.quads.is_empty()
            // Game shaders draw in it through their stereo form (decision 0710).
            && plan.meshes.calls.iter().all(|c| c.game.is_none_or(|(g, _)| g.stereo().is_some()))
            && plan
                .meshes
                .skinned_game
                .iter()
                .flatten()
                .all(|(g, _)| g.skinned.is_none() || g.skinned_stereo().is_some())
    });
    let Some(target) = single else {
        return false;
    };
    // One pass for the eyes, one per camera shot after them.
    stats.views = views.len() as u32 - 1;
    let c = views[0].0.clear;
    if plan.see_through.stereo_games {
        let at = At {
            group: &r.shared.stereo_group,
            offset: (STEREO_SLOT * VIEW_STRIDE) as u32,
            target: variants::STEREO,
            foveate: None,
            layers: plan.layers(0),
        };
        let clear = wgpu::Color {
            r: c[0] as f64,
            g: c[1] as f64,
            b: c[2] as f64,
            a: c[3] as f64,
        };
        return super::see_through::stereo_split(r, plan, encoder, (target, clear), &at, stats);
    }
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("main (stereo)"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target.color,
            depth_slice: None,
            resolve_target: target.resolve,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color {
                    r: c[0] as f64,
                    g: c[1] as f64,
                    b: c[2] as f64,
                    a: c[3] as f64,
                }),
                store: if target.resolve.is_some() {
                    wgpu::StoreOp::Discard
                } else {
                    wgpu::StoreOp::Store
                },
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: target.depth,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Discard,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: r.pass_timer.as_ref().and_then(|t| t.writes("main (stereo)")),
        occlusion_query_set: None,
        multiview_mask: multiview::MASK,
    });
    let at = At {
        group: &r.shared.stereo_group,
        offset: (STEREO_SLOT * VIEW_STRIDE) as u32,
        target: variants::STEREO,
        foveate: None,
        layers: plan.layers(0),
    };
    super::draw_world(r, plan, &mut pass, &at, stats);
    super::draw_world_see_through(r, plan, &mut pass, &at, stats);
    true
}
