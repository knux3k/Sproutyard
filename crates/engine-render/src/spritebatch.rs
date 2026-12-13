//! The sprite pass's vertex list (decision 0441): entity sprites and modules' sprite batches
//! (tile map chunks) merged into one draw order, cut into runs that share an image.
//!
//! Ownership: reads the frame (borrowed); appends to vertex and index `Vec`s the renderer
//! owns and keeps between frames; run names borrow image strings from the frame.

use crate::cull::{Frustum, Sphere};
use crate::extract::{FrameData, SpriteDraw, SpriteLook};
use crate::renderer::SpriteVertex;
use glam::{Mat4, Vec2, Vec3};
use std::ops::Range;

/// Appends every sprite and every visible batch, in order of layer then order (a sprite
/// before a batch on a tie), and records runs of one image. `size` gives a loaded image's
/// size in pixels (`None`: not loaded, skipped). `views` are the frame's view-projection
/// matrices: a batch outside all of them is left out (the test is conservative, so it never
/// changes a pixel). `snap` is the first view and its size in pixels, used under `PixelArt`
/// (decision 0443).
pub(crate) fn build<'a>(
    frame: &'a FrameData,
    size: impl Fn(&str) -> Option<(u32, u32)>,
    views: &[Mat4],
    snap: Option<Snap>,
    sv: &mut Vec<SpriteVertex>,
    si: &mut Vec<u32>,
    runs: &mut Vec<SpriteRun<'a>>,
) {
    // Under `Darkness2d` (decision 0444) a sprite or batch on a layer up to `top_layer` is lit.
    let top = frame.light2d.as_ref().map(|l| l.top_layer);
    let lit = |layer: i32| top.is_some_and(|t| layer <= t);
    let frustums: Vec<Frustum> = views.iter().map(Frustum::from_view_proj).collect();
    let mut batches = frame.sprite_batches.iter().peekable();
    let mut sprites = frame.sprites.iter().peekable();
    loop {
        let batch_first = match (sprites.peek(), batches.peek()) {
            (None, None) => break,
            (Some(_), None) => false,
            (None, Some(_)) => true,
            // A sprite sorted by Y comes after every batch of its layer (decision 0442).
            (Some(s), Some(b)) if s.look.sort_y.is_some() => b.layer <= s.layer,
            (Some(s), Some(b)) => (b.layer, b.order) < (s.layer, s.entity),
        };
        if batch_first {
            let Some(b) = batches.next() else { break };
            if size(&b.image).is_none() || b.vertices.len() < 4 {
                continue;
            }
            let off = Vec3::from(b.offset);
            let (lo, hi) = (Vec3::from(b.bounds[0]) + off, Vec3::from(b.bounds[1]) + off);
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
                    position: if b.offset == [0.0; 3] {
                        q.position
                    } else {
                        [
                            q.position[0] + off.x,
                            q.position[1] + off.y,
                            q.position[2] + off.z,
                        ]
                    },
                    uv: q.uv,
                    color: q.color,
                }));
                si.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            }
            let key = RunKey {
                image: &b.image,
                normal: None,
                lit: lit(b.layer),
            };
            push_run(runs, key, start, si.len() as u32);
            continue;
        }
        let Some(s) = sprites.next() else { break };
        let key = RunKey {
            image: &s.image,
            normal: s.normal.as_deref().filter(|_| lit(s.layer)),
            lit: lit(s.layer),
        };
        let Some((w, h)) = size(&s.image) else {
            continue;
        };
        if frame.pixel_art || s.look != SpriteLook::default() {
            let start = si.len() as u32;
            look_quads(s, (w, h), frame.pixel_art, snap.as_ref(), sv, si);
            push_run(runs, key, start, si.len() as u32);
            continue;
        }
        // The plain sprite: built exactly as before decision 0442.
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
        push_run(runs, key, start, si.len() as u32);
    }
}

/// What a run of quads shares: its image, its normal map and whether it is lit (decision
/// 0444). Without `Darkness2d` only the image differs between runs, as before.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RunKey<'a> {
    pub image: &'a str,
    pub normal: Option<&'a str>,
    pub lit: bool,
}

/// Consecutive quads drawn with one image, in the sprite index buffer.
#[derive(Debug, Clone)]
pub(crate) struct SpriteRun<'a> {
    pub key: RunKey<'a>,
    pub range: Range<u32>,
}

/// The first view of a frame and its size in pixels, for moving pixel art onto whole pixels.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Snap {
    pub view_proj: Mat4,
    pub width: f32,
    pub height: f32,
}

/// One rectangle of a sprite: local corners (bottom left, top right) and texture
/// coordinates (left, bottom, right, top; `v` grows downward in the image).
#[derive(Clone, Copy, Default)]
struct Cell {
    x: [f32; 2],
    y: [f32; 2],
    u: [f32; 2],
    v: [f32; 2],
}

/// A sprite with any of the optional parts of decision 0442, or under `PixelArt`: anchor,
/// flip, nine-slice cells, exact region edges and the move onto whole pixels.
fn look_quads(
    s: &SpriteDraw,
    (w, h): (u32, u32),
    pixel_art: bool,
    snap: Option<&Snap>,
    sv: &mut Vec<SpriteVertex>,
    si: &mut Vec<u32>,
) {
    let (iw, ih) = (w as f32, h as f32);
    let (rx, ry, rw, rh) = match s.region {
        Some(r) => (r.x as f32, r.y as f32, r.width as f32, r.height as f32),
        None => (0.0, 0.0, iw, ih),
    };
    // Linear sampling keeps the half-texel inset of atlas regions (no bleeding); nearest
    // sampling at whole-number scales needs the exact edges to land on texel centres.
    let inset = if s.region.is_some() && !pixel_art {
        0.5
    } else {
        0.0
    };
    let (u0, u1) = ((rx + inset) / iw, (rx + rw - inset) / iw);
    let (v0, v1) = ((ry + inset) / ih, (ry + rh - inset) / ih);
    let anchor = s.look.anchor.unwrap_or(Vec2::splat(0.5));
    let (x0, x1) = (-anchor.x * s.size.x, (1.0 - anchor.x) * s.size.x);
    let (y0, y1) = (-anchor.y * s.size.y, (1.0 - anchor.y) * s.size.y);
    // At most nine cells; a fixed array keeps the frame free of per-sprite allocations.
    let mut cells = [Cell::default(); 9];
    let mut n = 0;
    match s.look.slice {
        Some(sl) => {
            let ppu = sl.pixels_per_unit.max(f32::MIN_POSITIVE);
            let (l, r) = (sl.left as f32 / ppu, sl.right as f32 / ppu);
            let (b, t) = (sl.bottom as f32 / ppu, sl.top as f32 / ppu);
            // Borders shrink evenly when they do not fit.
            let kx = if l + r > s.size.x.abs() && l + r > 0.0 {
                s.size.x.abs() / (l + r)
            } else {
                1.0
            };
            let ky = if b + t > s.size.y.abs() && b + t > 0.0 {
                s.size.y.abs() / (b + t)
            } else {
                1.0
            };
            let xs = [x0, x0 + l * kx, x1 - r * kx, x1];
            let ys = [y0, y0 + b * ky, y1 - t * ky, y1];
            let us = [
                u0,
                (rx + sl.left as f32) / iw,
                (rx + rw - sl.right as f32) / iw,
                u1,
            ];
            // Bottom of the image region first (largest v), to match `ys`.
            let vs = [
                v1,
                (ry + rh - sl.bottom as f32) / ih,
                (ry + sl.top as f32) / ih,
                v0,
            ];
            for j in 0..3 {
                for i in 0..3 {
                    if xs[i] == xs[i + 1] || ys[j] == ys[j + 1] {
                        continue;
                    }
                    cells[n] = Cell {
                        x: [xs[i], xs[i + 1]],
                        y: [ys[j], ys[j + 1]],
                        u: [us[i], us[i + 1]],
                        v: [vs[j], vs[j + 1]],
                    };
                    n += 1;
                }
            }
        }
        None => {
            cells[0] = Cell {
                x: [x0, x1],
                y: [y0, y1],
                u: [u0, u1],
                v: [v1, v0],
            };
            n = 1;
        }
    }
    let (fx, fy) = s.look.flip;
    // Mirror inside the region, so flipped slices and atlas frames stay in their cell.
    let mu = |u: f32| if fx { u0 + u1 - u } else { u };
    let mv = |v: f32| if fy { v0 + v1 - v } else { v };
    let shift = match (pixel_art, snap) {
        (true, Some(snap)) => pixel_shift(snap, s.world.transform_point3(Vec3::new(x0, y0, 0.0))),
        _ => Vec3::ZERO,
    };
    for c in &cells[..n] {
        let base = sv.len() as u32;
        for (x, y, u, v) in [
            (c.x[0], c.y[0], c.u[0], c.v[0]),
            (c.x[1], c.y[0], c.u[1], c.v[0]),
            (c.x[1], c.y[1], c.u[1], c.v[1]),
            (c.x[0], c.y[1], c.u[0], c.v[1]),
        ] {
            let p = s.world.transform_point3(Vec3::new(x, y, 0.0)) + shift;
            sv.push(SpriteVertex {
                position: p.to_array(),
                uv: [mu(u), mv(v)],
                color: s.color,
            });
        }
        si.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
}

/// The world-space move that puts `corner` on the nearest pixel corner of `snap`'s view
/// (less than half a pixel each way); zero when the point is behind the view.
fn pixel_shift(snap: &Snap, corner: Vec3) -> Vec3 {
    let clip = snap.view_proj * corner.extend(1.0);
    if clip.w <= 0.0 {
        return Vec3::ZERO;
    }
    let ndc = clip.truncate() / clip.w;
    let px = (ndc.x * 0.5 + 0.5) * snap.width;
    let py = (0.5 - ndc.y * 0.5) * snap.height;
    let (nx, ny) = (
        px.round() / snap.width * 2.0 - 1.0,
        1.0 - py.round() / snap.height * 2.0,
    );
    let back = snap.view_proj.inverse() * glam::Vec4::new(nx, ny, ndc.z, 1.0);
    if back.w == 0.0 {
        return Vec3::ZERO;
    }
    back.truncate() / back.w - corner
}

/// Extends the last run when it has the same image, else starts a new one.
fn push_run<'a>(runs: &mut Vec<SpriteRun<'a>>, key: RunKey<'a>, start: u32, end: u32) {
    match runs.last_mut() {
        Some(run) if run.key == key => run.range.end = end,
        _ => runs.push(SpriteRun {
            key,
            range: start..end,
        }),
    }
}
