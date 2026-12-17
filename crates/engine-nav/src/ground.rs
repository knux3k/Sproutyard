//! Navigation that follows the ground as it changes (decision 0494, package NAV-6).
//!
//! A flat 3D [`crate::NavArea`] with a [`NavGround`] beside it takes its ground from the core ground
//! seam ([`GroundAccess`], filled by the terrain module) instead of box casts: heights and
//! layer weights of a rectangle of cells, read into one reused buffer. Each tick the seam
//! lists the rectangles whose ground changed (a stroke, a tile loaded or unloaded); the area
//! queues the cells under them, oldest first, and re-reads at most
//! [`NavGround::cells_per_tick`] of them in the effects stage, so a large dig is spread over
//! ticks and a still ground costs nothing. Cells over no ground (a tile not loaded, past the
//! terrain's edge) are blocked; an agent whose goal lies there gets the closest reachable
//! place and a [`NavGroundEdge`].
//!
//! A round [`crate::NavSurface`] with a `NavGround` (NAV-7, decision 0359) reads the same seam
//! one cell at a time: each cell's centre is carried onto the round world's face strip by the
//! cube map of `engine_core::round` and the strip's face side the ground module gives
//! ([`GroundFaces`]); its height is the seam's height above the sphere there. A cell over no
//! ground keeps the last ground it read (a cell never read stands on the sphere and stays
//! open), so a crowd is not walled in when tiles unload behind it.
//!
//! Memory: the area's `GroundRt` (inside its `Surface`) owns the queue and one cost per cell;
//! a read borrows the world immutably and writes into the surface's own arrays. The queue is
//! bounded ([`MAX_QUEUE`]); rectangles past it are merged into the newest entry.

use crate::{Kind, Surface, grid, update_ledges, update_walls};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::ground::{GroundAccess, GroundFaces, GroundRead, GroundRect, NO_GROUND};
use engine_core::round::{FACES, Sphere};
use engine_core::spatial::Vec3;
use engine_core::vmath::{add, len, qconj, qrot, scale, sub};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Cells re-read per tick when [`NavGround::cells_per_tick`] is 0.
pub const DEFAULT_CELLS_PER_TICK: u32 = 2048;
/// Rectangles waiting per area at most; a further one is merged into the newest.
pub const MAX_QUEUE: usize = 256;
/// Cost percentages are clamped like `NavCost` (0.1 to 50 times normal).
const MIN_PCT: i64 = 10;
const MAX_PCT: i64 = 5000;

/// Beside a flat 3D `NavArea` (one floor, not 2D): its ground comes from the ground
/// seam (a `Terrain` or `TerrainTiles`) instead of box casts, and follows the ground as it is
/// dug, raised, painted, loaded and unloaded (decision 0494). Colliders standing on the ground
/// are not seen: block them with a `NavObstacle`. The area may turn about Y only; its local
/// height is the world height minus the entity's Y.
///
/// Beside a `NavSurface` on a round world (`RoundWorld`, round `TerrainTiles`; decision
/// 0359): each cell's ground is the tiles' height above the sphere at the cell's centre, read
/// face by face, and followed the same way. The surface's entity stands at the planet's
/// centre. Over tiles not loaded a cell keeps the last ground it read; one never read stands
/// on the sphere at the surface's `radius`, open, so routes still cross it.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct NavGround {
    /// Cells re-read per tick at most, oldest change first (0: 2,048). A change is never
    /// dropped: what does not fit waits for the next tick.
    pub cells_per_tick: u32,
    /// Which of each ground layer's numbers is its step cost in percent (100 normal, 200 twice
    /// as dear, 0 or less not walkable); a cell's cost is the mean of its layers' by weight,
    /// and a cell whose heaviest layer is not walkable is blocked. -1: layers change nothing.
    pub cost_number: i32,
}

impl Default for NavGround {
    fn default() -> Self {
        Self {
            cells_per_tick: DEFAULT_CELLS_PER_TICK,
            cost_number: -1,
        }
    }
}

/// Written by navigation on an agent whose goal lies where its `NavGround` area has no
/// ground (a tile not loaded, past the terrain, outside the area): the route ends at the last
/// reachable ground before it, the status is `Partial` on the way and `Unreachable` there.
/// Removed once the goal is on ground again or the agent has another status.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct NavGroundEdge {
    /// The goal this was written for.
    pub goal: Vec3,
}

/// A rectangle of cells, inclusive: `[i0, j0, i1, j1]`.
pub(crate) type CellRect = [u32; 4];

/// A ground-following area's runtime.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct GroundRt {
    /// Changed cells waiting to be read, oldest first.
    pub queue: VecDeque<CellRect>,
    /// Per cell: 0 no ground there, else the step cost in percent (100 normal).
    pub pct: Vec<u16>,
    /// Whether any cell's cost is other than 100 (costs go into the grid only then).
    pub costly: bool,
    /// Cells were read since the last navigation step: its routes check them (kept in a
    /// snapshot, which falls between the read and that step).
    pub read: bool,
}

/// What [`read_rect`] reuses between calls (heights with a one-cell border, layer weights).
#[derive(Default)]
pub(crate) struct Scratch {
    heights: Vec<i64>,
    weights: Vec<[u8; 4]>,
    numbers: Vec<i64>,
}

impl GroundRt {
    pub fn new(cells: usize) -> Self {
        Self {
            queue: VecDeque::new(),
            pct: vec![0; cells],
            costly: false,
            read: false,
        }
    }

    /// Queues `r` unless a waiting rectangle already holds it; past [`MAX_QUEUE`] it is merged
    /// into the newest, so memory stays bounded and nothing is lost.
    pub fn push(&mut self, r: CellRect) {
        if self.queue.iter().any(|q| contains(*q, r)) {
            return;
        }
        if self.queue.len() >= MAX_QUEUE
            && let Some(last) = self.queue.back_mut()
        {
            *last = [
                last[0].min(r[0]),
                last[1].min(r[1]),
                last[2].max(r[2]),
                last[3].max(r[3]),
            ];
            return;
        }
        self.queue.push_back(r);
    }
}

fn contains(a: CellRect, b: CellRect) -> bool {
    a[0] <= b[0] && a[1] <= b[1] && a[2] >= b[2] && a[3] >= b[3]
}

/// The ground spec of a surface, when it follows the ground.
pub(crate) fn spec(s: &Surface) -> Option<NavGround> {
    match s.kind {
        Kind::Flat { ground, .. } => ground,
        Kind::Round { ground, .. } => ground,
    }
}

/// How a round surface's cells find the ground strip (decision 0359): the round world's cube
/// map and the strip's face side in mm. Plain data, worked out once per surface.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RoundMap {
    sphere: Sphere,
    face_mm: i64,
}

/// The map for this world, or `None` while the ground is not round (yet).
fn round_map(world: &World) -> Option<RoundMap> {
    let face_mm = GroundFaces::face_mm(world).filter(|&m| m > 0)?;
    let (_, rw, _) = engine_core::round::round_world(world)?;
    Some(RoundMap {
        sphere: Sphere::new(f64::from(rw.radius_m), face_mm as f64 / 1000.0),
        face_mm,
    })
}

impl RoundMap {
    /// The strip point (mm) under a world point, and the world direction to it from the
    /// planet's centre. A face point is clamped into its face, so a read never crosses an edge.
    fn strip_of(&self, p: [f64; 3]) -> (i64, i64) {
        let (f, sm, tm) = self.sphere.locate(p);
        let inside = |m: f64| ((m * 1000.0).round() as i64).clamp(0, self.face_mm - 1);
        (f as i64 * self.face_mm + inside(sm), inside(tm))
    }

    /// The world point at strip point `(x_mm, z_mm)` on the sphere, `None` off the strip.
    fn point_of(&self, x_mm: i64, z_mm: i64) -> Option<[f64; 3]> {
        let f = x_mm.div_euclid(self.face_mm);
        if !(0..FACES as i64).contains(&f) {
            return None;
        }
        let sm = (x_mm - f * self.face_mm) as f64 / 1000.0;
        Some(self.sphere.point_at(f as usize, sm, z_mm as f64 / 1000.0, 0.0))
    }
}

fn to64(p: [f32; 3]) -> [f64; 3] {
    p.map(f64::from)
}

/// The surface's map, worked out on first use (the ground module may set up its tiles after
/// navigation starts).
fn map_of(world: &World, s: &mut Surface) -> Option<RoundMap> {
    if s.round.is_none() {
        s.round = round_map(world);
    }
    s.round
}

/// Queues the cells of a round surface under a changed strip rectangle (plus a cell all
/// round), as one rectangle of cells per face of the surface's grid.
pub(crate) fn push_round(world: &World, s: &mut Surface, r: &GroundRect) {
    // Through `map_of`: a restored surface has not worked its map out yet, and a change
    // dropped for want of it would part the restored run from the one it copies.
    let Some(map) = map_of(world, s) else {
        return;
    };
    let (mx, mz) = (r.x_mm + r.width_mm / 2, r.z_mm + r.depth_mm / 2);
    let Some(mid) = map.point_of(mx, mz) else {
        return;
    };
    let mid = [mid[0] as f32, mid[1] as f32, mid[2] as f32];
    let local = s.to_local(mid);
    let n = s.grid.n;
    let edge = s.grid.radius * std::f32::consts::FRAC_PI_2 / n.max(1) as f32;
    // sqrt, not hypot: sqrt is exact on every machine (determinism rules).
    let (w, d) = (r.width_mm as f32, r.depth_mm as f32);
    let half = 0.0005 * (w * w + d * d).sqrt();
    let cells = s.grid.cells_within(local, half + 1.5 * edge);
    let mut rects: [Option<CellRect>; FACES] = [None; FACES];
    for c in cells {
        let (f, i, j) = s.grid.coords(c);
        let Some(slot) = rects.get_mut(f as usize) else {
            continue;
        };
        let (x, y) = (f * n + i, j);
        *slot = Some(match *slot {
            Some(q) => [q[0].min(x), q[1].min(y), q[2].max(x), q[3].max(y)],
            None => [x, y, x, y],
        });
    }
    if let Some(g) = s.ground.as_mut() {
        for q in rects.into_iter().flatten() {
            g.push(q);
        }
    }
}

/// Reads the ground of a round surface's `cells` and of their neighbours (whose slope they
/// change) through the seam: height, walk weight (no steeper than the surface's grade, above
/// its sea level, on a walkable layer) and cost. Cells the seam has no ground for keep what
/// they had. Returns the cells that found ground.
pub(crate) fn read_cells(world: &World, s: &mut Surface, cells: &[u32], scratch: &mut Scratch) -> usize {
    let (Some(spec), Kind::Round { spec: nav, .. }) = (spec(s), s.kind) else {
        return 0;
    };
    let Some(access) = world.get_resource::<GroundAccess>().copied() else {
        return 0;
    };
    let Some(map) = map_of(world, s) else {
        return 0;
    };
    let mut set: Vec<u32> = Vec::with_capacity(cells.len() * 2);
    for &c in cells {
        set.push(c);
        set.extend(
            s.grid.nbr[c as usize]
                .iter()
                .copied()
                .filter(|&o| o != grid::NONE),
        );
    }
    set.sort_unstable();
    set.dedup();
    let costs = spec.cost_number >= 0;
    let radius = map.sphere.radius;
    let centre = to64(s.pos);
    // A navigation cell's side in mm (a face's quarter circle over its cells), at most a face.
    let edge = f64::from(s.grid.radius) * std::f64::consts::FRAC_PI_2 / s.grid.n.max(1) as f64;
    let cell_mm = ((edge * 1000.0).round() as i64).clamp(1, map.face_mm);
    // Cells that found ground this call, with whether their layers let them be walked.
    let mut found: Vec<(u32, bool)> = Vec::with_capacity(set.len());
    let mut costly = false;
    // Whether any cell read differs from what it held: a read that finds the same ground
    // (tiles streaming in and out over it) is no change to routes or flow fields.
    let mut moved = false;
    let Some(rt) = s.ground.as_mut() else {
        return 0;
    };
    for &c in &set {
        let p = to64(add(
            s.pos,
            qrot(s.rot, scale(s.grid.centre[c as usize], s.grid.radius)),
        ));
        let (x, z) = map.strip_of(p);
        let read = GroundRead {
            x_mm: x,
            z_mm: z,
            cell_mm: 1,
            columns: 1,
            rows: 1,
        };
        // Read as one cell of the surface's size, loaded or not: the ground answers cells as
        // coarse as a tile's coarse step from the same samples whether the tile is loaded
        // (WLD-19, decision 0652), so tiles streaming round an anchor change no cell and
        // start no flow-field rebuild (TLS-17). Finer cells are answered from loaded tiles.
        // The cell is kept inside the point's face, as a read may not cross one.
        let face = x.div_euclid(map.face_mm) * map.face_mm;
        let cell = GroundRead {
            x_mm: (x - cell_mm / 2).clamp(face, face + map.face_mm - cell_mm),
            z_mm: (z - cell_mm / 2).clamp(0, map.face_mm - cell_mm),
            cell_mm,
            columns: 1,
            rows: 1,
        };
        scratch.heights.clear();
        scratch.heights.push(NO_GROUND);
        (access.heights)(world, &cell, &mut scratch.heights);
        let h = scratch.heights[0];
        if h == NO_GROUND {
            continue;
        }
        // The ground point above the sphere, measured from the surface's own centre.
        // From the planet's centre (the origin) out through the cell to the ground.
        let r = radius + h as f64 * 0.001;
        let k = r / (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt().max(1e-9);
        let g = [p[0] * k - centre[0], p[1] * k - centre[1], p[2] * k - centre[2]];
        let height = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt() as f32;
        moved |= s.grid.height[c as usize].to_bits() != height.to_bits();
        s.grid.height[c as usize] = height;
        let (pct, open) = if costs {
            scratch.weights.clear();
            scratch.weights.push([0; 4]);
            (access.weights)(world, &read, &mut scratch.weights);
            let mut layer_pct = [100i64; 4];
            for (l, v) in layer_pct.iter_mut().enumerate() {
                scratch.numbers.clear();
                (access.numbers)(world, x, z, l, &mut scratch.numbers);
                if let Some(n) = scratch.numbers.get(spec.cost_number as usize) {
                    *v = *n;
                }
            }
            cell_cost(scratch.weights[0], &layer_pct, true)
        } else {
            (100, true)
        };
        moved |= rt.pct[c as usize] != pct;
        rt.pct[c as usize] = pct;
        costly |= pct != 100;
        found.push((c, open));
    }
    rt.costly |= costly;
    let g2 = f64::from(nav.max_grade) * f64::from(nav.max_grade);
    for &(c, open) in &found {
        let steep = slope2(s, c) > g2;
        let sea = nav.sea_level > 0.0 && s.grid.height[c as usize] < nav.sea_level;
        let base = u8::from(open && !steep && !sea);
        moved |= s.grid.base[c as usize] != base;
        s.grid.base[c as usize] = base;
    }
    if moved {
        s.grid.wall_mm.clear();
        s.dirty = true;
    }
    found.len()
}

/// Squared grade of a round cell's ground by central differences over its side neighbours
/// (one-sided next to ground never read; none: flat). Lengths are the grid's at its radius.
fn slope2(s: &Surface, c: u32) -> f64 {
    let g = &s.grid;
    let known =
        |o: u32| -> bool { o != grid::NONE && s.ground.as_ref().is_some_and(|r| r.pct[o as usize] != 0) };
    let hc = f64::from(g.height[c as usize]);
    let along = |lo: usize, hi: usize| -> f64 {
        let (a, b) = (g.nbr[c as usize][lo], g.nbr[c as usize][hi]);
        let la = f64::from(g.len_mm[c as usize][lo]) * 0.001;
        let lb = f64::from(g.len_mm[c as usize][hi]) * 0.001;
        match (known(a), known(b)) {
            (true, true) => {
                (f64::from(g.height[b as usize]) - f64::from(g.height[a as usize])) / (la + lb).max(1e-6)
            }
            (true, false) => (hc - f64::from(g.height[a as usize])) / la.max(1e-6),
            (false, true) => (f64::from(g.height[b as usize]) - hc) / lb.max(1e-6),
            (false, false) => 0.0,
        }
    };
    // Slots 3 and 4 are -i and +i, slots 1 and 6 are -j and +j (grid::OFFSETS).
    let gi = along(3, 4);
    let gj = along(1, 6);
    gi * gi + gj * gj
}

/// Reads a queued rectangle of a round surface (`[f * n + i0, j0, f * n + i1, j1]`; one that
/// the queue merged over several faces is read face by face), then re-checks the clearance
/// ring round each face's part. Returns the cells in the rectangle.
fn read_round_rect(world: &World, s: &mut Surface, r: CellRect, scratch: &mut Scratch) -> usize {
    let n = s.grid.n.max(1);
    let (f0, f1) = (r[0] / n, (r[2] / n).min(FACES as u32 - 1));
    let (j0, j1) = (r[1].min(n - 1), r[3].min(n - 1));
    let mut total = 0;
    for f in f0..=f1 {
        let i0 = if f == f0 { r[0] % n } else { 0 };
        let i1 = if f == f1 { r[2] % n } else { n - 1 };
        if i0 > i1 || j0 > j1 {
            continue;
        }
        let mut cells = Vec::with_capacity(((i1 - i0 + 1) * (j1 - j0 + 1)) as usize);
        for j in j0..=j1 {
            for i in i0..=i1 {
                cells.push(s.grid.index(f, i, j));
            }
        }
        read_cells(world, s, &cells, scratch);
        total += cells.len();
        // The ring of cells kept off ground that cannot be walked, round the part's middle.
        let mid = s.grid.centre[s.grid.index(f, (i0 + i1) / 2, (j0 + j1) / 2) as usize];
        let far = |c: u32| len(sub(s.grid.centre[c as usize], mid));
        let reach = far(s.grid.index(f, i0, j0))
            .max(far(s.grid.index(f, i1, j1)))
            .max(far(s.grid.index(f, i0, j1)))
            .max(far(s.grid.index(f, i1, j0)));
        update_walls(s, Some((mid, reach * s.grid.radius)));
    }
    total
}

/// The area's cells under a world rectangle (plus one cell all round, for the slope of the
/// cells next to it), clipped to the area; `None` when it misses the area.
pub(crate) fn cells_under(s: &Surface, r: &GroundRect) -> Option<CellRect> {
    let grid::Shape::Flat { w, h, cell, .. } = s.grid.shape else {
        return None;
    };
    let (x0, z0) = (r.x_mm as f32 * 0.001, r.z_mm as f32 * 0.001);
    let (x1, z1) = (x0 + r.width_mm as f32 * 0.001, z0 + r.depth_mm as f32 * 0.001);
    let (mut lx0, mut lz0, mut lx1, mut lz1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (x, z) in [(x0, z0), (x1, z0), (x0, z1), (x1, z1)] {
        let p = s.to_local([x, s.pos[1], z]);
        (lx0, lz0, lx1, lz1) = (lx0.min(p[0]), lz0.min(p[2]), lx1.max(p[0]), lz1.max(p[2]));
    }
    let (ax, az) = (-0.5 * w as f32 * cell, -0.5 * h as f32 * cell);
    let at = |v: f32, a: f32| ((v - a) / cell).floor() as i64;
    let (i0, j0) = (at(lx0, ax) - 1, at(lz0, az) - 1);
    let (i1, j1) = (at(lx1, ax) + 1, at(lz1, az) + 1);
    if i1 < 0 || j1 < 0 || i0 >= w as i64 || j0 >= h as i64 {
        return None;
    }
    let clip = |v: i64, n: u32| v.clamp(0, n as i64 - 1) as u32;
    Some([clip(i0, w), clip(j0, h), clip(i1, w), clip(j1, h)])
}

/// Whether the area is unturned (its cells line up with world X and Z), so one rectangle read
/// covers them.
fn unturned(s: &Surface) -> bool {
    let q = qconj(s.rot);
    q[0] == 0.0 && q[1] == 0.0 && q[2] == 0.0
}

/// Reads the ground of the cells in `r` from the seam into the grid: height, walk weight
/// (blocked off the ground, on ground steeper than the area's grade, on a layer that is not
/// walkable) and cost; then re-checks steps round them. Returns the cells read.
pub(crate) fn read_rect(world: &World, s: &mut Surface, r: CellRect, scratch: &mut Scratch) -> usize {
    if matches!(s.kind, Kind::Round { .. }) {
        return read_round_rect(world, s, r, scratch);
    }
    let (Some(spec), Kind::Flat { area, .. }) = (spec(s), s.kind) else {
        return 0;
    };
    let grid::Shape::Flat { w, h, cell, .. } = s.grid.shape else {
        return 0;
    };
    let Some(access) = world.get_resource::<GroundAccess>().copied() else {
        return 0;
    };
    let [i0, j0, i1, j1] = [r[0], r[1], r[2].min(w - 1), r[3].min(h - 1)];
    if i0 > i1 || j0 > j1 {
        return 0;
    }
    // Samples with a one-cell border, for the slope at the rectangle's edge.
    let (cols, rows) = ((i1 - i0 + 3) as usize, (j1 - j0 + 3) as usize);
    let cell_mm = ((cell * 1000.0).round() as i64).max(1);
    scratch.heights.clear();
    scratch.heights.resize(cols * rows, NO_GROUND);
    scratch.weights.clear();
    scratch.weights.resize(cols * rows, [0; 4]);
    let (ax, az) = (-0.5 * w as f32 * cell, -0.5 * h as f32 * cell);
    if unturned(s) {
        // Sample (0, 0) is the centre of cell (i0 - 1, j0 - 1).
        let read = GroundRead {
            x_mm: ((s.pos[0] + ax + (i0 as f32 - 1.0) * cell) * 1000.0).round() as i64,
            z_mm: ((s.pos[2] + az + (j0 as f32 - 1.0) * cell) * 1000.0).round() as i64,
            cell_mm,
            columns: cols,
            rows,
        };
        (access.heights)(world, &read, &mut scratch.heights);
        (access.weights)(world, &read, &mut scratch.weights);
    } else {
        // A turned area reads its cells one by one (rare: a level laid out at an angle).
        for b in 0..rows {
            for a in 0..cols {
                let local = [
                    ax + (i0 as f32 + a as f32 - 0.5) * cell,
                    0.0,
                    az + (j0 as f32 + b as f32 - 0.5) * cell,
                ];
                let p = s.to_world(local);
                let read = GroundRead {
                    x_mm: (p[0] * 1000.0).round() as i64 - cell_mm / 2,
                    z_mm: (p[2] * 1000.0).round() as i64 - cell_mm / 2,
                    cell_mm,
                    columns: 1,
                    rows: 1,
                };
                let k = b * cols + a;
                (access.heights)(world, &read, &mut scratch.heights[k..k + 1]);
                (access.weights)(world, &read, &mut scratch.weights[k..k + 1]);
            }
        }
    }
    // Layer costs, read once per call at the rectangle's middle (a ground's layer table is
    // one per terrain; a rectangle from one change lies on one).
    let mut layer_pct = [100i64; 4];
    if spec.cost_number >= 0 {
        let mid = s.to_world([
            ax + (i0 + i1 + 1) as f32 * 0.5 * cell,
            0.0,
            az + (j0 + j1 + 1) as f32 * 0.5 * cell,
        ]);
        let (mx, mz) = ((mid[0] * 1000.0).round() as i64, (mid[2] * 1000.0).round() as i64);
        for (l, pct) in layer_pct.iter_mut().enumerate() {
            scratch.numbers.clear();
            (access.numbers)(world, mx, mz, l, &mut scratch.numbers);
            if let Some(v) = scratch.numbers.get(spec.cost_number as usize) {
                *pct = *v;
            }
        }
    }
    let base_y = (s.pos[1] * 1000.0).round() as i64;
    let g2 = f64::from(area.max_grade) * f64::from(area.max_grade);
    let cmm = cell_mm as f64;
    let mut costly = false;
    let Some(rt) = s.ground.as_mut() else {
        return 0;
    };
    let hs = &scratch.heights;
    for j in j0..=j1 {
        for i in i0..=i1 {
            let (a, b) = ((i - i0 + 1) as usize, (j - j0 + 1) as usize);
            let k = b * cols + a;
            let c = (j * w + i) as usize;
            let hc = hs[k];
            if hc == NO_GROUND {
                // Height kept: an agent standing there is not moved; the cell is closed.
                s.grid.base[c] = 0;
                rt.pct[c] = 0;
                continue;
            }
            s.grid.height[c] = (hc - base_y) as f32 * 0.001;
            // Slope by central differences (one-sided next to no ground).
            let along = |lo: usize, hi: usize| -> f64 {
                let (l, r) = (hs[lo], hs[hi]);
                match (l != NO_GROUND, r != NO_GROUND) {
                    (true, true) => (r - l) as f64 / (2.0 * cmm),
                    (true, false) => (hc - l) as f64 / cmm,
                    (false, true) => (r - hc) as f64 / cmm,
                    (false, false) => 0.0,
                }
            };
            let gx = along(k - 1, k + 1);
            let gz = along(k - cols, k + cols);
            let steep = gx * gx + gz * gz > g2;
            let wts = scratch.weights[k];
            let (pct, open) = cell_cost(wts, &layer_pct, spec.cost_number >= 0);
            s.grid.base[c] = u8::from(!steep && open);
            rt.pct[c] = pct;
            costly |= pct != 100;
        }
    }
    rt.costly |= costly;
    s.grid.wall_mm.clear();
    s.dirty = true;
    // Steps are checked one clearance (and a cell) further out.
    let k = (area.clearance / cell).ceil().max(0.0) as u32 + 1;
    update_ledges(
        s,
        Some([i0.saturating_sub(k), j0.saturating_sub(k), i1 + k, j1 + k]),
    );
    ((i1 - i0 + 1) * (j1 - j0 + 1)) as usize
}

/// A cell's cost in percent and whether it is walkable, from its layer weights and the
/// layers' costs: the weighted mean of the walkable layers, blocked when the heaviest layer
/// (the first of equals) is not walkable. Without costs: 100 and open.
fn cell_cost(wts: [u8; 4], layer_pct: &[i64; 4], costs: bool) -> (u16, bool) {
    if !costs {
        return (100, true);
    }
    let mut heavy = 0;
    for l in 1..4 {
        if wts[l] > wts[heavy] {
            heavy = l;
        }
    }
    if layer_pct[heavy] <= 0 {
        return (100, false);
    }
    let (mut sum, mut wsum) = (0i64, 0i64);
    for l in 0..4 {
        if layer_pct[l] > 0 && wts[l] > 0 {
            sum += i64::from(wts[l]) * layer_pct[l].clamp(MIN_PCT, MAX_PCT);
            wsum += i64::from(wts[l]);
        }
    }
    if wsum == 0 {
        return (100, true);
    }
    // Rounded half up, in integers, so every machine gets the same cost.
    (((sum + wsum / 2) / wsum) as u16, true)
}

/// Reads the whole area (its first bake, or after a restore of an old save).
pub(crate) fn read_all(world: &World, s: &mut Surface, scratch: &mut Scratch) {
    if matches!(s.kind, Kind::Round { .. }) {
        if let Some(rt) = s.ground.as_mut() {
            rt.queue.clear();
        }
        let all: Vec<u32> = (0..s.grid.cells() as u32).collect();
        read_cells(world, s, &all, scratch);
        return;
    }
    let grid::Shape::Flat { w, h, .. } = s.grid.shape else {
        return;
    };
    if let Some(rt) = s.ground.as_mut() {
        rt.queue.clear();
    }
    // In bands of rows, so the scratch buffers stay small on a large area.
    let band = (65_536 / w.max(1)).max(1);
    let mut j = 0;
    while j < h {
        let j1 = (j + band - 1).min(h - 1);
        read_rect(world, s, [0, j, w - 1, j1], scratch);
        j = j1 + 1;
    }
}

/// Reads waiting cells, oldest first, up to the area's cap (at least one row, so a rectangle
/// wider than the cap still moves). Returns the cells read.
pub(crate) fn read_queued(world: &World, s: &mut Surface, scratch: &mut Scratch) -> usize {
    let Some(spec) = spec(s) else {
        return 0;
    };
    let cap = if spec.cells_per_tick == 0 {
        DEFAULT_CELLS_PER_TICK
    } else {
        spec.cells_per_tick
    } as usize;
    let mut done = 0;
    while let Some(front) = s.ground.as_ref().and_then(|g| g.queue.front().copied()) {
        let width = (front[2] - front[0] + 1) as usize;
        let left = cap.saturating_sub(done);
        if left < width && done > 0 {
            break;
        }
        let rows = (left / width).max(1) as u32;
        let last = (front[1] + rows - 1).min(front[3]);
        done += read_rect(world, s, [front[0], front[1], front[2], last], scratch);
        if let Some(g) = s.ground.as_mut() {
            if last >= front[3] {
                g.queue.pop_front();
            } else if let Some(f) = g.queue.front_mut() {
                f[1] = last + 1;
            }
        }
        if done >= cap {
            break;
        }
    }
    done
}

/// The step costs the grid uses where layers made any cell other than 100 (cells over no
/// ground count 100: they are blocked anyway). `None`: costs are all 100.
pub(crate) fn grid_costs(s: &Surface) -> Option<Vec<u16>> {
    let g = s.ground.as_ref().filter(|g| g.costly)?;
    Some(g.pct.iter().map(|&p| if p == 0 { 100 } else { p }).collect())
}

/// Whether a local point lies where the area has no ground: outside it, or over a cell the
/// seam found no ground for.
pub(crate) fn off_ground(s: &Surface, local: [f32; 3]) -> bool {
    let Some(g) = s.ground.as_ref() else {
        return false;
    };
    let grid::Shape::Flat { w, h, cell, .. } = s.grid.shape else {
        return false;
    };
    let (hx, hz) = (0.5 * w as f32 * cell, 0.5 * h as f32 * cell);
    if local[0].abs() > hx || local[2].abs() > hz {
        return true;
    }
    let c = s.grid.cell_of(local);
    g.pct.get(s.grid.column(c) as usize).is_some_and(|&p| p == 0)
}

/// The cell a route aims for: the goal's own, or, when the goal lies where the area has no
/// ground, the first cell with ground on the straight line from the goal back to `start`
/// (so a route toward a tile not loaded ends at its border, however far the goal is).
pub(crate) fn goal_cell(s: &Surface, goal_local: [f32; 3], start: u32) -> u32 {
    let own = s.grid.cell_of(goal_local);
    if !off_ground(s, goal_local) {
        return own;
    }
    let Some(g) = s.ground.as_ref() else {
        return own;
    };
    let from = s.grid.centre[start as usize];
    let gap = [from[0] - goal_local[0], 0.0, from[2] - goal_local[2]];
    let dist = (gap[0] * gap[0] + gap[2] * gap[2]).sqrt();
    let steps = (dist / (0.5 * s.grid.min_step)).ceil().max(1.0) as u32;
    for k in 1..=steps {
        let t = k as f32 / steps as f32;
        let p = [
            goal_local[0] + gap[0] * t,
            goal_local[1],
            goal_local[2] + gap[2] * t,
        ];
        let c = s.grid.cell_of(p);
        if g.pct.get(c as usize).is_some_and(|&v| v != 0) {
            return c;
        }
    }
    start
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn costs_are_weighted_means_and_the_heaviest_layer_can_block() {
        let pct = [100, 300, 0, 50];
        assert_eq!(cell_cost([255, 0, 0, 0], &pct, true), (100, true));
        assert_eq!(cell_cost([0, 255, 0, 0], &pct, true), (300, true));
        // Half and half (rounded weights): the mean, rounded half up.
        assert_eq!(cell_cost([128, 127, 0, 0], &pct, true), (200, true));
        // The heaviest layer is not walkable: blocked.
        assert_eq!(cell_cost([55, 0, 200, 0], &pct, true), (100, false));
        // A light share of it only drops out of the mean.
        assert_eq!(cell_cost([200, 0, 55, 0], &pct, true), (100, true));
        // Below 10 % is clamped like NavCost.
        assert_eq!(cell_cost([0, 0, 0, 255], &[100, 100, 100, 1], true), (10, true));
        assert_eq!(cell_cost([0, 0, 0, 255], &pct, false), (100, true));
    }

    #[test]
    fn the_queue_skips_held_rectangles_and_stays_bounded() {
        let mut g = GroundRt::new(4);
        g.push([0, 0, 9, 9]);
        g.push([2, 2, 3, 3]);
        assert_eq!(g.queue.len(), 1);
        for k in 0..(MAX_QUEUE as u32 + 10) {
            g.push([20 + k, 0, 20 + k, 0]);
        }
        assert_eq!(g.queue.len(), MAX_QUEUE);
        assert_eq!(
            g.queue.back().copied(),
            Some([20 + MAX_QUEUE as u32 - 2, 0, 20 + MAX_QUEUE as u32 + 9, 0])
        );
    }
}
