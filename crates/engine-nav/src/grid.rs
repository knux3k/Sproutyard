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
//! A flat grid may hold more than one floor per column (decision 0488): `layers` copies of the
//! rectangle, cell `l·w·h + j·w + i`, each column's walkable heights top first and the rest
//! [`ABSENT`]. Neighbours are then linked by height (the floor within one step), not by slot.
//! Links (decision 0487) are extra one-way edges beside the eight neighbour slots, kept in a
//! sorted list that is empty unless the game placed some; so are per-cell cost percentages and
//! the distance to the nearest blocked cell that size classes read. Empty, a grid searches
//! exactly as before.
//!
//! Cells are spaced by a warped cube projection (tangent warp from a rational
//! approximation: cell edges differ by at most 1.8× instead of about 3× for a plain cube map),
//! computed with `+ - * /` and `sqrt` only, so every platform builds the same grid.

use engine_core::vmath::*;

/// No neighbour in this slot.
pub const NONE: u32 = u32::MAX;
/// Cells per tile side; tiles are the unit of change tracking.
pub const TILE: u32 = 16;

/// Height of a floor slot with no floor (layered flat grids).
pub const ABSENT: f32 = -1.0e30;

/// A link edge: from cell, to cell, cost in millimetres at weight 1.
pub type Edge = (u32, u32, u64);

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
    /// -1 to 1. `hints` cuts -1 to 1 into even slices and names a boundary near each, where
    /// the search for a point's cell starts (decision 0954).
    Sphere { bounds: Vec<f32>, hints: Vec<u16> },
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
        /// Floors per column (decision 0488); 1 is a plain heightfield.
        layers: u32,
    },
}

/// For each of some even slices of -1 to 1, how many of `bounds` lie at or under its lower
/// edge. Two slices a cell: a cell is at most a few slices wide, so a search from the hint
/// takes a step or two.
fn axis_hints(bounds: &[f32]) -> Vec<u16> {
    let slices = 2 * bounds.len();
    (0..slices)
        .map(|s| {
            let edge = s as f32 * 2.0 / slices as f32 - 1.0;
            bounds.partition_point(|b| *b <= edge).min(u16::MAX as usize) as u16
        })
        .collect()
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
    /// Link edges (decision 0487) sorted by (from, to), and the same sorted by (to, from) for
    /// searches that start at the goal. Empty: no links.
    pub links: Vec<Edge>,
    pub links_in: Vec<Edge>,
    /// Step cost in percent per cell (100 = normal; `NavCost`, decision 0487), and its least
    /// value (the estimate scales by it). Empty: every cell 100.
    pub cost_pct: Vec<u16>,
    pub min_pct: u16,
    /// Millimetres from each cell's centre to the nearest blocked cell's centre, known up to
    /// `wall_cap` (beyond: `u32::MAX`), for agents that keep more clearance (`NavSize`).
    /// Empty until such an agent or query asks.
    pub wall_mm: Vec<u32>,
    pub wall_cap: u32,
}

/// Local up on a flat grid.
const UP: [f32; 3] = [0.0, 1.0, 0.0];

/// How far above a floor plus one step a point may be and still stand on it (metres).
const FLOOR_SLACK: f32 = 0.05;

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
        let hints = axis_hints(&bounds);
        let cells = 6 * (n * n) as usize;
        let mut g = Grid {
            n,
            radius,
            shape: Shape::Sphere { bounds, hints },
            centre: Vec::with_capacity(cells),
            nbr: vec![[NONE; 8]; cells],
            len_mm: vec![[0; 8]; cells],
            base: vec![1; cells],
            height: vec![radius; cells],
            blocks: vec![0; cells],
            min_step: 0.0,
            links: Vec::new(),
            links_in: Vec::new(),
            cost_pct: Vec::new(),
            min_pct: 100,
            wall_mm: Vec::new(),
            wall_cap: 0,
        };
        let mid = |b: &[f32], k: u32| (b[k as usize] + b[k as usize + 1]) * 0.5;
        for &[nrm, a, b] in &FACES {
            for j in 0..n {
                for i in 0..n {
                    let (uc, vc) = match &g.shape {
                        Shape::Sphere { bounds, .. } => (mid(bounds, i), mid(bounds, j)),
                        Shape::Flat { .. } => (0.0, 0.0),
                    };
                    let d = add(nrm, add(scale(a, uc), scale(b, vc)));
                    // A face point is never zero (the face normal plus an in-face offset).
                    g.centre.push(norm(d).unwrap_or(nrm));
                }
            }
        }
        g.link_sphere();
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
                layers: 1,
            },
            centre,
            nbr,
            len_mm,
            base: vec![1; cells],
            height: vec![0.0; cells],
            blocks: vec![0; cells],
            min_step: cell,
            links: Vec::new(),
            links_in: Vec::new(),
            cost_pct: Vec::new(),
            min_pct: 100,
            wall_mm: Vec::new(),
            wall_cap: 0,
        }
    }

    /// A flat grid with up to `layers` floors per column (decision 0488). Until it is probed
    /// every column has one floor at height 0 (layer 0); the other layers are absent.
    pub fn flat_floors(w: u32, h: u32, cell: f32, step: f32, layers: u32) -> Self {
        let mut g = Self::flat(w, h, cell, step);
        let layers = layers.clamp(1, 8);
        if layers == 1 {
            return g;
        }
        let one = g.cells();
        if let Shape::Flat { layers: l, .. } = &mut g.shape {
            *l = layers;
        }
        for _ in 1..layers {
            g.centre.extend_from_within(..one);
            g.nbr.extend(std::iter::repeat_n([NONE; 8], one));
            g.len_mm.extend(std::iter::repeat_n([0; 8], one));
            g.base.extend(std::iter::repeat_n(0, one));
            g.height.extend(std::iter::repeat_n(ABSENT, one));
            g.blocks.extend(std::iter::repeat_n(0, one));
        }
        g.relink_floors(None);
        g
    }

    /// Floors per column (1 on a sphere or a plain flat grid).
    #[inline]
    pub fn layers(&self) -> u32 {
        match self.shape {
            Shape::Flat { layers, .. } => layers,
            Shape::Sphere { .. } => 1,
        }
    }

    /// Whether a cell holds a floor (always, but in a layered grid's empty slots).
    #[inline]
    pub fn present(&self, c: u32) -> bool {
        self.height[c as usize] > ABSENT * 0.5
    }

    /// A flat grid's column of a cell (the cell itself on one floor or a sphere).
    #[inline]
    pub fn column(&self, c: u32) -> u32 {
        match self.shape {
            Shape::Flat { w, h, .. } => c % (w * h),
            Shape::Sphere { .. } => c,
        }
    }

    /// The floor of column `col` that a point at local height `y` stands on: the highest
    /// floor no more than a step above it, else the lowest floor.
    fn floor_at(&self, col: u32, y: f32) -> u32 {
        let Shape::Flat {
            w, h, step, layers, ..
        } = self.shape
        else {
            return col;
        };
        if layers <= 1 {
            return col;
        }
        let mut best: Option<(f32, u32)> = None;
        let mut low: Option<(f32, u32)> = None;
        for l in 0..layers {
            let c = l * w * h + col;
            if !self.present(c) {
                continue;
            }
            let hc = self.height[c as usize];
            if hc <= y + step + FLOOR_SLACK && best.is_none_or(|b| hc > b.0) {
                best = Some((hc, c));
            }
            if low.is_none_or(|b| hc < b.0) {
                low = Some((hc, c));
            }
        }
        best.or(low).map_or(col, |b| b.1)
    }

    /// Links each floor cell of a layered grid (in a column rectangle, `None`: all) to the floor
    /// of each neighbouring column within one step of it, and sets its centre's height. A
    /// no-op on one floor.
    pub fn relink_floors(&mut self, rect: Option<[u32; 4]>) {
        let Shape::Flat {
            w,
            h,
            step,
            layers,
            side_mm,
            diag_mm,
            ..
        } = self.shape
        else {
            return;
        };
        if layers <= 1 {
            return;
        }
        let wh = w * h;
        let [i0, j0, i1, j1] = rect.unwrap_or([0, 0, w - 1, h - 1]);
        for l in 0..layers {
            for j in j0..=j1.min(h - 1) {
                for i in i0..=i1.min(w - 1) {
                    let c = l * wh + j * w + i;
                    let mut out = [NONE; 8];
                    let mut lens = [0; 8];
                    let here = self.present(c);
                    let hc = self.height[c as usize];
                    self.centre[c as usize][1] = if here { hc } else { 0.0 };
                    if here {
                        for (k, (di, dj)) in OFFSETS.iter().enumerate() {
                            let (ni, nj) = (i as i64 + *di as i64, j as i64 + *dj as i64);
                            if ni < 0 || nj < 0 || ni >= w as i64 || nj >= h as i64 {
                                continue;
                            }
                            let col = nj as u32 * w + ni as u32;
                            let mut best: Option<(f32, u32)> = None;
                            for m in 0..layers {
                                let o = m * wh + col;
                                if !self.present(o) {
                                    continue;
                                }
                                let d = (self.height[o as usize] - hc).abs();
                                if d <= step && best.is_none_or(|b| d < b.0) {
                                    best = Some((d, o));
                                }
                            }
                            if let Some((_, o)) = best {
                                out[k] = o;
                                lens[k] = if *di != 0 && *dj != 0 { diag_mm } else { side_mm };
                            }
                        }
                    }
                    self.nbr[c as usize] = out;
                    self.len_mm[c as usize] = lens;
                }
            }
        }
    }

    /// Sets the link edges (decision 0487); the cheapest edge between two cells wins.
    pub fn set_links(&mut self, mut edges: Vec<Edge>) {
        edges.sort_unstable();
        edges.dedup_by_key(|e| (e.0, e.1));
        let mut back = edges.clone(); // the same edges in the second order the searches need
        back.sort_unstable_by_key(|e| (e.1, e.0));
        self.links = edges;
        self.links_in = back;
    }

    /// Link edges leaving `c`.
    #[inline]
    pub fn links_from(&self, c: u32) -> &[Edge] {
        let a = self.links.partition_point(|e| e.0 < c);
        let b = self.links.partition_point(|e| e.0 <= c);
        &self.links[a..b]
    }

    /// Link edges arriving at `c`.
    #[inline]
    pub fn links_to(&self, c: u32) -> &[Edge] {
        let a = self.links_in.partition_point(|e| e.1 < c);
        let b = self.links_in.partition_point(|e| e.1 <= c);
        &self.links_in[a..b]
    }

    /// The cost of the link edge `a` -> `b`, if there is one.
    #[inline]
    pub fn link(&self, a: u32, b: u32) -> Option<u64> {
        if self.links.is_empty() {
            return None;
        }
        self.links_from(a).iter().find(|e| e.1 == b).map(|e| e.2)
    }

    /// Sets the per-cell cost percentages (empty: all 100).
    pub fn set_cost_pct(&mut self, pct: Vec<u16>) {
        self.min_pct = pct.iter().copied().min().unwrap_or(100).max(1);
        self.cost_pct = pct;
    }

    /// Measures each cell's distance to the nearest blocked cell, up to `cap` millimetres
    /// along the grid's edges (a Dijkstra from the blocked cells next to open ones, so the
    /// cost is in the cells near walls).
    pub fn update_wall_mm(&mut self, cap: u32) {
        let n = self.cells();
        let mut d = vec![u32::MAX; n];
        let mut heap = std::collections::BinaryHeap::new();
        for c in 0..n as u32 {
            if self.weight(c) == 0
                && self.nbr[c as usize]
                    .iter()
                    .any(|&o| o != NONE && self.weight(o) > 0)
            {
                d[c as usize] = 0;
                heap.push(std::cmp::Reverse((0u32, c)));
            }
        }
        while let Some(std::cmp::Reverse((dc, c))) = heap.pop() {
            if dc > d[c as usize] {
                continue;
            }
            for k in 0..8 {
                let o = self.nbr[c as usize][k];
                if o == NONE || self.weight(o) == 0 {
                    continue;
                }
                let nd = dc.saturating_add(self.len_mm[c as usize][k]);
                if nd <= cap && nd < d[o as usize] {
                    d[o as usize] = nd;
                    heap.push(std::cmp::Reverse((nd, o)));
                }
            }
        }
        self.wall_mm = d;
        self.wall_cap = cap;
    }

    /// Whether an agent that keeps `clear` millimetres more from blocked cells may stand in
    /// `c` (0: whether `c` is open).
    #[inline]
    pub fn open_for(&self, c: u32, clear: u32) -> bool {
        self.weight(c) > 0 && (clear == 0 || self.wall_mm.get(c as usize).is_none_or(|&m| m > clear))
    }

    /// Whether this is a flat grid.
    pub fn is_flat(&self) -> bool {
        matches!(self.shape, Shape::Flat { .. })
    }

    pub fn cells(&self) -> usize {
        self.centre.len()
    }

    /// Cell index of face `f`, column `i`, row `j` (on a flat grid `f` is the floor layer).
    pub fn index(&self, f: u32, i: u32, j: u32) -> u32 {
        match self.shape {
            Shape::Sphere { .. } => f * self.n * self.n + j * self.n + i,
            Shape::Flat { w, h, .. } => f * w * h + j * w + i,
        }
    }

    /// (face, i, j) of a cell (on a flat grid the face is the floor layer).
    pub fn coords(&self, c: u32) -> (u32, u32, u32) {
        match self.shape {
            Shape::Sphere { .. } => {
                let nn = self.n * self.n;
                (c / nn, c % self.n, (c % nn) / self.n)
            }
            Shape::Flat { w, h, .. } => (c / (w * h), c % w, (c % (w * h)) / w),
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
        // A cast cuts toward zero, not down, but the two differ only for numbers below zero,
        // which both clamp to 0 (NaN casts to 0, infinities saturate): the same cells as
        // `floor`, which is a library call on baseline x86-64 and was a tenth of a route.
        let i = ((p[0] / cell + 0.5 * w as f32) as i64).clamp(0, w as i64 - 1);
        let j = ((p[2] / cell + 0.5 * h as f32) as i64).clamp(0, h as i64 - 1);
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
    /// direction points into; on a flat grid the cell under the point (clamped to the edge),
    /// on the floor the point's height stands on when there are several.
    pub fn cell_of(&self, d: [f32; 3]) -> u32 {
        if self.is_flat() {
            let (i, j) = self.flat_ij(d);
            return self.floor_at(self.index(0, i, j), d[1]);
        }
        // The face, and the point's part along its normal and its two axes: `FACES` written out,
        // since every one of them is an axis and a dot product with it only picks a number.
        let [x, y, z] = d;
        let (ax, ay, az) = (x.abs(), y.abs(), z.abs());
        let (f, t, a, b) = if ax >= ay && ax >= az {
            if x >= 0.0 { (0, x, -z, y) } else { (1, -x, z, y) }
        } else if ay >= az {
            if y >= 0.0 { (2, y, x, -z) } else { (3, -y, x, z) }
        } else if z >= 0.0 {
            (4, z, x, y)
        } else {
            (5, -z, -x, y)
        };
        if t <= 0.0 {
            return 0; // zero vector
        }
        let (u, v) = (a / t, b / t);
        let i = self.axis(u);
        let j = self.axis(v);
        self.index(f, i, j)
    }

    fn axis(&self, u: f32) -> u32 {
        let Shape::Sphere { bounds, hints } = &self.shape else {
            return 0;
        };
        // The number of boundaries at or under `u`, as `partition_point` finds it, walked to
        // from the hint: the halving search was an eighth of a round crowd's step. The hint is
        // only a start, so rounding in the slice cannot change the cell. A cast takes a number
        // under -1 and NaN to slice 0.
        let slice = ((u + 1.0) * (0.5 * hints.len() as f32)) as usize;
        let mut k = hints.get(slice).or(hints.last()).map_or(0, |&h| h as usize);
        while k > 0 && bounds[k - 1] > u {
            k -= 1;
        }
        while k < bounds.len() && bounds[k] <= u {
            k += 1;
        }
        (k.saturating_sub(1) as u32).min(self.n - 1)
    }

    /// Fills `nbr` and `len_mm`, crossing face seams by reflecting the inner neighbour,
    /// and makes the graph symmetric.
    fn link_sphere(&mut self) {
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
        self.can_step_for(c, k, 0)
    }

    /// [`Grid::can_step`] for an agent that keeps `clear` millimetres more from blocked cells.
    #[inline]
    pub fn can_step_for(&self, c: u32, k: usize, clear: u32) -> bool {
        let o = self.nbr[c as usize][k];
        if o == NONE || !self.open_for(o, clear) {
            return false;
        }
        let (di, dj) = OFFSETS[k];
        if di != 0 && dj != 0 {
            let a = self.nbr[c as usize][if di < 0 { 3 } else { 4 }];
            let b = self.nbr[c as usize][if dj < 0 { 1 } else { 6 }];
            if (a != NONE && !self.open_for(a, clear)) || (b != NONE && !self.open_for(b, clear)) {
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

    /// Cost of the step `c` -> slot `k` (length times mean weight, and times the mean cost
    /// percentage where `NavCost` painted cells).
    #[inline]
    pub fn step_cost(&self, c: u32, k: usize) -> u64 {
        let o = self.nbr[c as usize][k];
        if self.cost_pct.is_empty() {
            let w = self.weight(c).max(1) as u64 + self.weight(o) as u64;
            return (self.len_mm[c as usize][k] as u64 * w).div_ceil(2);
        }
        let (pc, po) = (self.cost_pct[c as usize] as u64, self.cost_pct[o as usize] as u64);
        let w = self.weight(c).max(1) as u64 * pc + self.weight(o) as u64 * po;
        (self.len_mm[c as usize][k] as u64 * w).div_ceil(200)
    }

    /// Lower bound on the cost between two cells: chord length at weight 1 (sphere), or the
    /// octile distance in the same rounded millimetres as the edges (flat; exact on an open
    /// 8-way grid).
    /// Scaled by the least cost percentage where `NavCost` painted cells cheaper.
    #[inline]
    pub fn estimate(&self, a: u32, b: u32) -> u64 {
        let est = self.estimate_plain(a, b);
        if self.cost_pct.is_empty() {
            est
        } else {
            est * self.min_pct as u64 / 100
        }
    }

    /// How near cell `a` is to `b` when a search settles for the closest place: the estimate,
    /// plus the height between them on a layered grid (so the floor under a goal upstairs is
    /// not as near as the goal's own floor).
    #[inline]
    pub fn nearness(&self, a: u32, b: u32) -> u64 {
        let est = self.estimate(a, b);
        if self.layers() <= 1 {
            return est;
        }
        let dy = (self.height[a as usize] - self.height[b as usize]).abs();
        est + (dy * 1000.0) as u64
    }

    #[inline]
    fn estimate_plain(&self, a: u32, b: u32) -> u64 {
        if let Shape::Flat {
            w, side_mm, diag_mm, ..
        } = self.shape
        {
            let (a, b) = (self.column(a), self.column(b));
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

    /// Cells per row and per column (of one face on a sphere, of one floor on a flat grid).
    pub fn face_size(&self) -> (u32, u32) {
        match self.shape {
            Shape::Sphere { .. } => (self.n, self.n),
            Shape::Flat { w, h, .. } => (w, h),
        }
    }

    pub fn tiles(&self) -> usize {
        let (pw, ph) = self.tiles_across();
        let faces = if self.is_flat() { self.layers() as usize } else { 6 };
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
        // A flat grid's point keeps its height to pick its floor (one floor: ignored).
        let c = self.cell_of(if step.is_some() { d } else { u });
        let mut sum = 0.0;
        let mut wsum = 0.0;
        let mut take = |x: u32| {
            if let Some(step) = step
                && self.too_high(c, x, step)
            {
                return;
            }
            let mut e = sub(u, self.centre[x as usize]);
            if step.is_some() {
                e[1] = 0.0; // a floor's centre carries its height
            }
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
        self.line_open_for(a, b, 0)
    }

    /// [`Grid::line_open`] for an agent that keeps `clear` millimetres more from blocked cells.
    pub fn line_open_for(&self, a: u32, b: u32, clear: u32) -> bool {
        if self.layers() > 1 {
            return self.trace(self.centre[a as usize], self.centre[b as usize], clear) == Some(b);
        }
        self.line_open_dirs_for(self.centre[a as usize], self.centre[b as usize], clear)
    }

    /// Like [`Grid::line_open`] between two unit directions (sphere) or local points (flat).
    pub fn line_open_dirs(&self, pa: [f32; 3], pb: [f32; 3]) -> bool {
        self.line_open_dirs_for(pa, pb, 0)
    }

    /// Walks a layered grid's floors from local point `pa` toward `pb` across the plane,
    /// column by column through linked neighbours: the cell it ends in, or `None` when the
    /// way leaves the floor or meets a closed cell.
    fn trace(&self, pa: [f32; 3], pb: [f32; 3], clear: u32) -> Option<u32> {
        let (qa, qb) = ([pa[0], 0.0, pa[2]], [pb[0], 0.0, pb[2]]);
        let gap = sub(qb, qa);
        let steps = (len(gap) / (self.min_step * 0.5)) as u32 + 1;
        let mut at = self.cell_of(pa);
        if !self.open_for(at, clear) {
            return None;
        }
        for s in 1..=steps {
            let (i, j) = self.flat_ij(add(qa, scale(gap, s as f32 / steps as f32)));
            let col = self.index(0, i, j);
            if self.column(at) == col {
                continue;
            }
            at = self.nbr[at as usize]
                .iter()
                .copied()
                .find(|&o| o != NONE && self.column(o) == col)?;
            if !self.open_for(at, clear) {
                return None;
            }
        }
        Some(at)
    }

    /// [`Grid::line_open_dirs`] for an agent that keeps `clear` millimetres more from blocked
    /// cells. On a layered grid the line must stay on one connected floor and end on the floor
    /// `pb` stands on.
    pub fn line_open_dirs_for(&self, pa: [f32; 3], pb: [f32; 3], clear: u32) -> bool {
        if self.layers() > 1 {
            return self.trace(pa, pb, clear) == Some(self.cell_of(pb));
        }
        if let Shape::Flat { step, .. } = self.shape {
            let (pa, pb) = ([pa[0], 0.0, pa[2]], [pb[0], 0.0, pb[2]]);
            let gap = sub(pb, pa);
            let steps = (len(gap) / (self.min_step * 0.5)) as u32 + 1;
            let mut prev = self.cell_of(pa);
            for s in 0..=steps {
                let c = self.cell_of(add(pa, scale(gap, s as f32 / steps as f32)));
                if !self.open_for(c, clear) || self.too_high(prev, c, step) {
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
            if !self.open_for(self.cell_of(p), clear) {
                return false;
            }
        }
        true
    }

    /// What walking the straight line between two cells costs, in the units of
    /// [`Grid::step_cost`] (millimetres times weight and cost percentage), sampled every half
    /// cell. Smoothing compares it with the route it would replace where `NavCost` painted
    /// cells (decision 0487), so a route bent round mud is not pulled straight through it.
    pub fn line_cost(&self, a: u32, b: u32) -> u64 {
        let (pa, pb) = (self.centre[a as usize], self.centre[b as usize]);
        let gap = sub(pb, pa);
        let across = if self.is_flat() {
            [gap[0], 0.0, gap[2]]
        } else {
            gap
        };
        let steps = (len(across) / (self.min_step * 0.5)) as u32 + 1;
        let seg_mm = (len(across) * self.radius * 1000.0 / steps as f32) as u64;
        let mut total = 0u64;
        for s in 0..steps {
            // A flat point keeps its height to stay on its floor.
            let c = self.cell_of(add(pa, scale(gap, (s as f32 + 0.5) / steps as f32)));
            let pct = self.cost_pct.get(c as usize).copied().unwrap_or(100) as u64;
            total += seg_mm * self.weight(c).max(1) as u64 * pct / 100;
        }
        total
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
        let flat = self.is_flat();
        // A flat grid's point keeps its height to pick its floor (one floor: ignored).
        let start = self.cell_of(if flat { d } else { u });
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
                let mut e = sub(self.centre[o as usize], u);
                if flat {
                    e[1] = 0.0; // a floor's centre carries its height
                }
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

    /// A round grid's cell lookup from a hint gives the cells the halving search gave: on the
    /// cell edges, a float to each side, between them, outside a face and for no number at all.
    #[test]
    fn round_cells_from_a_hint_are_the_cells_by_halving() {
        for n in [4u32, 7, 64, 128, 1000] {
            let g = Grid::new(n, 1000.0);
            let Shape::Sphere { bounds, .. } = &g.shape else {
                panic!("a round grid");
            };
            let mut us = vec![
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
                -0.0,
                f32::MIN,
                f32::MAX,
            ];
            for &b in bounds {
                us.extend([b, b.next_up(), b.next_down()]);
            }
            for k in -3000..=3000 {
                us.push(k as f32 / 2900.0);
            }
            for u in us {
                let k = bounds.partition_point(|b| *b <= u);
                let want = (k.saturating_sub(1) as u32).min(n - 1);
                assert_eq!(g.axis(u), want, "{u} of {n}");
            }
        }
    }

    /// The faces written out in `cell_of` are those of `FACES`: every cell's centre is in it,
    /// and points on the edges and corners between faces go where the dot products put them.
    #[test]
    fn a_point_finds_the_face_and_cell_of_the_table() {
        let g = Grid::new(16, 1000.0);
        let by_table = |d: [f32; 3]| {
            let (ax, ay, az) = (d[0].abs(), d[1].abs(), d[2].abs());
            let f = if ax >= ay && ax >= az {
                usize::from(d[0] < 0.0)
            } else if ay >= az {
                2 + usize::from(d[1] < 0.0)
            } else {
                4 + usize::from(d[2] < 0.0)
            };
            let [nrm, a, b] = FACES[f];
            let t = dot(d, nrm);
            if t <= 0.0 {
                return 0;
            }
            g.index(f as u32, g.axis(dot(d, a) / t), g.axis(dot(d, b) / t))
        };
        for (c, &d) in g.centre.iter().enumerate() {
            assert_eq!(g.cell_of(d), c as u32);
        }
        let steps = [-1.0f32, -0.99, -0.5, -0.1, -0.0, 0.0, 0.1, 0.5, 0.99, 1.0];
        for x in steps {
            for y in steps {
                for z in steps {
                    let d = [x, y, z].map(|v| v * 1000.0);
                    assert_eq!(g.cell_of(d), by_table(d), "{d:?}");
                }
            }
        }
    }

    /// A flat grid's cell lookup with a cast gives the cells `floor` gave, for points inside,
    /// on cell edges, just past the grid's edges, far off it and not numbers at all.
    #[test]
    fn flat_cells_by_cast_are_the_cells_by_floor() {
        let floor_ij = |w: u32, h: u32, cell: f32, p: [f32; 3]| {
            let i = ((p[0] / cell + 0.5 * w as f32).floor() as i64).clamp(0, w as i64 - 1);
            let j = ((p[2] / cell + 0.5 * h as f32).floor() as i64).clamp(0, h as i64 - 1);
            (i as u32, j as u32)
        };
        for (w, h, cell) in [(512u32, 512u32, 1.0f32), (37, 9, 0.25), (1, 1, 3.0)] {
            let g = Grid::flat(w, h, cell, 0.5);
            let half = 0.5 * w.max(h) as f32 * cell;
            let mut xs: Vec<f32> = vec![
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
                -0.0,
                0.0,
                f32::MIN,
                f32::MAX,
            ];
            for k in -2000..=2000 {
                let x = k as f32 / 1000.0 * (half + 2.0 * cell);
                xs.extend([x, x.next_up(), x.next_down()]);
            }
            for k in -40..=40 {
                let edge = k as f32 * cell * 0.5;
                xs.extend([edge, edge.next_up(), edge.next_down()]);
            }
            for &x in &xs {
                for &z in [xs[7 + (x.to_bits() as usize % (xs.len() - 7))], x, -x].iter() {
                    let p = [x, 0.0, z];
                    assert_eq!(g.flat_ij(p), floor_ij(w, h, cell, p), "{p:?} on {w}x{h}");
                }
            }
        }
    }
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

    /// The clamp keeps a point a millimetre inside a flat grid on all four sides, and the
    /// plain estimate is the side steps left over plus the diagonal ones.
    #[test]
    fn a_flat_grid_clamps_points_inside_and_estimates_by_octiles() {
        let g = Grid::flat(8, 4, 2.0, 0.5);
        assert_eq!(g.clamp([100.0, 5.0, 100.0]), [7.999, 5.0, 3.999]);
        assert_eq!(g.clamp([-100.0, 5.0, -100.0]), [-7.999, 5.0, -3.999]);
        assert_eq!(g.clamp([1.0, 0.0, -1.0]), [1.0, 0.0, -1.0]);
        // Five across and two down: two diagonals and three sides.
        let (a, b) = (g.index(0, 1, 1), g.index(0, 6, 3));
        let Shape::Flat { side_mm, diag_mm, .. } = g.shape else {
            panic!("a flat grid");
        };
        let want = 3 * side_mm as u64 + 2 * diag_mm as u64;
        assert_eq!(g.estimate_plain(a, b), want);
        assert_eq!(g.estimate_plain(b, a), want);
    }
}
