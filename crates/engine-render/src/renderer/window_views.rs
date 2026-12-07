//! The window view of a frame of several cameras (decision 0413): it draws no world. Its
//! screen UI, which `ui::prepare` starts with one image quad per camera view placed in that
//! view's rectangle (lowest order first, so later views cover earlier ones), puts the views'
//! pictures together and then draws the UI that belongs to the whole window over them.
//!
//! The pass writes the single-sampled image straight away, as the output pass of render scale
//! does: the quads are pixel-aligned and cover what they cover exactly, so multisampling would
//! only add a full-size clear and resolve.

use super::shared::VIEW_STRIDE;
use super::{FramePlan, RenderStats, Renderer, Target, ui};

/// Records window view `i` into `output`.
pub(super) fn draw(
    r: &Renderer,
    plan: &FramePlan,
    encoder: &mut wgpu::CommandEncoder,
    i: usize,
    output: &Target,
    stats: &mut RenderStats,
) {
    let ui_offset = ((2 * i as u64 + 1) * VIEW_STRIDE) as u32;
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("window views"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: output.resolve.unwrap_or(output.color),
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                // What no view covers stays black.
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: r.pass_timer.as_ref().and_then(|t| t.writes("window views")),
        occlusion_query_set: None,
        multiview_mask: None,
    });
    ui::draw(r, plan, &mut pass, (i, true, ui_offset), stats);
}
