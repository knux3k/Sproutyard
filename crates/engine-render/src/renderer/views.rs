//! View uniforms (decision 0405): per view a world slot (view-projection, eye, game time) and
//! a screen slot for UI, plus both eyes packed together for single-pass stereo.

use super::shared::{STEREO_SLOT, Shared, VIEW_STRIDE, ViewUniform, mat};
use super::{Target, View};
use crate::extract::FrameData;

/// Writes every view's world and UI slots; with `stereo`, also the eyes' packed slots.
/// `grids` has each view's light grid (decision 0380), or is empty on the uniform path.
pub(super) fn prepare(
    shared: &Shared,
    frame: &FrameData,
    views: &[(View, &Target)],
    stereo: bool,
    grids: &[[f32; 4]],
) {
    // Per-view data: world view in slot 2i, UI (screen pixels) in slot 2i+1.
    let mut view_bytes = vec![0u8; (views.len() * 2) * VIEW_STRIDE as usize];
    for (i, (view, target)) in views.iter().enumerate() {
        let vp = view.proj * view.view;
        let (sw, sh) = (target.width as f32, target.height as f32);
        let viewport = [sw, sh, 1.0 / sw.max(1.0), 1.0 / sh.max(1.0)];
        let vu = ViewUniform {
            view_proj: mat(vp),
            // w: game time for game shaders (decision 0181); unused by the standard shader.
            eye: view.eye.extend(frame.time).to_array(),
            inv_view_proj: mat(vp.inverse()),
            cluster: grids.get(i).copied().unwrap_or([0.0; 4]),
            viewport,
        };
        let ui_proj = glam::camera::rh::proj::directx::orthographic(0.0, sw, sh, 0.0, -1.0, 1.0);
        let uvu = ViewUniform {
            viewport,
            ..ViewUniform::of(ui_proj, frame.time)
        };
        let at = 2 * i * VIEW_STRIDE as usize;
        view_bytes[at..at + size_of::<ViewUniform>()].copy_from_slice(bytemuck::bytes_of(&vu));
        let at = at + VIEW_STRIDE as usize;
        view_bytes[at..at + size_of::<ViewUniform>()].copy_from_slice(bytemuck::bytes_of(&uvu));
    }
    if !view_bytes.is_empty() {
        shared.queue.write_buffer(&shared.view_buffer, 0, &view_bytes);
    }
    if stereo && views.len() == 2 {
        // The eyes' world views back to back: the stereo shaders read them as an array.
        let size = size_of::<ViewUniform>();
        let stride = VIEW_STRIDE as usize;
        let mut packed = vec![0u8; 2 * size];
        packed[..size].copy_from_slice(&view_bytes[..size]);
        packed[size..].copy_from_slice(&view_bytes[2 * stride..2 * stride + size]);
        shared
            .queue
            .write_buffer(&shared.view_buffer, STEREO_SLOT * VIEW_STRIDE, &packed);
    }
}
