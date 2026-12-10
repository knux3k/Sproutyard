//! Camera-facing ribbons for the quad draw hook (decision 0415): lines, ropes, trails and
//! debug shapes share this one builder. Pure arithmetic on arrays, no world access; the same
//! points and eye give the same vertices on every machine (only `+ - * /` and `sqrt`).
//!
//! Ownership: the caller owns the points and the output `Vec`; [`ribbon`] borrows the first
//! and appends to the second. A short scratch list is the only allocation, and it is freed
//! before returning.

use crate::spatial::QuadVertex;
use crate::vmath::{add, cross, dot, len, norm, scale, sub};

/// Points closer than this (meters) count as one point.
const SAME: f32 = 1.0e-5;
/// A corner never widens a ribbon by more than this factor (a sharp turn is cut, not spiked).
const MITER_LIMIT: f32 = 2.0;
/// The most points one ribbon takes; the rest are ignored.
pub const MAX_POINTS: usize = 4096;

/// What to draw: a polyline `width` wide (meters) fading from `start` to `end` (linear RGBA)
/// by distance along it.
pub struct Ribbon<'a> {
    pub points: &'a [[f32; 3]],
    pub width: f32,
    /// The last point joins the first.
    pub closed: bool,
    pub start: [f32; 4],
    pub end: [f32; 4],
}

/// Appends four vertices per segment of `r` to `out`, counter-clockwise seen from `eye` (the
/// quad pass draws only the front). Corners share their two edge vertices, so a bend has no
/// gap. Returns the number of quads added; a line of fewer than two distinct points, or of
/// no width, adds none.
pub fn ribbon(eye: [f32; 3], r: &Ribbon, out: &mut Vec<QuadVertex>) -> usize {
    if r.width <= 0.0 || !r.width.is_finite() {
        return 0;
    }
    // The distinct points (a copy: the dedupe must not touch the caller's list).
    let mut p: Vec<[f32; 3]> = Vec::with_capacity(r.points.len().min(MAX_POINTS) + 1);
    for &q in r.points.iter().take(MAX_POINTS) {
        if p.last().is_none_or(|&l| len(sub(q, l)) > SAME) {
            p.push(q);
        }
    }
    let mut closed = r.closed;
    if closed
        && p.len() > 2
        && let (Some(&f), Some(&l)) = (p.first(), p.last())
        && len(sub(f, l)) <= SAME
    {
        p.pop();
    }
    if p.len() < 2 || (closed && p.len() < 3) {
        closed = false;
    }
    if p.len() < 2 {
        return 0;
    }
    let n = p.len();
    let segs = if closed { n } else { n - 1 };
    // Side of each segment: across its direction and the way to the eye.
    let mut side: Vec<[f32; 3]> = Vec::with_capacity(segs);
    let mut last_good = [0.0, 1.0, 0.0];
    let mut total = 0.0f32;
    let mut at: Vec<f32> = Vec::with_capacity(n + 1);
    at.push(0.0);
    for i in 0..segs {
        let (a, b) = (p[i], p[(i + 1) % n]);
        let d = sub(b, a);
        total += len(d);
        at.push(total);
        let mid = scale(add(a, b), 0.5);
        let s = norm(cross(sub(eye, mid), d)).unwrap_or(last_good);
        last_good = s;
        side.push(s);
    }
    let half = r.width * 0.5;
    // The two edge points at point i: the sides of the segments before and after it, bent
    // into one (a miter, cut at MITER_LIMIT). Open ends use their one segment.
    let edge = |i: usize| -> ([f32; 3], [f32; 3]) {
        let after = if i < segs { Some(side[i]) } else { None };
        let before = if i > 0 {
            Some(side[i - 1])
        } else if closed {
            Some(side[segs - 1])
        } else {
            None
        };
        let s = match (before, after) {
            (Some(a), Some(b)) => {
                let m = norm(add(a, b)).unwrap_or(a);
                let c = dot(m, a).max(1.0 / MITER_LIMIT);
                scale(m, 1.0 / c)
            }
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => last_good,
        };
        let w = scale(s, half);
        (sub(p[i], w), add(p[i], w))
    };
    let color = |i: usize| -> [f32; 4] {
        let t = if total > 0.0 {
            (at[i] / total).clamp(0.0, 1.0)
        } else {
            0.0
        };
        [
            r.start[0] + (r.end[0] - r.start[0]) * t,
            r.start[1] + (r.end[1] - r.start[1]) * t,
            r.start[2] + (r.end[2] - r.start[2]) * t,
            r.start[3] + (r.end[3] - r.start[3]) * t,
        ]
    };
    out.reserve(segs * 4);
    for i in 0..segs {
        let j = (i + 1) % n;
        let (l0, r0) = edge(i);
        let (l1, r1) = edge(j);
        let (c0, c1) = (color(i), color(i + 1));
        // The image is a distance field with a solid texel at its centre: one texel, solid.
        let uv = [0.5, 0.5];
        for (position, color) in [(l0, c0), (l1, c1), (r1, c1), (r0, c0)] {
            out.push(QuadVertex { position, uv, color });
        }
    }
    segs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facing(q: &[QuadVertex], eye: [f32; 3]) -> bool {
        let e1 = sub(q[1].position, q[0].position);
        let e2 = sub(q[2].position, q[1].position);
        dot(cross(e1, e2), sub(eye, q[0].position)) > 0.0
    }

    #[test]
    fn a_segment_is_one_quad_that_faces_the_eye() {
        let pts = [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0]];
        let r = Ribbon {
            points: &pts,
            width: 0.2,
            closed: false,
            start: [1.0; 4],
            end: [1.0; 4],
        };
        for eye in [[1.0, 0.0, 5.0], [1.0, 3.0, -4.0], [-2.0, -1.0, 3.0]] {
            let mut out = Vec::new();
            assert_eq!(ribbon(eye, &r, &mut out), 1);
            assert_eq!(out.len(), 4);
            assert!(facing(&out, eye), "eye {eye:?}");
        }
    }

    #[test]
    fn corners_share_edges_and_the_colour_runs_by_distance() {
        let pts = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]];
        let r = Ribbon {
            points: &pts,
            width: 0.2,
            closed: false,
            start: [1.0, 0.0, 0.0, 1.0],
            end: [0.0, 0.0, 1.0, 0.0],
        };
        let mut out = Vec::new();
        assert_eq!(ribbon([0.5, 0.5, 4.0], &r, &mut out), 2);
        // The first quad's far edge is the second quad's near edge.
        assert_eq!(out[1].position, out[4].position);
        assert_eq!(out[2].position, out[3 + 4].position);
        assert_eq!(out[0].color, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(out[1].color, [0.5, 0.0, 0.5, 0.5]);
        assert_eq!(out[6].color, [0.0, 0.0, 1.0, 0.0]);
    }

    #[test]
    fn closed_lines_close_and_degenerate_ones_draw_nothing() {
        let sq = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
        let mut r = Ribbon {
            points: &sq,
            width: 0.1,
            closed: true,
            start: [1.0; 4],
            end: [1.0; 4],
        };
        let mut out = Vec::new();
        assert_eq!(ribbon([0.5, 0.5, 3.0], &r, &mut out), 4);
        r.closed = false;
        out.clear();
        assert_eq!(ribbon([0.5, 0.5, 3.0], &r, &mut out), 3);
        let same = [[1.0, 1.0, 1.0], [1.0, 1.0, 1.0]];
        let r = Ribbon {
            points: &same,
            width: 0.1,
            closed: false,
            start: [1.0; 4],
            end: [1.0; 4],
        };
        assert_eq!(ribbon([0.0; 3], &r, &mut out), 0);
        let r = Ribbon {
            points: &sq,
            width: 0.0,
            closed: false,
            start: [1.0; 4],
            end: [1.0; 4],
        };
        assert_eq!(ribbon([0.0; 3], &r, &mut out), 0);
    }

    #[test]
    fn a_line_seen_end_on_still_has_a_side() {
        let pts = [[0.0, 0.0, 0.0], [0.0, 0.0, -2.0]];
        let r = Ribbon {
            points: &pts,
            width: 0.2,
            closed: false,
            start: [1.0; 4],
            end: [1.0; 4],
        };
        let mut out = Vec::new();
        assert_eq!(ribbon([0.0, 0.0, 5.0], &r, &mut out), 1);
        assert!(out.iter().all(|v| v.position.iter().all(|c| c.is_finite())));
    }
}
