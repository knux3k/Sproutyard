//! The cloud layer's frame part (REN-14, decision 0408): it writes the layer into the lights
//! uniform, where the lit shader shades the main light with it and the sky pass
//! (`sky_dome.rs`, entry point `fs_sky_clouds`) draws it. It has no draw of its own.
//!
//! The drift is added up here, frame by frame, from the frame's game time: the layer's speed
//! changes when the weather's wind does, and `speed * time` would then jump. The first frame
//! starts at `velocity * time`, so a picture of one frame at a given tick is always the same.
//! Seen from inside or above (REN-16, decision 0598) it also writes the round world and the
//! far cover grid there; `cloud_shell.rs` draws the layer from those.
//! Ownership: the `Renderer` owns one [`CloudDrift`]; `prepare` borrows it mutably.

use super::lights::{FLAG_CLOUDS, LightsUniform};
use super::shared::Shared;
use crate::clouds::{CLOUD_CELL_M, CLOUD_CELLS, FAR_BUFFER_CELLS};
use crate::extract::FrameData;
use glam::DVec2;

/// Metres after which the cloud noise repeats (`CLOUD_FEATURE * CLOUD_WRAP` in `pbr.wgsl`).
const PERIOD: f64 = 3000.0 * 64.0;

/// Where the drifting layer has got to (renderer state, not world state).
#[derive(Default)]
pub(super) struct CloudDrift {
    /// Game time of the last frame drawn with clouds.
    last: Option<f64>,
    /// Distance drifted, metres, kept below [`PERIOD`].
    offset: DVec2,
    /// The far cells last sent to `shared.cloud_far_buffer`: a frame whose cells are the same
    /// sends nothing (the weather changes once a pass; round worlds' cells are up to 55 KB).
    sent: Vec<u32>,
}

/// Writes the frame's cloud layer into `lu` (nothing without one) and the far grid's cells into
/// `shared.cloud_far_buffer`, and moves the drift on.
pub(super) fn prepare(drift: &mut CloudDrift, frame: &FrameData, lu: &mut LightsUniform, shared: &Shared) {
    let Some(c) = frame.clouds.as_ref() else {
        drift.last = None;
        return;
    };
    // The drift goes on under a clear sky, so cloud that comes back is where it would be.
    let now = frame.time_f64;
    // Time going back (a load, a replay) starts the drift again from that time.
    let dt = match drift.last {
        Some(t) if now >= t => now - t,
        _ => {
            drift.offset = DVec2::ZERO;
            now
        }
    };
    drift.last = Some(now);
    drift.offset = (drift.offset + c.velocity.as_dvec2() * dt).rem_euclid(DVec2::splat(PERIOD));
    // The noise is pinned to cell zero's frame, so it does not jump when the view's cell does.
    let at = (c.origin.as_dvec2() - drift.offset).rem_euclid(DVec2::splat(PERIOD));
    let far_cloud = frame
        .cloud_far
        .as_ref()
        .is_some_and(|f| f.cells.iter().any(|x| x[0] > 0.0));
    if !c.any() && !far_cloud {
        return;
    }
    lu.count[2] |= FLAG_CLOUDS;
    lu.cloud_far_size[1] = FAR_OCTAVES;
    lu.cloud = [c.height, c.thickness, at.x as f32, at.y as f32];
    lu.cloud_grid = [c.corner.x, c.corner.y, CLOUD_CELL_M as f32, CLOUD_CELLS as f32];
    for (k, v) in c.cover.iter().enumerate() {
        lu.cloud_cover[k / 4][k % 4] = *v;
    }
    // Seen from inside or above (REN-16, decision 0598): the round world and the far grid.
    // Round worlds (REN-16, REN-20): the first two by scene id.
    if let Some(p) = c.worlds[0] {
        lu.cloud_planet = p.centre.extend(p.radius).to_array();
    }
    if let Some(p) = c.worlds.get(1).copied().flatten() {
        lu.cloud_planet2 = p.centre.extend(p.radius).to_array();
    }
    if let Some(far) = frame.cloud_far.as_ref() {
        let n = far.cells.len().min(FAR_BUFFER_CELLS);
        lu.cloud_far = [far.corner.x, far.corner.y, far.cell_m, far.cols as f32];
        lu.cloud_far_size[0] = far.rows as f32;
        lu.cloud_far_size[2] = far.rows2 as f32;
        // Sent only when the packed cells differ from what the buffer holds; packed into the
        // drift's own vector, kept between frames, so no allocation once it has grown. Only the
        // grid's own cells are sent: the shader reads within `cols * rows` per world.
        let cells = &far.cells[..n];
        let same = drift.sent.len() == n && drift.sent.iter().zip(cells).all(|(s, c)| *s == pack_cell(*c));
        if n > 0 && !same {
            drift.sent.clear();
            drift.sent.extend(cells.iter().map(|c| pack_cell(*c)));
            shared
                .queue
                .write_buffer(&shared.cloud_far_buffer, 0, bytemuck::cast_slice(&drift.sent));
        }
    }
}

/// Octaves of the far layer's noise (`cloud_noise_lod` in `pbr.wgsl`). A uniform, not a shader
/// constant, so shader compilers keep the loop instead of unrolling it (decision 0598, Later).
pub(super) const FAR_OCTAVES: f32 = 4.0;

/// Steps of rain in a packed far cell, mm/h (`cloud_far_cell` in `pbr.wgsl`).
const RAIN_STEP: f32 = 0.02;

/// One far cell as the shader reads it: cover in the low 16 bits (0 to 65,535), rain or snow
/// in the high 16 as a signed count of [`RAIN_STEP`] mm/h (negative: snow).
fn pack_cell([cover, rain]: [f32; 2]) -> u32 {
    let c = (cover.clamp(0.0, 1.0) * 65535.0).round() as u32;
    let r = (rain / RAIN_STEP).round().clamp(-32767.0, 32767.0) as i32 as i16;
    (u32::from(r as u16) << 16) | c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn far_cells_pack_cover_and_signed_rain() {
        let w = pack_cell([0.5, -2.0]);
        assert_eq!(w & 0xffff, 32768);
        assert_eq!(((w as i32) >> 16) as f32 * RAIN_STEP, -2.0);
        let w = pack_cell([1.0, 500.0]);
        assert_eq!(w & 0xffff, 65535);
        assert!((((w as i32) >> 16) as f32 * RAIN_STEP - 500.0).abs() < 0.01);
        assert_eq!(pack_cell([0.0, 0.0]), 0);
    }
}
