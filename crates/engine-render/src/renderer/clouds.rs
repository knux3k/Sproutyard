//! The cloud layer's frame part (REN-14, decision 0408): it writes the layer into the lights
//! uniform, where the lit shader shades the main light with it and the sky pass
//! (`sky_dome.rs`, entry point `fs_sky_clouds`) draws it. It has no draw of its own.
//!
//! The drift is added up here, frame by frame, from the frame's game time: the layer's speed
//! changes when the weather's wind does, and `speed * time` would then jump. The first frame
//! starts at `velocity * time`, so a picture of one frame at a given tick is always the same.
//! Ownership: the `Renderer` owns one [`CloudDrift`]; `prepare` borrows it mutably.

use super::lights::{FLAG_CLOUDS, LightsUniform};
use crate::clouds::{CLOUD_CELL_M, CLOUD_CELLS};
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
}

/// Writes the frame's cloud layer into `lu` (nothing without one) and moves the drift on.
pub(super) fn prepare(drift: &mut CloudDrift, frame: &FrameData, lu: &mut LightsUniform) {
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
    if !c.any() {
        return;
    }
    lu.count[2] |= FLAG_CLOUDS;
    lu.cloud = [c.height, c.thickness, at.x as f32, at.y as f32];
    lu.cloud_grid = [c.corner.x, c.corner.y, CLOUD_CELL_M as f32, CLOUD_CELLS as f32];
    for (k, v) in c.cover.iter().enumerate() {
        lu.cloud_cover[k / 4][k % 4] = *v;
    }
}
