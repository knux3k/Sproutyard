//! The navigation cell grid: each cell has a ground height, a walk weight and up to eight
//! neighbours, all in the surface's local space, so a moving or turning world keeps its grid.
//! Two shapes share every function (a plain enum, decision 0485):
//!
//! - the cube sphere of a `NavSurface` (decision 0231): six faces of `n × n` cells, centres
//!   as unit directions from the world's centre, height = distance from the centre;
//! - the flat rectangle of a `NavArea`: `w × h` square cells in the local XZ plane, centred
//!   on the origin, local +Y up, centres in metres, height = local Y of the ground. A step
//!   between neighbours higher than `step` is not walkable.
//!
//! Cells are spaced by a warped cube projection (tangent warp from a rational
//! approximation: cell edges differ by at most 1.8× instead of about 3× for a plain cube map),
//! computed with `+ - * /` and `sqrt` only, so every platform builds the same grid.

use marionette_core::vmath::*;

/// No neighbour in this slot.
pub const NONE: u32 = u32::MAX;
/// Cells per tile side; tiles are the unit of change tracking.
pub const TILE: u32 = 16;

/// The eight neighbour offsets (di, dj), in slot order.
pub const OFFSETS: [(i32, i32); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];

/// Face normal, u axis, v axis.
const FACES: [[[f32; 3]; 3]; 6] = [
    [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]],
    [[-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]],
    [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]],
    [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
    [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
    [[0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
];

/// tan(π/4 · x) for x in [-1, 1] from the [5/4] Padé approximant (error below 1e-6).
fn warp(x: f32) -> f32 {
    let y = x * std::f32::consts::FRAC_PI_4;
    let y2 = y * y;
    y * (945.0 - 105.0 * y2 + y2 * y2) / (945.0 - 420.0 * y2 + 15.0 * y2 * y2)
}

/// Which grid this is. Matched inside the grid's functions so search and steering never see
/// the difference.
#[derive(Clone, Debug)]
pub enum Shape {
    /// Cube sphere; `bounds` are the warped cell boundaries on a face axis, `n + 1` values from
    /// -1 to 1.
    Sphere { bounds: Vec<f32> },
    /// Rectangle of `w × h` cells of `cell` metres in local XZ, centred on the origin.
    Flat {
        w: u32,
        h: u32,
        cell: f32,
        /// Highest ground step between neighbouring cells, in metres.
        step: f32,
        /// Edge lengths in millimetres (side, diagonal), the same values as `len_mm`.
        side_mm: u32,
        diag_mm: u32,
    },
}

/// A navigation grid (cube sphere or flat rectangle).
#[derive(Clone, Debug)]
pub struct Grid {
    /// Cells per face edge (sphere) or per row (flat).
    pub n: u32,
    /// Base radius in metres (edge costs are measured at this radius); 1 on a flat grid.
    pub radius: f32,
    pub shape: Shape,
    /// Each cell centre: a unit direction (sphere) or a local point at height 0 (flat).
    pub centre: Vec<[f32; 3]>,
    /// Neighbours per cell (`NONE` where a slot is empty, at cube corners).
    pub nbr: Vec<[u32; 8]>,
    /// Edge length per neighbour slot in millimetres at the base radius.
    pub len_mm: Vec<[u32; 8]>,
    /// Baked walk weight: 0 blocked, 1 normal, up to 255 (dearer).
    pub base: Vec<u8>,
    /// Ground distance from the centre in metres.
    pub height: Vec<f32>,
    /// Obstacles covering each cell (blocked while above 0).
    pub blocks: Vec<u16>,
    /// Smallest cell edge as an angle (radians; sphere) or in metres (flat), for
    /// line-of-sight steps.
    pub min_step: f32,
}

/// Local up on a flat grid.
const UP: [f32; 3] = [0.0, 1.0, 0.0];

impl Grid {
    /// Builds the geometry of a grid (all cells walkable at `radius`).
    pub fn new(n: u32, radius: f32) -> Self {
        let n = n.clamp(4, 1024);
        let w1 = warp(1.0);
        let mut bounds: Vec<f32> = (0..=n)
            .map(|k| warp(2.0 * k as f32 / n as f32 - 1.0) / w1)
            .collect();
        bounds[0] = -1.0;
        bounds[n as usize] = 1.0;
        let cells = 6 * (n * n) as usize;
        let mut g = Grid {
            n,
            radius,
            shape: Shape::Sphere { bounds },
            centre: Vec::with_capacity(cells),
            nbr: vec![[NONE; 8]; cells],
            len_mm: vec![[0; 8]; cells],
            base: vec![1; cells],
            height: vec![radius; cells],
            blocks: vec![0; cells],
            min_step: 0.0,
        };
        let mid = |b: &[f32], k: u32| (b[k as usize] + b[k as usize + 1]) * 0.5;
        for &[nrm, a, b] in &FACES {
            for j in 0..n {
                for i in 0..n {
                    let (uc, vc) = match &g.shape {
                        Shape::Sphere { bounds } => (mid(bounds, i), mid(bounds, j)),
                        Shape::Flat { .. } => (0.0, 0.0),
                    };
                    let d = add(nrm, add(scale(a, uc), scale(b, vc)));
                    // A face point is never zero (the face normal plus an in-face offset).
                    g.centre.push(norm(d).unwrap_or(nrm));
                }
            }
        }
        g.link();
        let mut min = f32::MAX;
        for c in 0..cells {
            for k in [1usize, 3, 4, 6] {
                let o = g.nbr[c][k];
                if o != NONE {
                    min = min.min(len(sub(g.centre[c], g.centre[o as usize])));
                }
            }
        }
        g.min_step = min;
        g
    }

    /// Builds a flat grid of `w × h` cells of `cell` metres (all walkable at height 0).
    pub fn flat(w: u32, h: u32, cell: f32, step: f32) -> Self {
        let (w, h) = (w.clamp(1, 4096), h.clamp(1, 4096));
        let cell = if cell > 0.0 { cell } else { 1.0 };
        let side_mm = (cell * 1000.0 + 0.5) as u32;
        let diag_mm = (cell * std::f32::consts::SQRT_2 * 1000.0 + 0.5) as u32;
        let cells = (w * h) as usize;
        let (x0, z0) = (-0.5 * w as f32 * cell, -0.5 * h as f32 * cell);
        let mut centre = Vec::with_capacity(cells);
        for j in 0..h {
            for i in 0..w {
                centre.push([x0 + (i as f32 + 0.5) * cell, 0.0, z0 + (j as f32 + 0.5) * cell]);
            }
        }
        let mut nbr = vec![[NONE; 8]; cells];
        let mut len_mm = vec![[0; 8]; cells];
        for j in 0..h as i32 {
            for i in 0..w as i32 {
                let c = (j * w as i32 + i) as usize;
                for (k, (di, dj)) in OFFSETS.iter().enumerate() {
                    let (ni, nj) = (i + di, j + dj);
                    if (0..w as i32).contains(&ni) && (0..h as i32).contains(&nj) {
                        nbr[c][k] = (nj * w as i32 + ni) as u32;
                        len_mm[c][k] = if *di != 0 && *dj != 0 { diag_mm } else { side_mm };
                    }
                }
            }
        }
        Grid {
            n: w,
            radius: 1.0,
            shape: Shape::Flat {
                w,
                h,
                cell,
                step: step.max(0.0),
                side_mm,
                diag_mm,
            },
            centre,
            nbr,
            len_mm,
            base: vec![1; cells],
            height: vec![0.0; cells],
            blocks: vec![0; cells],
            min_step: cell,
        }
    }

    /// Whether this is a flat grid.
    pub fn is_flat(&self) -> bool {
        matches!(self.shape, Shape::Flat { .. })
    }

    pub fn cells(&self) -> usize {
        self.centre.len()
    }

    /// Cell index of face `f`, column `i`, row `j` (a flat grid has one face, 0).
    pub fn index(&self, f: u32, i: u32, j: u32) -> u32 {
        match self.shape {
            Shape::Sphere { .. } => f * self.n * self.n + j * self.n + i,
            Shape::Flat { w, .. } => j * w + i,
        }
    }

    /// (face, i, j) of a cell.
    pub fn coords(&self, c: u32) -> (u32, u32, u32) {
        match self.shape {
            Shape::Sphere { .. } => {
                let nn = self.n * self.n;
                (c / nn, c % self.n, (c % nn) / self.n)
            }
            Shape::Flat { w, .. } => (0, c % w, c / w),
        }
    }

    /// Up at a local point: away from the centre (sphere) or local +Y (flat).
    #[inline]
    pub fn up(&self, p: [f32; 3]) -> [f32; 3] {
        match self.shape {
            Shape::Sphere { .. } => norm(p).unwrap_or(UP),
            Shape::Flat { .. } => UP,
        }
    }

    /// A flat grid's (column, row) of a local point, clamped to the rectangle.
    fn flat_ij(&self, p: [f32; 3]) -> (u32, u32) {
        let Shape::Flat { w, h, cell, .. } = self.shape else {
            return (0, 0);
        };
        let i = ((p[0] / cell + 0.5 * w as f32).floor() as i64).clamp(0, w as i64 - 1);
        let j = ((p[2] / cell + 0.5 * h as f32).floor() as i64).clamp(0, h as i64 - 1);
        (i as u32, j as u32)
    }

    /// A local point moved inside a flat grid's rectangle (unchanged on a sphere).
    pub fn clamp(&self, p: [f32; 3]) -> [f32; 3] {
        let Shape::Flat { w, h, cell, .. } = self.shape else {
            return p;
        };
        // Stay a millimetre inside so the point's cell is an edge cell, not outside.
        let (hx, hz) = (0.5 * w as f32 * cell - 1e-3, 0.5 * h as f32 * cell - 1e-3);
        [p[0].clamp(-hx, hx), p[1], p[2].clamp(-hz, hz)]
    }

    /// The cell a local point lies in: on a sphere the cell a (not necessarily unit)
    /// direction points into; on a flat grid the cell under the point (clamped to the edge).
    pub fn cell_of(&self, d: [f32; 3]) -> u32 {
        if self.is_flat() {
            let (i, j) = self.flat_ij(d);
            return self.index(0, i, j);
        }
        let (ax, ay, az) = (d[0].abs(), d[1].abs(), d[2].abs());
        let f = if ax >= ay && ax >= az {
            if d[0] >= 0.0 { 0 } else { 1 }
        } else if ay >= az {
            if d[1] >= 0.0 { 2 } else { 3 }
        } else if d[2] >= 0.0 {
            4
        } else {
            5
        };
        let [nrm, a, b] = FACES[f as usize];
        let t = dot(d, nrm);
        if t <= 0.0 {
            return 0; // zero vector
        }
        let (u, v) = (dot(d, a) / t, dot(d, b) / t);
        let i = self.axis(u);
        let j = self.axis(v);
        self.index(f, i, j)
    }

    fn axis(&self, u: f32) -> u32 {
        let Shape::Sphere { bounds } = &self.shape else {
            return 0;
        };
        let k = bounds.partition_point(|b| *b <= u);
        (k.saturating_sub(1) as u32).min(self.n - 1)
    }

    /// Fills `nbr` and `len_mm`, crossing face seams by reflecting the inner neighbour,
    /// and makes the graph symmetric.
    fn link(&mut self) {
        let n = self.n as i32;
        let cells = self.cells();
        for c in 0..cells as u32 {
            let (f, i, j) = self.coords(c);
            let mut out = [NONE; 8];
            for (k, (di, dj)) in OFFSETS.iter().enumerate() {
                let (ni, nj) = (i as i32 + di, j as i32 + dj);
                let o = if (0..n).contains(&ni) && (0..n).contains(&nj) {
                    self.index(f, ni as u32, nj as u32)
                } else {
                    // Mirror the cell on the other side of this one onto the next face.
                    let (mi, mj) = ((i as i32 - di).clamp(0, n - 1), (j as i32 - dj).clamp(0, n - 1));
                    let m = self.index(f, mi as u32, mj as u32) as usize;
                    let here = self.centre[c as usize];
                    let v = sub(scale(here, 2.0), self.centre[m]);
                    self.cell_of(v)
                };
                if o != c && !out.contains(&o) {
                    out[k] = o;
                }
            }
            self.nbr[c as usize] = out;
        }
        // Symmetry: an edge a -> b gets b -> a in a free slot.
        for c in 0..cells as u32 {
            for k in 0..8 {
                let o = self.nbr[c as usize][k];
                if o == NONE || self.nbr[o as usize].contains(&c) {
                    continue;
                }
                if let Some(slot) = self.nbr[o as usize].iter().position(|x| *x == NONE) {
                    self.nbr[o as usize][slot] = c;
                } else {
                    self.nbr[c as usize][k] = NONE;
                }
            }
        }
        for c in 0..cells {
            for k in 0..8 {
                let o = self.nbr[c][k];
                if o != NONE {
                    let l = len(sub(self.centre[c], self.centre[o as usize])) * self.radius * 1000.0;
                    self.len_mm[c][k] = (l + 0.5) as u32;
                }
            }
        }
    }

    /// Walk weight now (0 = blocked).
    #[inline]
    pub fn weight(&self, c: u32) -> u8 {
        if self.blocks[c as usize] > 0 {
            0
        } else {
            self.base[c as usize]
        }
    }

    /// Whether moving from `c` through neighbour slot `k` is allowed: the target is open and
    /// a diagonal does not cut a blocked corner.
    #[inline]
    pub fn can_step(&self, c: u32, k: usize) -> bool {
        let o = self.nbr[c as usize][k];
        if o == NONE || self.weight(o) == 0 {
            return false;
        }
        let (di, dj) = OFFSETS[k];
        if di != 0 && dj != 0 {
            let a = self.nbr[c as usize][if di < 0 { 3 } else { 4 }];
            let b = self.nbr[c as usize][if dj < 0 { 1 } else { 6 }];
            if (a != NONE && self.weight(a) == 0) || (b != NONE && self.weight(b) == 0) {
                return false;
            }
            if let Shape::Flat { step, .. } = self.shape
                && (self.too_high(c, a, step) || self.too_high(c, b, step))
            {
                return false;
            }
        }
        if let Shape::Flat { step, .. } = self.shape
            && self.too_high(c, o, step)
        {
            return false;
        }
        true
    }

    /// Whether the ground of `o` differs from that of `c` by more than `step` (flat grids).
    #[inline]
    fn too_high(&self, c: u32, o: u32, step: f32) -> bool {
        o != NONE && (self.height[o as usize] - self.height[c as usize]).abs() > step
    }

    /// Cost of the step `c` -> slot `k` (length times mean weight).
    #[inline]
    pub fn step_cost(&self, c: u32, k: usize) -> u64 {
        let o = self.nbr[c as usize][k];
        let w = self.weight(c).max(1) as u64 + self.weight(o) as u64;
        (self.len_mm[c as usize][k] as u64 * w).div_ceil(2)
    }

    /// Lower bound on the cost between two cells: chord length at weight 1 (sphere), or the
    /// octile distance in the same rounded millimetres as the edges (flat; exact on an open
    /// 8-way grid).
    #[inline]
    pub fn estimate(&self, a: u32, b: u32) -> u64 {
        if let Shape::Flat {
            w, side_mm, diag_mm, ..
        } = self.shape
        {
            let di = ((a % w) as i64 - (b % w) as i64).unsigned_abs();
            let dj = ((a / w) as i64 - (b / w) as i64).unsigned_abs();
            let (lo, hi) = (di.min(dj), di.max(dj));
            return (hi - lo) * side_mm as u64 + lo * diag_mm as u64;
        }
        let l = len(sub(self.centre[a as usize], self.centre[b as usize])) * self.radius * 999.0;
        l as u64
    }

    /// Tile of a cell (for change tracking).
    pub fn tile_of(&self, c: u32) -> u32 {
        let (f, i, j) = self.coords(c);
        let (pw, ph) = self.tiles_across();
        f * pw * ph + (j / TILE) * pw + i / TILE
    }

    /// Tiles per row and per column (of one face on a sphere).
    pub fn tiles_across(&self) -> (u32, u32) {
        match self.shape {
            Shape::Sphere { .. } => (self.n.div_ceil(TILE), self.n.div_ceil(TILE)),
            Shape::Flat { w, h, .. } => (w.div_ceil(TILE), h.div_ceil(TILE)),
        }
    }

    pub fn tiles(&self) -> usize {
        let (pw, ph) = self.tiles_across();
        let faces = if self.is_flat() { 1 } else { 6 };
        faces * (pw * ph) as usize
    }

    /// Ground distance from the centre under a local direction, blended from the cell and its
    /// four side neighbours by inverse squared distance.
    /// On a flat grid: the local Y of the ground under a local point, blended the same way
    /// from side neighbours within one step of the cell.
    pub fn ground(&self, d: [f32; 3]) -> f32 {
        let step = match self.shape {
            Shape::Flat { step, .. } => Some(step),
            Shape::Sphere { .. } => None,
        };
        let u = match step {
            Some(_) => [d[0], 0.0, d[2]],
            None => match norm(d) {
                Some(u) => u,
                None => return self.radius,
            },
        };
        let c = self.cell_of(u);
        let mut sum = 0.0;
        let mut wsum = 0.0;
        let mut take = |x: u32| {
            if let Some(step) = step
                && self.too_high(c, x, step)
            {
                return;
            }
            let e = sub(u, self.centre[x as usize]);
            let w = 1.0 / (dot(e, e) + 1e-9);
            sum += self.height[x as usize] * w;
            wsum += w;
        };
        take(c);
        for k in [1usize, 3, 4, 6] {
            let o = self.nbr[c as usize][k];
            if o != NONE {
                take(o);
            }
        }
        sum / wsum
    }

    /// Whether the great-circle (sphere) or straight (flat) line between two cells crosses
    /// only open cells, and on a flat grid no step higher than the grid's step.
    pub fn line_open(&self, a: u32, b: u32) -> bool {
        self.line_open_dirs(self.centre[a as usize], self.centre[b as usize])
    }

    /// Like [`Grid::line_open`] between two unit directions (sphere) or local points (flat).
    pub fn line_open_dirs(&self, pa: [f32; 3], pb: [f32; 3]) -> bool {
        if let Shape::Flat { step, .. } = self.shape {
            let (pa, pb) = ([pa[0], 0.0, pa[2]], [pb[0], 0.0, pb[2]]);
            let gap = sub(pb, pa);
            let steps = (len(gap) / (self.min_step * 0.5)) as u32 + 1;
            let mut prev = self.cell_of(pa);
            for s in 0..=steps {
                let c = self.cell_of(add(pa, scale(gap, s as f32 / steps as f32)));
                if self.weight(c) == 0 || self.too_high(prev, c, step) {
                    return false;
                }
                prev = c;
            }
            return true;
        }
        let gap = sub(pb, pa);
        let steps = (len(gap) / (self.min_step * 0.5)) as u32 + 1;
        for s in 0..=steps {
            let p = add(pa, scale(gap, s as f32 / steps as f32));
            if self.weight(self.cell_of(p)) == 0 {
                return false;
            }
        }
        true
    }

    /// Cells whose centres lie within `metres` (chord at the base radius) of direction `d`
    /// (sphere), or within `metres` of local point `d` across the plane (flat), found by a
    /// flood from its cell. Sorted.
    pub fn cells_within(&self, d: [f32; 3], metres: f32) -> Vec<u32> {
        let u = if self.is_flat() {
            [d[0], 0.0, d[2]]
        } else {
            match norm(d) {
                Some(u) => u,
                None => return Vec::new(),
            }
        };
        let r = metres / self.radius;
        let r2 = r * r;
        let start = self.cell_of(u);
        let mut out = vec![start];
        let mut seen = std::collections::BTreeSet::from([start]);
        let mut at = 0;
        while at < out.len() {
            let c = out[at];
            at += 1;
            for &o in &self.nbr[c as usize] {
                if o == NONE || seen.contains(&o) {
                    continue;
                }
                let e = sub(self.centre[o as usize], u);
                if dot(e, e) <= r2 {
                    seen.insert(o);
                    out.push(o);
                }
            }
        }
        out.sort_unstable();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_cell_maps_back_to_itself_and_neighbours_are_close_and_symmetric() {
        let g = Grid::new(16, 100.0);
        assert_eq!(g.cells(), 6 * 256);
        for c in 0..g.cells() as u32 {
            assert_eq!(g.cell_of(g.centre[c as usize]), c);
            let mut count = 0;
            for &o in &g.nbr[c as usize] {
                if o == NONE {
                    continue;
                }
                count += 1;
                assert!(g.nbr[o as usize].contains(&c), "{c} -> {o} not symmetric");
                let d = len(sub(g.centre[c as usize], g.centre[o as usize]));
                assert!(d < 3.0 * g.min_step, "neighbour too far: {d} vs {}", g.min_step);
            }
            assert!(count >= 7, "cell {c} has {count} neighbours");
        }
    }

    #[test]
    fn warp_keeps_cells_even() {
        let g = Grid::new(32, 1.0);
        let mut max = 0.0f32;
        for c in 0..g.cells() {
            let o = g.nbr[c][4];
            if o != NONE {
                max = max.max(len(sub(g.centre[c], g.centre[o as usize])));
            }
        }
        assert!(max / g.min_step < 1.8, "ratio {}", max / g.min_step);
    }
}
