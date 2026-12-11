//! Occlusion culling on the CPU (decision 0418): large opaque occluders are drawn into a small
//! depth image per view, and an instance whose bounding box lies behind that image everywhere
//! is not drawn in the view.
//!
//! The image is conservative in one direction only, so nothing visible disappears:
//!
//! - A pixel of the small image takes an occluder's depth only when the occluder's polygon
//!   covers the whole pixel square (all four corners inside, by a small margin), and then the
//!   farthest depth of the polygon over that square. Every full-size sample inside the square
//!   is then covered by the occluder on the GPU, at a depth no farther than the stored one.
//! - Occluders are a part's triangles merged into convex planar polygons (two triangles of a
//!   box face become one quad), so the shared diagonal of a quad does not leave a row of
//!   uncovered pixels. Depth is affine across a planar polygon on screen, so the farthest depth
//!   over a square is at one of its corners.
//! - An instance is hidden in a view only when the nearest depth of its bounding sphere's box is
//!   farther than every pixel its screen rectangle (widened by one pixel) touches, plus a margin
//!   well above rounding. The test reads a max pyramid, so it looks at four to sixteen texels.
//!
//! Only parts with their own opaque material (or an opaque override), no game shader, no
//! `SeeThrough`, no entity surface, full detail and default render layers occlude; a single
//! sided part occludes only with its front faces, as the GPU draws it. Shadow maps are not
//! occlusion culled (decision 0418): a caster hidden from the camera can still throw a shadow
//! that the camera sees.
//!
//! Ownership: [`Shape`] (one per model part, in the model cache) owns its polygon points;
//! [`DepthMap`] (one per view, owned by the frame's `Culler`) owns its pyramid. Rasterising
//! borrows a shape and a scratch [`Clip`] buffer reused across polygons.

use glam::{Mat4, Vec2, Vec3, Vec4};
use std::collections::HashMap;

/// Parts with more triangles than this never occlude: merging is quadratic in the worst case,
/// and dense meshes are rarely large flat walls.
pub const MAX_TRIANGLES: usize = 512;

/// A part's occluder polygons after merging must be at most this many.
pub const MAX_POLYGONS: usize = 128;

/// Depth margin of the hidden test in normalised depth (`Depth32Float`, 0 near to 1 far):
/// about 16 steps of f32 near 1, far above the rounding of the CPU and GPU depth sums.
pub const DEPTH_MARGIN: f32 = 1e-6;

/// Pixel squares must be inside a polygon by this much (in small-image pixels), so a full-size
/// sample exactly on the polygon's outline, which the GPU's fill rule may leave out, never
/// counts as covered.
const INSET: f32 = 1e-3;

/// Convex planar polygons of one model part, in part space.
#[derive(Debug, Clone, Default)]
pub struct Shape {
    /// Polygon corners, polygon after polygon, in the winding of the part's triangles.
    points: Vec<Vec3>,
    /// End of each polygon in `points`.
    ends: Vec<u32>,
}

impl Shape {
    /// Polygons of a triangle list, coplanar neighbours merged while the result stays convex.
    /// `None` for an empty or too dense part.
    pub fn from_mesh(positions: &[[f32; 3]], indices: &[u32]) -> Option<Self> {
        let triangles = indices.len() / 3;
        if triangles == 0 || triangles > MAX_TRIANGLES {
            return None;
        }
        if indices.iter().any(|&i| i as usize >= positions.len()) {
            return None;
        }
        // Vertices split for normals or texture seams sit at the same place: one id per
        // exact position, so neighbouring triangles share edges.
        let mut id_of: HashMap<[u32; 3], u32> = HashMap::new();
        let mut at: Vec<Vec3> = Vec::new();
        let id: Vec<u32> = positions
            .iter()
            .map(|p| {
                let key = p.map(f32::to_bits);
                *id_of.entry(key).or_insert_with(|| {
                    at.push(Vec3::from(*p));
                    at.len() as u32 - 1
                })
            })
            .collect();
        let (lo, hi) = at
            .iter()
            .fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(l, h), p| {
                (l.min(*p), h.max(*p))
            });
        let size = (hi - lo).max_element().max(1e-6);
        let mut polys: Vec<Poly> = indices
            .as_chunks::<3>()
            .0
            .iter()
            .filter_map(|t| Poly::triangle(t.map(|i| id[i as usize]), &at))
            .collect();
        merge_coplanar(&mut polys, &at, size);
        let mut shape = Self::default();
        for p in polys.iter().filter(|p| p.alive) {
            shape.points.extend(p.ids.iter().map(|&i| at[i as usize]));
            shape.ends.push(shape.points.len() as u32);
        }
        (!shape.ends.is_empty() && shape.ends.len() <= MAX_POLYGONS).then_some(shape)
    }

    /// Number of polygons.
    pub fn polygons(&self) -> usize {
        self.ends.len()
    }

    fn polygon(&self, k: usize) -> &[Vec3] {
        let start = if k == 0 { 0 } else { self.ends[k - 1] as usize };
        &self.points[start..self.ends[k] as usize]
    }

    /// Heap bytes held.
    pub fn bytes(&self) -> usize {
        self.points.capacity() * std::mem::size_of::<Vec3>() + self.ends.capacity() * 4
    }
}

/// A polygon while merging: corner ids (positions in the id table) and its plane.
struct Poly {
    ids: Vec<u32>,
    normal: Vec3,
    d: f32,
    alive: bool,
}

impl Poly {
    fn triangle(ids: [u32; 3], at: &[Vec3]) -> Option<Self> {
        let [a, b, c] = ids.map(|i| at[i as usize]);
        let n = (b - a).cross(c - a);
        let len = n.length();
        if ids[0] == ids[1] || ids[1] == ids[2] || ids[0] == ids[2] || !len.is_finite() || len <= 0.0 {
            return None;
        }
        let normal = n / len;
        Some(Self {
            ids: ids.to_vec(),
            normal,
            d: -normal.dot(a),
            alive: true,
        })
    }

    fn edge(&self, k: usize) -> (u32, u32) {
        (self.ids[k], self.ids[(k + 1) % self.ids.len()])
    }
}

/// Merges edge-sharing coplanar polygons into larger convex ones, until no pair merges.
fn merge_coplanar(polys: &mut [Poly], at: &[Vec3], size: f32) {
    // Directed edge -> polygon holding it. A neighbour holds the same edge reversed.
    let mut edges: HashMap<(u32, u32), usize> = HashMap::new();
    for (i, p) in polys.iter().enumerate() {
        for k in 0..p.ids.len() {
            edges.insert(p.edge(k), i);
        }
    }
    let tol = 1e-6 * size;
    let mut changed = true;
    while changed {
        changed = false;
        for p in 0..polys.len() {
            if !polys[p].alive {
                continue;
            }
            let mut k = 0;
            while k < polys[p].ids.len() {
                let (a, b) = polys[p].edge(k);
                let q = match edges.get(&(b, a)) {
                    Some(&q) if q != p && polys[q].alive => q,
                    _ => {
                        k += 1;
                        continue;
                    }
                };
                let coplanar = polys[p].normal.dot(polys[q].normal) > 1.0 - 1e-6
                    && polys[q]
                        .ids
                        .iter()
                        .all(|&i| (polys[p].normal.dot(at[i as usize]) + polys[p].d).abs() <= tol);
                let merged = if coplanar {
                    merged_loop(&polys[p].ids, &polys[q].ids, k).filter(|m| convex(m, at, polys[p].normal))
                } else {
                    None
                };
                let Some(merged) = merged else {
                    k += 1;
                    continue;
                };
                for r in [p, q] {
                    for e in 0..polys[r].ids.len() {
                        let key = polys[r].edge(e);
                        if edges.get(&key) == Some(&r) {
                            edges.remove(&key);
                        }
                    }
                }
                polys[q].alive = false;
                polys[p].ids = merged;
                for e in 0..polys[p].ids.len() {
                    edges.insert(polys[p].edge(e), p);
                }
                changed = true;
                k = 0;
            }
        }
    }
}

/// The outline of polygons `a` and `b` joined along the chain of edges they share that holds
/// edge `k` of `a`. `None` when the chain is not one run or the result repeats a corner.
fn merged_loop(a: &[u32], b: &[u32], k: usize) -> Option<Vec<u32>> {
    let (n, m) = (a.len(), b.len());
    // Edge (u, v) of `a` is shared when `b` has v followed by u.
    let shared = |u: u32, v: u32| (0..m).any(|j| b[j] == v && b[(j + 1) % m] == u);
    // The chain is a[s..=e] (indices mod n), `c` edges long.
    let (mut s, mut e, mut c) = (k, k + 1, 1);
    while c < n && shared(a[e % n], a[(e + 1) % n]) {
        e += 1;
        c += 1;
    }
    while c < n && shared(a[(s + n - 1) % n], a[s % n]) {
        s = (s + n - 1) % n;
        c += 1;
    }
    if c >= n || c >= m {
        return None;
    }
    let (first, last) = (a[e % n], a[s % n]);
    let mut out = Vec::with_capacity(n + m - 2 * c);
    // `a` from the chain's end round to its start...
    let mut i = e % n;
    loop {
        out.push(a[i]);
        if i == s % n {
            break;
        }
        i = (i + 1) % n;
    }
    // ... then `b` from just after the chain's start (`last`) to just before its end.
    let jb = (0..m).find(|&j| b[j] == last)?;
    let mut j = (jb + 1) % m;
    while b[j] != first {
        out.push(b[j]);
        j = (j + 1) % m;
        if j == jb {
            return None;
        }
    }
    let mut sorted = out.clone(); // a copy to check for repeated corners; `out` keeps its order
    sorted.sort_unstable();
    sorted.dedup();
    (sorted.len() == out.len() && out.len() >= 3).then_some(out)
}

/// The loop turns one way only (straight corners allowed) and once round.
fn convex(ids: &[u32], at: &[Vec3], normal: Vec3) -> bool {
    let n = ids.len();
    let mut turned = 0.0f32;
    for i in 0..n {
        let p0 = at[ids[i] as usize];
        let p1 = at[ids[(i + 1) % n] as usize];
        let p2 = at[ids[(i + 2) % n] as usize];
        let (e1, e2) = (p1 - p0, p2 - p1);
        let cross = e1.cross(e2).dot(normal);
        if cross < -1e-6 * e1.length() * e2.length() {
            return false;
        }
        turned += cross.atan2(e1.dot(e2));
    }
    (turned - std::f32::consts::TAU).abs() < 1e-2
}

/// Scratch buffers for clipping one polygon, reused for every polygon of a frame.
#[derive(Default)]
pub struct Clip {
    a: Vec<Vec4>,
    b: Vec<Vec4>,
}

/// One view's small depth image and its max pyramid.
#[derive(Debug, Clone)]
pub struct DepthMap {
    view_proj: Mat4,
    width: u32,
    height: u32,
    /// Level 0 is the image; each next level holds the farthest of up to 2x2 texels below.
    /// `f32::INFINITY` where no occluder covers.
    levels: Vec<Vec<f32>>,
    /// Pixels an occluder covered.
    covered: u32,
}

impl DepthMap {
    /// An empty map `width` wide for `view_proj`; the height follows the view's shape.
    pub fn new(view_proj: Mat4, proj: &Mat4, width: u32) -> Self {
        let width = width.clamp(16, 1024);
        // Width over height of the view: the projection scales x by y_scale / aspect.
        let (sx, sy) = (proj.x_axis.x.abs(), proj.y_axis.y.abs());
        let aspect = if sx > 0.0 && sy > 0.0 { sy / sx } else { 1.0 };
        let height = ((width as f32 / aspect).round() as u32).clamp(8, 1024);
        Self {
            view_proj,
            width,
            height,
            levels: vec![vec![f32::INFINITY; (width * height) as usize]],
            covered: 0,
        }
    }

    /// Size of level 0.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Pixels covered by at least one occluder.
    pub fn covered(&self) -> u32 {
        self.covered
    }

    /// Draws `shape` placed by `model` (part to world). `both_sides`: the GPU draws back faces
    /// too (a double-sided material).
    pub fn draw(&mut self, shape: &Shape, model: &Mat4, both_sides: bool, clip: &mut Clip) {
        let m = self.view_proj * *model;
        for k in 0..shape.polygons() {
            clip.a.clear();
            clip.a.extend(shape.polygon(k).iter().map(|p| m * p.extend(1.0)));
            // Near (z >= 0) and far (z <= w): the GPU draws nothing outside them.
            clip_plane(&mut clip.a, &mut clip.b, |v| v.z);
            clip_plane(&mut clip.b, &mut clip.a, |v| v.w - v.z);
            if clip.a.len() >= 3 {
                self.fill(&clip.a, both_sides);
            }
        }
    }

    /// Fills a convex polygon given in clip space (all corners in front of the near plane).
    fn fill(&mut self, poly: &[Vec4], both_sides: bool) {
        let (w, h) = (self.width as f32, self.height as f32);
        // Screen position (x right, y down, in small-image pixels) and depth of each corner.
        let mut pts: [Vec3; 16] = [Vec3::ZERO; 16];
        let n = poly.len().min(pts.len());
        for (dst, v) in pts.iter_mut().zip(poly) {
            if v.w <= 0.0 {
                return;
            }
            let ndc = v.truncate() / v.w;
            *dst = Vec3::new((ndc.x * 0.5 + 0.5) * w, (0.5 - ndc.y * 0.5) * h, ndc.z);
        }
        let pts = &pts[..n];
        // Twice the signed area on screen (y down): negative is counter-clockwise in clip space,
        // the front face of the GPU's default winding.
        let area: f32 = (0..n)
            .map(|i| pts[i].truncate().perp_dot(pts[(i + 1) % n].truncate()))
            .sum();
        if !area.is_finite() || area.abs() < 1e-6 {
            return;
        }
        if area > 0.0 && !both_sides {
            return; // a back face the GPU culls
        }
        // Depth plane z = a x + b y + c from the corner triangle of largest area.
        let Some((a, b, c)) = depth_plane(pts) else {
            return;
        };
        // Edge lines: inside when e.x * x + e.y * y + e.z >= INSET (unit normals, pixels).
        let sign = if area < 0.0 { 1.0 } else { -1.0 };
        let mut edges: [Vec3; 16] = [Vec3::ZERO; 16];
        for i in 0..n {
            let (p, q) = (pts[i].truncate(), pts[(i + 1) % n].truncate());
            let d = q - p;
            let len = d.length();
            if len <= 0.0 {
                edges[i] = Vec3::new(0.0, 0.0, 1.0); // a repeated corner: no constraint
                continue;
            }
            // Negative area is a clockwise loop in the y-down coordinates: the inside is to
            // the right of each edge, (d.y, -d.x).
            let nrm = Vec2::new(d.y, -d.x) * (sign / len);
            edges[i] = nrm.extend(-nrm.dot(p));
        }
        let edges = &edges[..n];
        let (y_lo, y_hi) = pts
            .iter()
            .fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p.y), h.max(p.y)));
        let row0 = y_lo.floor().max(0.0) as u32;
        let row1 = (y_hi.ceil().min(h) as u32).min(self.height);
        let img = &mut self.levels[0];
        for row in row0..row1 {
            let (y0, y1) = (row as f32, row as f32 + 1.0);
            let (lo0, hi0) = span(edges, y0);
            let (lo1, hi1) = span(edges, y1);
            let (lo, hi) = (lo0.max(lo1), hi0.min(hi1));
            if hi - lo < 1.0 {
                continue;
            }
            let x0 = lo.ceil().max(0.0) as u32;
            let x1 = ((hi.floor() - 1.0).min(w - 1.0)).max(-1.0);
            if x1 < x0 as f32 {
                continue;
            }
            let x1 = x1 as u32;
            // Farthest depth over the square: the corner the plane rises towards.
            let cy = if b > 0.0 { y1 } else { y0 };
            let dx = if a > 0.0 { 1.0 } else { 0.0 };
            let line = &mut img[(row * self.width) as usize..((row + 1) * self.width) as usize];
            for x in x0..=x1 {
                let z = a * (x as f32 + dx) + b * cy + c;
                let cell = &mut line[x as usize];
                if z < *cell {
                    if cell.is_infinite() {
                        self.covered += 1;
                    }
                    *cell = z;
                }
            }
        }
    }

    /// Builds the max pyramid; call once after the last [`Self::draw`].
    pub fn finish(&mut self) {
        self.levels.truncate(1);
        let (mut w, mut h) = (self.width, self.height);
        while w > 1 || h > 1 {
            let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
            let below = &self.levels[self.levels.len() - 1];
            let mut next = vec![0.0f32; (nw * nh) as usize];
            for y in 0..nh {
                for x in 0..nw {
                    let mut far = f32::MIN;
                    for (sx, sy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (bx, by) = (2 * x + sx, 2 * y + sy);
                        if bx < w && by < h {
                            far = far.max(below[(by * w + bx) as usize]);
                        }
                    }
                    next[(y * nw + x) as usize] = far;
                }
            }
            self.levels.push(next);
            (w, h) = (nw, nh);
        }
    }

    /// The sphere is behind the image everywhere it could show (conservative: `false` when in
    /// doubt). Tests the sphere's axis-aligned box.
    pub fn hides(&self, center: Vec3, radius: f32) -> bool {
        self.hides_box(&box_corners(
            center - Vec3::splat(radius),
            center + Vec3::splat(radius),
            &Mat4::IDENTITY,
        ))
    }

    /// The box with world corners `corners` (any order, a parallelepiped) is behind the image
    /// everywhere it could show. Its projection holds everything inside it, and its nearest depth
    /// is at a corner (depth over clip w is extreme at a corner of a box in front of the eye).
    pub fn hides_box(&self, corners: &[Vec3; 8]) -> bool {
        if self.covered == 0 || self.levels.len() < 2 {
            return false;
        }
        let (w, h) = (self.width as f32, self.height as f32);
        let (mut x_lo, mut x_hi, mut y_lo, mut y_hi) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        let mut near = f32::MAX;
        for corner in corners {
            let v = self.view_proj * corner.extend(1.0);
            if v.w <= 1e-6 || v.z < 0.0 {
                return false; // reaches the eye or past the near plane
            }
            let ndc = v.truncate() / v.w;
            let (x, y) = ((ndc.x * 0.5 + 0.5) * w, (0.5 - ndc.y * 0.5) * h);
            x_lo = x_lo.min(x);
            x_hi = x_hi.max(x);
            y_lo = y_lo.min(y);
            y_hi = y_hi.max(y);
            near = near.min(ndc.z);
        }
        if !(near.is_finite() && x_lo.is_finite() && y_lo.is_finite() && x_hi.is_finite() && y_hi.is_finite())
        {
            return false;
        }
        // Pixels the rectangle touches, one more on every side.
        let px0 = (x_lo.floor() - 1.0).clamp(0.0, w - 1.0) as u32;
        let px1 = (x_hi.floor() + 1.0).clamp(0.0, w - 1.0) as u32;
        let py0 = (y_lo.floor() - 1.0).clamp(0.0, h - 1.0) as u32;
        let py1 = (y_hi.floor() + 1.0).clamp(0.0, h - 1.0) as u32;
        // The level where the rectangle spans at most 4x4 texels.
        let mut level = 0usize;
        while level + 1 < self.levels.len()
            && ((px1 >> level) - (px0 >> level) > 3 || (py1 >> level) - (py0 >> level) > 3)
        {
            level += 1;
        }
        let lw = self.width.div_ceil(1 << level).max(1);
        let img = &self.levels[level];
        for y in (py0 >> level)..=(py1 >> level) {
            for x in (px0 >> level)..=(px1 >> level) {
                if near <= img[(y * lw + x) as usize] + DEPTH_MARGIN {
                    return false;
                }
            }
        }
        true
    }
}

/// Box of `positions` (min, max); a point at the origin when empty.
pub fn extent(positions: &[[f32; 3]]) -> (Vec3, Vec3) {
    let mut it = positions.iter().map(|p| Vec3::from(*p));
    let Some(first) = it.next() else {
        return (Vec3::ZERO, Vec3::ZERO);
    };
    it.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)))
}

/// The eight corners of the box `lo..hi` placed by `m`.
pub fn box_corners(lo: Vec3, hi: Vec3, m: &Mat4) -> [Vec3; 8] {
    std::array::from_fn(|i| {
        let p = Vec3::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        );
        m.transform_point3(p)
    })
}

/// Keeps the part of convex polygon `src` where `dist(v) >= 0`, into `dst`.
fn clip_plane(src: &mut Vec<Vec4>, dst: &mut Vec<Vec4>, dist: impl Fn(Vec4) -> f32) {
    dst.clear();
    let n = src.len();
    for i in 0..n {
        let (p, q) = (src[i], src[(i + 1) % n]);
        let (dp, dq) = (dist(p), dist(q));
        if dp >= 0.0 {
            dst.push(p);
        }
        if (dp >= 0.0) != (dq >= 0.0) {
            let t = dp / (dp - dq);
            // Pushed exactly onto the plane: rounding could leave it a hair outside.
            let mut v = p + (q - p) * t;
            if dist(v) < 0.0 {
                v = if dp >= 0.0 { p } else { q };
            }
            dst.push(v);
        }
    }
    src.clear();
}

/// `z = a x + b y + c` through the corner triangle of largest area.
fn depth_plane(pts: &[Vec3]) -> Option<(f32, f32, f32)> {
    let n = pts.len();
    let mut best: Option<(f32, Vec3)> = None;
    for j in 1..n - 1 {
        let nrm = (pts[j] - pts[0]).cross(pts[j + 1] - pts[0]);
        if best.is_none_or(|(a, _)| nrm.z.abs() > a) {
            best = Some((nrm.z.abs(), nrm));
        }
    }
    let (_, nrm) = best?;
    if nrm.z.abs() < 1e-9 {
        return None;
    }
    // nrm . (p - p0) = 0  =>  z = z0 - (nrm.x (x - x0) + nrm.y (y - y0)) / nrm.z
    let (a, b) = (-nrm.x / nrm.z, -nrm.y / nrm.z);
    let c = pts[0].z - a * pts[0].x - b * pts[0].y;
    (a.is_finite() && b.is_finite() && c.is_finite()).then_some((a, b, c))
}

/// The x range where every edge line holds `>= INSET` on screen row line `y`.
fn span(edges: &[Vec3], y: f32) -> (f32, f32) {
    let (mut lo, mut hi) = (f32::MIN, f32::MAX);
    for e in edges {
        let rest = e.y * y + e.z - INSET;
        if e.x.abs() < 1e-12 {
            if rest < 0.0 {
                return (0.0, -1.0);
            }
        } else if e.x > 0.0 {
            lo = lo.max(-rest / e.x);
        } else {
            hi = hi.min(-rest / e.x);
        }
    }
    (lo, hi)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn persp() -> (Mat4, Mat4) {
        let proj = glam::camera::rh::proj::directx::perspective(60f32.to_radians(), 16.0 / 9.0, 0.1, 100.0);
        let view = glam::camera::rh::view::look_at_mat4(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
        (proj * view, proj)
    }

    /// A unit quad in the xy plane facing +z (counter-clockwise seen from +z), as two triangles.
    fn quad() -> (Vec<[f32; 3]>, Vec<u32>) {
        (
            vec![
                [-0.5, -0.5, 0.0],
                [0.5, -0.5, 0.0],
                [0.5, 0.5, 0.0],
                [-0.5, 0.5, 0.0],
            ],
            vec![0, 1, 2, 0, 2, 3],
        )
    }

    /// The cube of `primitive:cube`'s shape: 24 split vertices, 12 triangles.
    fn cube() -> (Vec<[f32; 3]>, Vec<u32>) {
        let mut pos = Vec::new();
        let mut idx = Vec::new();
        let faces: [(Vec3, Vec3, Vec3); 6] = [
            (Vec3::X, Vec3::Y, Vec3::Z),
            (Vec3::NEG_X, Vec3::Y, Vec3::NEG_Z),
            (Vec3::Y, Vec3::Z, Vec3::X),
            (Vec3::NEG_Y, Vec3::Z, Vec3::NEG_X),
            (Vec3::Z, Vec3::X, Vec3::Y),
            (Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y),
        ];
        for (n, u, v) in faces {
            let base = pos.len() as u32;
            for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                pos.push((0.5 * (n + u * su + v * sv)).to_array());
            }
            idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        (pos, idx)
    }

    #[test]
    fn a_quad_and_a_box_merge_into_one_polygon_per_face() {
        let (p, i) = quad();
        let s = Shape::from_mesh(&p, &i).unwrap();
        assert_eq!(s.polygons(), 1);
        assert_eq!(s.polygon(0).len(), 4);
        let (p, i) = cube();
        let s = Shape::from_mesh(&p, &i).unwrap();
        assert_eq!(s.polygons(), 6, "{s:?}");
        assert!(
            s.ends
                .iter()
                .zip(std::iter::once(&0).chain(&s.ends))
                .all(|(e, b)| e - b == 4)
        );
    }

    #[test]
    fn a_grid_merges_into_one_rectangle_and_an_l_shape_stays_convex_pieces() {
        let n = 4u32;
        let mut pos = Vec::new();
        for y in 0..=n {
            for x in 0..=n {
                pos.push([x as f32, y as f32, 0.0]);
            }
        }
        let mut idx = Vec::new();
        for y in 0..n {
            for x in 0..n {
                let a = y * (n + 1) + x;
                idx.extend_from_slice(&[a, a + 1, a + n + 2, a, a + n + 2, a + n + 1]);
            }
        }
        let s = Shape::from_mesh(&pos, &idx).unwrap();
        // Every piece is convex; the grid's 32 triangles become a few rectangles at most.
        assert!(s.polygons() <= n as usize, "{}", s.polygons());
        // Drop one corner cell: an L-shape cannot be one convex polygon.
        let s = Shape::from_mesh(&pos, &idx[6..]).unwrap();
        assert!(s.polygons() >= 2);
        for k in 0..s.polygons() {
            let poly = s.polygon(k);
            let ids: Vec<u32> = (0..poly.len() as u32).collect();
            assert!(convex(&ids, poly, Vec3::Z), "{poly:?}");
        }
    }

    #[test]
    fn a_bent_pair_is_not_merged_and_dense_parts_do_not_occlude() {
        let pos = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.1]];
        let s = Shape::from_mesh(&pos, &[0, 1, 2, 0, 2, 3]).unwrap();
        assert_eq!(s.polygons(), 2);
        let many: Vec<u32> = (0..(MAX_TRIANGLES as u32 + 1) * 3).map(|i| i % 3).collect();
        assert!(Shape::from_mesh(&pos, &many).is_none());
    }

    fn wall_map(both: bool, facing: f32) -> DepthMap {
        let (vp, proj) = persp();
        let (p, i) = quad();
        let s = Shape::from_mesh(&p, &i).unwrap();
        // A 20 x 20 wall 5 m ahead, facing the camera when `facing` is 1.
        let m = Mat4::from_translation(Vec3::new(0.0, 0.0, -5.0))
            * Mat4::from_rotation_y(if facing > 0.0 { 0.0 } else { std::f32::consts::PI })
            * Mat4::from_scale(Vec3::splat(20.0));
        let mut map = DepthMap::new(vp, &proj, 128);
        map.draw(&s, &m, both, &mut Clip::default());
        map.finish();
        map
    }

    #[test]
    fn a_wall_hides_what_is_behind_it_and_nothing_in_front() {
        let map = wall_map(false, 1.0);
        assert_eq!(map.size(), (128, 72));
        assert_eq!(map.covered(), 128 * 72, "the wall fills the view");
        assert!(map.hides(Vec3::new(0.0, 0.0, -10.0), 1.0), "behind");
        assert!(
            map.hides(Vec3::new(3.0, 1.0, -30.0), 2.0),
            "far behind, off center"
        );
        assert!(!map.hides(Vec3::new(0.0, 0.0, -3.0), 1.0), "in front");
        assert!(!map.hides(Vec3::new(0.0, 0.0, -5.5), 1.0), "straddles the wall");
        assert!(!map.hides(Vec3::new(0.0, 0.0, 2.0), 1.0), "behind the eye");
    }

    #[test]
    fn a_single_sided_wall_seen_from_behind_hides_nothing() {
        assert_eq!(wall_map(false, -1.0).covered(), 0);
        let both = wall_map(true, -1.0);
        assert!(both.covered() > 0);
        assert!(both.hides(Vec3::new(0.0, 0.0, -10.0), 1.0));
    }

    #[test]
    fn edges_are_conservative_beside_a_small_wall() {
        let (vp, proj) = persp();
        let (p, i) = quad();
        let s = Shape::from_mesh(&p, &i).unwrap();
        // A 2 m wall 5 m ahead: a ball just past its edge, behind it, is not hidden.
        let m = Mat4::from_translation(Vec3::new(0.0, 0.0, -5.0)) * Mat4::from_scale(Vec3::splat(2.0));
        let mut map = DepthMap::new(vp, &proj, 128);
        map.draw(&s, &m, false, &mut Clip::default());
        map.finish();
        assert!(map.covered() > 0);
        assert!(map.hides(Vec3::new(0.0, 0.0, -10.0), 0.5));
        // The wall spans x in [-1, 1] at 5 m, i.e. [-2, 2] at 10 m; a ball reaching over the edge stays.
        assert!(!map.hides(Vec3::new(2.3, 0.0, -10.0), 0.5));
        assert!(!map.hides(Vec3::new(0.0, 2.3, -10.0), 0.5));
        // Every covered pixel is fully inside the wall's screen square.
        let (w, h) = (128.0f32, 72.0f32);
        let corner = |x: f32, y: f32| {
            let v = vp * Vec4::new(x, y, -5.0, 1.0);
            ((v.x / v.w * 0.5 + 0.5) * w, (0.5 - v.y / v.w * 0.5) * h)
        };
        let (x0, y0) = corner(-1.0, 1.0);
        let (x1, y1) = corner(1.0, -1.0);
        for y in 0..72u32 {
            for x in 0..128u32 {
                if map.levels[0][(y * 128 + x) as usize].is_finite() {
                    assert!(x as f32 >= x0 && x as f32 + 1.0 <= x1 && y as f32 >= y0 && y as f32 + 1.0 <= y1);
                }
            }
        }
    }

    #[test]
    fn stored_depth_is_never_nearer_than_the_wall_over_its_pixel() {
        // A wall turned 60 degrees: depth changes across every pixel.
        let (vp, proj) = persp();
        let (p, i) = quad();
        let s = Shape::from_mesh(&p, &i).unwrap();
        let m = Mat4::from_translation(Vec3::new(0.0, 0.0, -8.0))
            * Mat4::from_rotation_y(60f32.to_radians())
            * Mat4::from_scale(Vec3::splat(6.0));
        let mut map = DepthMap::new(vp, &proj, 64);
        map.draw(&s, &m, true, &mut Clip::default());
        map.finish();
        assert!(map.covered() > 20);
        // Sample the wall densely; each sample's depth is no farther than its pixel's value.
        let inv = vp.inverse();
        let (w, h) = (64.0f32, 36.0f32);
        let plane_n = m.transform_vector3(Vec3::Z).normalize();
        let plane_p = m.transform_point3(Vec3::ZERO);
        for y in 0..36 * 8 {
            for x in 0..64 * 8 {
                let (sx, sy) = ((x as f32 + 0.5) / 8.0, (y as f32 + 0.5) / 8.0);
                let cell = map.levels[0][(sy as u32 * 64 + sx as u32) as usize];
                if !cell.is_finite() {
                    continue;
                }
                let ndc = Vec2::new(sx / w * 2.0 - 1.0, 1.0 - sy / h * 2.0);
                let a = inv.project_point3(ndc.extend(0.0));
                let b = inv.project_point3(ndc.extend(1.0));
                let t = plane_n.dot(plane_p - a) / plane_n.dot(b - a);
                let hit = a + (b - a) * t;
                let z = vp.project_point3(hit).z;
                assert!(z <= cell + 1e-6, "{z} > {cell} at {sx},{sy}");
            }
        }
    }

    #[test]
    fn walls_crossing_the_near_plane_are_clipped_not_dropped() {
        let (vp, proj) = persp();
        let (p, i) = quad();
        let s = Shape::from_mesh(&p, &i).unwrap();
        // A floor-like wall along the view, from behind the eye to 20 m ahead, at x = -1, facing +x.
        let m = Mat4::from_translation(Vec3::new(-1.0, 0.0, -5.0))
            * Mat4::from_rotation_y(90f32.to_radians())
            * Mat4::from_scale(Vec3::splat(30.0));
        let mut map = DepthMap::new(vp, &proj, 64);
        map.draw(&s, &m, false, &mut Clip::default());
        map.finish();
        assert!(map.covered() > 100);
        assert!(
            map.levels[0]
                .iter()
                .all(|z| z.is_infinite() || (0.0..=1.0).contains(z))
        );
        // Behind that side wall (x < -1) things are hidden; beside it (x > -1) never.
        assert!(map.hides(Vec3::new(-6.0, 0.0, -10.0), 1.0));
        assert!(!map.hides(Vec3::new(1.0, 0.0, -10.0), 0.5));
    }
}
