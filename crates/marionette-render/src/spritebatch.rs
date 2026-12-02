//! The sprite pass's vertex list (decision 0441): entity sprites and modules' sprite batches
//! (tile map chunks) merged into one draw order, cut into runs that share an image.
//!
//! Ownership: reads the frame (borrowed); appends to vertex and index `Vec`s the renderer
//! owns and keeps between frames; run names borrow image strings from the frame.

use crate::cull::{Frustum, Sphere};
use crate::extract::FrameData;
use crate::renderer::SpriteVertex;
use glam::{Mat4, Vec3};
use std::ops::Range;

/// Appends every sprite and every visible batch, in order of layer then order (a sprite
/// before a batch on a tie), and records runs of one image. `size` gives a loaded image's
/// size in pixels (`None`: not loaded, skipped). `views` are the frame's view-projection
/// matrices: a batch outside all of them is left out (the test is conservative, so it never
/// changes a pixel).
pub(crate) fn build<'a>(
    frame: &'a FrameData,
    size: impl Fn(&str) -> Option<(u32, u32)>,
    views: &[Mat4],
    sv: &mut Vec<SpriteVertex>,
    si: &mut Vec<u32>,
    runs: &mut Vec<(&'a str, Range<u32>)>,
) {
    let frustums: Vec<Frustum> = views.iter().map(Frustum::from_view_proj).collect();
    let mut batches = frame.sprite_batches.iter().peekable();
    let mut sprites = frame.sprites.iter().peekable();
    loop {
        let batch_first = match (sprites.peek(), batches.peek()) {
            (None, None) => break,
            (Some(_), None) => false,
            (None, Some(_)) => true,
            (Some(s), Some(b)) => (b.layer, b.order) < (s.layer, s.entity),
        };
        if batch_first {
            let Some(b) = batches.next() else { break };
            if size(&b.image).is_none() || b.vertices.len() < 4 {
                continue;
            }
            let (lo, hi) = (Vec3::from(b.bounds[0]), Vec3::from(b.bounds[1]));
            let sphere = Sphere {
                center: (lo + hi) * 0.5,
                radius: (hi - lo).length() * 0.5,
            };
            if !frustums.is_empty() && !frustums.iter().any(|f| f.touches(&sphere)) {
                continue;
            }
            let start = si.len() as u32;
            for quad in b.vertices.as_chunks::<4>().0 {
                let base = sv.len() as u32;
                sv.extend(quad.iter().map(|q| SpriteVertex {
                    position: q.position,
                    uv: q.uv,
                    color: q.color,
                }));
                si.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            }
            push_run(runs, &b.image, start, si.len() as u32);
            continue;
        }
        let Some(s) = sprites.next() else { break };
        let Some((w, h)) = size(&s.image) else {
            continue;
        };
        let (u0, v0, u1, v1) = match s.region {
            Some(r) => {
                let (w, h) = (w as f32, h as f32);
                (
                    (r.x as f32 + 0.5) / w,
                    (r.y as f32 + 0.5) / h,
                    ((r.x + r.width) as f32 - 0.5) / w,
                    ((r.y + r.height) as f32 - 0.5) / h,
                )
            }
            None => (0.0, 0.0, 1.0, 1.0),
        };
        let base = sv.len() as u32;
        let (hx, hy) = (s.size.x * 0.5, s.size.y * 0.5);
        for (x, y, u, v) in [
            (-hx, -hy, u0, v1),
            (hx, -hy, u1, v1),
            (hx, hy, u1, v0),
            (-hx, hy, u0, v0),
        ] {
            let p = s.world.transform_point3(Vec3::new(x, y, 0.0));
            sv.push(SpriteVertex {
                position: p.to_array(),
                uv: [u, v],
                color: s.color,
            });
        }
        let start = si.len() as u32;
        si.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        push_run(runs, &s.image, start, si.len() as u32);
    }
}

/// Extends the last run when it has the same image, else starts a new one.
fn push_run<'a>(runs: &mut Vec<(&'a str, Range<u32>)>, image: &'a str, start: u32, end: u32) {
    match runs.last_mut() {
        Some((img, range)) if *img == image => range.end = end,
        _ => runs.push((image, start..end)),
    }
}
