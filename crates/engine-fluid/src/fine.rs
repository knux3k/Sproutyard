//! Fluid at two scales (package PHY-9, decision 0481): fine tiles inside the field's grid
//! where something simulated needs detail.
//!
//! The field's grid stays the coarse grid over the whole world. `FluidFine` on the field
//! entity turns on tiles of `tile_cells` x `tile_cells` fine cells, each fine cell a
//! `ratio`-th of a coarse one; `FluidFocus` on any simulated entity (never the render
//! camera) opens the tiles within its radius. A coarse cell under a tile is *owned*: it
//! keeps a shadow of the tile's fluid there (per type, the sum of the fine cells over it, at
//! the tile's mean surface), so the coarse step sees the right head, but faces between two
//! owned cells do not flow; the tile moves that fluid at its own resolution, every tick.
//!
//! Conservation, step by step:
//! - Neighbouring tiles share their edge cells through halos (`Grid::halo`): both step from
//!   the same copies and trade the outflows of the first half step, so a face between tiles
//!   moves one integer out of one tile and into the other.
//! - A face between a tile and a coarse cell flows at coarse resolution in the coarse step.
//!   What it moves is taken from or added to the strip of fine cells along that face, in
//!   whole cubic centimetres. The shadow cannot send more than the tile holds.
//! - Anything else that changed a shadow (sources, sinks, edits, scripts) reaches the tile
//!   as the difference between the shadow and the tile's sums, at the start of the next
//!   tick (`reconcile`). The shadow is then set to the tile's sums again.
//! - A tile that opens spreads its coarse cells' fluid over its fine cells to a level,
//!   lowest ground first; a tile that closes leaves its sums in the coarse cells.
//!
//! Ownership, in C terms: [`Fine`] (in the field's working state) owns every tile's
//! [`Grid`] by value in a `BTreeMap` keyed by tile column and row, so tiles are visited in
//! one order everywhere. Functions borrow the coarse grid and the tiles mutably, one at a
//! time; a tile being filled from its neighbours is taken out of the map and put back.

// Face numbers index parallel tables (`DIRS`, `BACK`, a slot's four flows), as in grid.rs.
#![allow(clippy::needless_range_loop)]

use crate::codec;
use crate::grid::{self, BACK, DIRS, EMPTY, Grid, Pending, moved};
use crate::types::Consts;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_jobs::Jobs;
use std::collections::BTreeMap;

/// Fine tiles for a field (on the field's entity). Without it a field has one scale.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct FluidFine {
    /// Fine cells per coarse cell side (2 to 64); the coarse `cell_mm` must divide by it.
    pub ratio: u32,
    /// Fine cells per tile side, a multiple of `ratio` (8 to 256). A tile covers
    /// `tile_cells / ratio` coarse cells a side; the field's cell counts must divide by that.
    pub tile_cells: u32,
    /// Radius in metres of a focus that gives none.
    pub radius: f32,
    /// Ticks a tile no focus wants stays open.
    pub keep_ticks: u32,
    /// The open tiles' state: `"<tx>,<tz>,<idle ticks>|<chunk>;<chunk>"`. Written by the
    /// module; leave it empty.
    pub tiles: Vec<String>,
}

impl Default for FluidFine {
    fn default() -> Self {
        FluidFine {
            ratio: 16,
            tile_cells: 32,
            radius: 48.0,
            keep_ticks: 600,
            tiles: Vec::new(),
        }
    }
}

/// Opens fine tiles of a field around this entity's translation (a player character, a
/// dig site). Simulation state only: never put it on the render camera, which differs per
/// machine.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct FluidFocus {
    /// Scene id of the field.
    pub field: u64,
    /// Metres; 0 takes the field's `FluidFine.radius`.
    pub radius: f32,
}

/// The world's ground seam, when a field's ground comes from it (PHY-10): the world to read
/// and the ground module's heights function.
pub(crate) type Seam<'a> = Option<(&'a World, engine_core::ground::GroundHeightsFn)>;

/// Where fine ground heights come from.
pub(crate) enum GroundSrc {
    /// The world's ground module (`FluidGround::Ground`), read through the seam per tile.
    Seam,
    Flat(i64),
    /// Red channel, size, and heights of 0 and 255 in micrometres.
    Image {
        red: Vec<u8>,
        w: usize,
        h: usize,
        lo: i64,
        hi: i64,
    },
}

/// One open tile.
pub(crate) struct Tile {
    pub grid: Grid,
    /// Ticks since a focus last wanted it.
    pub idle: u32,
    /// Moved or was changed last tick: step it (and its neighbours) this one.
    pub busy: bool,
    /// Changed since its shadows were last set.
    pub touched: bool,
    /// Between the halves of a step.
    pending: Option<Pending>,
}

/// A field's fine tiles and how to make them.
pub(crate) struct Fine {
    pub ratio: usize,
    /// Fine cells per tile side.
    pub t: usize,
    /// Coarse cells per tile side.
    pub k: usize,
    pub radius: f32,
    pub keep_ticks: u32,
    /// Fine cell side in millimetres.
    pub cell_mm: u32,
    /// Constants for one tick (tiles step every tick).
    pub consts: Vec<Consts>,
    pub ground: GroundSrc,
    /// Coarse cells along X and Z, coarse cell side in metres, field origin X and Z.
    pub coarse: (usize, usize, f32, [f32; 2]),
    /// The coarse grid's own ground, given back to a cell when its tile closes.
    pub coarse_ground: Vec<i64>,
    /// The field's corner: X and Z in world millimetres, height in micrometres.
    pub corner: (i64, i64, i64),
    /// Blocks over the field (PHY-10), raising fine ground as they raise coarse ground.
    pub blocks: Vec<Block>,
    pub tiles: BTreeMap<(u32, u32), Tile>,
    /// Tile strings as last written to the component.
    pub encoded: Vec<String>,
    /// Kinds in the order differences are settled: own layers first, dissolving types last
    /// (taking a carrier takes what is dissolved in it).
    pub order: Vec<u8>,
    /// Scratch: per kind sums (reused, no allocation per tick).
    sums: Vec<u64>,
}

/// A `FluidBlock` in world millimetres: X from `x0` to `x1`, Z from `z0` to `z1`, its top at
/// `top_mm`, its bottom at `bottom_mm`. Ground under it is raised to its top, so fluid flows
/// around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Block {
    /// The block entity's scene id (blocks are kept in id order).
    pub id: u64,
    pub x0: i64,
    pub x1: i64,
    pub z0: i64,
    pub z1: i64,
    pub top_mm: i64,
    pub bottom_mm: i64,
}

/// Ground `um` (micrometres over a field whose corner is `y_um` high) at world point
/// (`x`, `z`) mm, raised to the top of any block over it that stands on it (its bottom at
/// or below the ground: fluid flows under one held above). Walls stay walls.
pub(crate) fn raise(blocks: &[Block], x: i64, z: i64, um: i64, y_um: i64) -> i64 {
    if um >= crate::grid::WALL_UM {
        return um;
    }
    blocks
        .iter()
        .filter(|b| x >= b.x0 && x < b.x1 && z >= b.z0 && z < b.z1 && b.bottom_mm * 1000 - y_um <= um)
        .fold(um, |h, b| h.max(b.top_mm * 1000 - y_um))
}

/// A difference between a shadow and its tile, or a seam flow, that the tile could not take
/// (no free layer for that type anywhere under the coarse cell): the caller gives it back.
pub(crate) struct Refused {
    pub kind: u8,
    pub vol: u64,
}

impl Fine {
    pub fn new(
        f: &FluidFine,
        coarse: &Grid,
        origin: [f32; 3],
        consts: Vec<Consts>,
        ground: GroundSrc,
    ) -> std::result::Result<Fine, String> {
        let ratio = f.ratio as usize;
        let t = f.tile_cells as usize;
        if !(2..=64).contains(&ratio) {
            return Err(format!("ratio {} must be 2 to 64", f.ratio));
        }
        if !(8..=256).contains(&t) || !t.is_multiple_of(ratio) {
            return Err(format!(
                "tile_cells {} must be 8 to 256 and a multiple of ratio {}",
                f.tile_cells, f.ratio
            ));
        }
        if !coarse.cell_mm.is_multiple_of(f.ratio) || coarse.cell_mm / f.ratio < 10 {
            return Err(format!(
                "cell_mm {} must divide by ratio {} into fine cells of at least 10 mm",
                coarse.cell_mm, f.ratio
            ));
        }
        let k = t / ratio;
        if !coarse.nx.is_multiple_of(k) || !coarse.nz.is_multiple_of(k) {
            return Err(format!(
                "a tile covers {k} x {k} cells: the field's {} x {} cells must divide by {k}",
                coarse.nx, coarse.nz
            ));
        }
        let mut order: Vec<u8> = (0..consts.len() as u8)
            .filter(|k| !consts[*k as usize].dissolves())
            .collect();
        order.extend((0..consts.len() as u8).filter(|k| consts[*k as usize].dissolves()));
        Ok(Fine {
            ratio,
            t,
            k,
            radius: f.radius.max(0.0),
            keep_ticks: f.keep_ticks,
            cell_mm: coarse.cell_mm / f.ratio,
            sums: vec![0; consts.len()],
            consts,
            ground,
            coarse: (
                coarse.nx,
                coarse.nz,
                coarse.cell_mm as f32 / 1000.0,
                [origin[0], origin[2]],
            ),
            // A copy: the coarse grid's cells under tiles hold shadows, this keeps their own.
            coarse_ground: coarse.ground.clone(),
            corner: (
                engine_core::ground::to_mm(f64::from(origin[0])),
                engine_core::ground::to_mm(f64::from(origin[2])),
                engine_core::ground::to_mm(f64::from(origin[1])) * 1000,
            ),
            blocks: Vec::new(),
            tiles: BTreeMap::new(),
            encoded: Vec::new(),
            order,
        })
    }

    /// Side of the tile grid, halo ring included.
    fn side(&self) -> usize {
        self.t + 2
    }

    /// Tile grid cell of fine interior cell (`i`, `j`).
    fn at(&self, i: usize, j: usize) -> usize {
        (j + 1) * self.side() + i + 1
    }

    /// The coarse cell under fine interior cell (`i`, `j`) of tile `key`.
    fn coarse_of(&self, key: (u32, u32), i: usize, j: usize) -> usize {
        let cx = key.0 as usize * self.k + i / self.ratio;
        let cz = key.1 as usize * self.k + j / self.ratio;
        cz * self.coarse.0 + cx
    }

    /// Tile grid cells over coarse cell (`a`, `b`) of a tile (`a`, `b` below `k`).
    fn footprint(&self, a: usize, b: usize) -> impl Iterator<Item = usize> + '_ {
        let r = self.ratio;
        (b * r..(b + 1) * r).flat_map(move |j| (a * r..(a + 1) * r).map(move |i| self.at(i, j)))
    }

    /// The strip of tile grid cells of coarse cell (`a`, `b`) along its face `d`.
    fn strip(&self, a: usize, b: usize, d: usize) -> Vec<usize> {
        let r = self.ratio;
        let (i0, j0) = (a * r, b * r);
        (0..r)
            .map(|n| match d {
                0 => self.at(i0 + r - 1, j0 + n),
                1 => self.at(i0, j0 + n),
                2 => self.at(i0 + n, j0 + r - 1),
                _ => self.at(i0 + n, j0),
            })
            .collect()
    }

    /// Ground of fine cell (global fine column `gx`, row `gz`), micrometres.
    fn ground_at(&self, gx: usize, gz: usize) -> i64 {
        match &self.ground {
            GroundSrc::Flat(h) => *h,
            // Read per tile in `read_tile`; a lone cell has no source here.
            GroundSrc::Seam => 0,
            GroundSrc::Image { red, w, h, lo, hi } => {
                let (nx, nz) = (self.coarse.0 * self.ratio, self.coarse.1 * self.ratio);
                let px = ((2 * gx + 1) * w / (2 * nx)).min(w.saturating_sub(1));
                let pz = ((2 * gz + 1) * h / (2 * nz)).min(h.saturating_sub(1));
                let v = i64::from(*red.get(pz * w + px).unwrap_or(&0));
                lo + (hi - lo) * v / 255
            }
        }
    }

    /// A dry tile grid with its ground and walls all round: `layers` as the field, stepped
    /// every tick of `dt` seconds.
    fn new_grid(&self, key: (u32, u32), layers: usize, dt: f32, seam: Seam) -> Grid {
        let n = self.side();
        let mut g = Grid::new(n, n, layers, self.cell_mm, dt, false);
        g.halo = true;
        g.always_awake = true;
        for cell in 0..g.cells() {
            if g.in_halo(cell) {
                g.wall(cell);
            }
        }
        self.read_tile(key, &mut g, seam);
        g
    }

    /// Sets the interior ground of tile `key` in `g` (a tile grid) from the field's ground
    /// (through the seam, when it comes from the world's ground module) and its blocks.
    /// Seam samples on no ground become walls; without a seam they stay as they are.
    pub fn read_tile(&self, key: (u32, u32), g: &mut Grid, seam: Seam) {
        let cell = i64::from(self.cell_mm);
        let span = self.t as i64 * cell;
        let (x_mm, z_mm) = (
            self.corner.0 + i64::from(key.0) * span,
            self.corner.1 + i64::from(key.1) * span,
        );
        let mut out: Vec<i64> = Vec::new();
        if let (GroundSrc::Seam, Some((world, heights))) = (&self.ground, seam) {
            let read = engine_core::ground::GroundRead {
                x_mm,
                z_mm,
                cell_mm: cell,
                columns: self.t,
                rows: self.t,
            };
            out.resize(read.len(), 0);
            heights(world, &read, &mut out);
        }
        for j in 0..self.t {
            for i in 0..self.t {
                let c = self.at(i, j);
                let um = match (&self.ground, out.get(j * self.t + i)) {
                    (GroundSrc::Seam, Some(&engine_core::ground::NO_GROUND)) => crate::grid::WALL_UM,
                    (GroundSrc::Seam, Some(&mm)) => mm * 1000 - self.corner.2,
                    (GroundSrc::Seam, None) => g.ground[c],
                    _ => self.ground_at(key.0 as usize * self.t + i, key.1 as usize * self.t + j),
                };
                let (x, z) = (
                    x_mm + i as i64 * cell + cell / 2,
                    z_mm + j as i64 * cell + cell / 2,
                );
                g.ground[c] = raise(&self.blocks, x, z, um, self.corner.2);
            }
        }
    }

    /// Tiles within `r` metres of (`x`, `z`), clipped to the field.
    fn tiles_near(&self, x: f32, z: f32, r: f32) -> Vec<(u32, u32)> {
        let (nx, nz, l, o) = self.coarse;
        let side = self.k as f32 * l;
        let (ntx, ntz) = ((nx / self.k) as i64, (nz / self.k) as i64);
        let lo = |v: f32, o: f32| ((v - r - o) / side).floor() as i64;
        let hi = |v: f32, o: f32| ((v + r - o) / side).floor() as i64;
        let mut out = Vec::new();
        for tz in lo(z, o[1]).max(0)..=hi(z, o[1]).min(ntz - 1) {
            for tx in lo(x, o[0]).max(0)..=hi(x, o[0]).min(ntx - 1) {
                // Distance from the focus to the nearest point of the tile's square.
                let x0 = o[0] + tx as f32 * side;
                let z0 = o[1] + tz as f32 * side;
                let dx = x.clamp(x0, x0 + side) - x;
                let dz = z.clamp(z0, z0 + side) - z;
                if dx * dx + dz * dz <= r * r {
                    out.push((tx as u32, tz as u32));
                }
            }
        }
        out
    }

    /// Opens and closes tiles for the foci `(x, z, radius)`. A tile opens when a focus is
    /// within its radius, stays while one is within radius plus a tile, and closes
    /// `keep_ticks` after the last one left. Returns whether any opened or closed.
    pub fn place(
        &mut self,
        foci: &[(f32, f32, f32)],
        coarse: &mut Grid,
        cc: &[Consts],
        dt: f32,
        seam: Seam,
    ) -> bool {
        let side = self.k as f32 * self.coarse.2;
        let mut open: Vec<(u32, u32)> = Vec::new();
        let mut keep: Vec<(u32, u32)> = Vec::new();
        for &(x, z, r) in foci {
            let r = if r > 0.0 { r } else { self.radius };
            open.extend(self.tiles_near(x, z, r));
            keep.extend(self.tiles_near(x, z, r + side));
        }
        open.sort_unstable();
        open.dedup();
        keep.sort_unstable();
        keep.dedup();
        let mut changed = false;
        let keys: Vec<(u32, u32)> = self.tiles.keys().copied().collect();
        for key in keys {
            let wanted = keep.binary_search(&key).is_ok();
            let close = match self.tiles.get_mut(&key) {
                Some(tile) if wanted => {
                    tile.idle = 0;
                    false
                }
                Some(tile) => {
                    tile.idle = tile.idle.saturating_add(1);
                    tile.idle > self.keep_ticks
                }
                None => false,
            };
            if close && self.close(key, coarse, cc) {
                changed = true;
            }
        }
        for key in open {
            if !self.tiles.contains_key(&key) {
                self.open(key, coarse, dt, seam);
                changed = true;
            }
        }
        changed
    }

    /// Opens tile `key`: its coarse cells' fluid, layer by layer (densest first), fills its
    /// fine cells to a level, lowest ground first; what is dissolved follows its carrier.
    fn open(&mut self, key: (u32, u32), coarse: &mut Grid, dt: f32, seam: Seam) {
        let mut tile = Tile {
            grid: self.new_grid(key, coarse.layers, dt, seam),
            idle: 0,
            busy: true,
            touched: true,
            pending: None,
        };
        for b in 0..self.k {
            for a in 0..self.k {
                let cc = self.coarse_cell(key, a, b);
                let cells: Vec<usize> = self.footprint(a, b).collect();
                for &kind in &self.order {
                    let v = coarse.amount(cc, kind, &self.consts);
                    // Every fine cell starts dry and a coarse cell holds no more types than a
                    // fine one has layers, so all of it fits.
                    fill(&mut tile.grid, &cells, kind, v, &self.consts);
                }
            }
        }
        self.own(key, coarse, true);
        self.tiles.insert(key, tile);
    }

    /// Closes tile `key` if every coarse cell under it can hold its types; the shadows
    /// already hold the tile's sums. Returns whether it closed.
    fn close(&mut self, key: (u32, u32), coarse: &mut Grid, cc: &[Consts]) -> bool {
        let Some(tile) = self.tiles.get(&key) else {
            return false;
        };
        for b in 0..self.k {
            for a in 0..self.k {
                let mut kinds: Vec<u8> = Vec::new();
                for c in self.footprint(a, b) {
                    for s in tile.grid.cell_slots(c) {
                        if s.kind != EMPTY && !kinds.contains(&s.kind) {
                            kinds.push(s.kind);
                        }
                    }
                }
                if kinds.len() > coarse.layers {
                    return false;
                }
            }
        }
        self.sync_shadows(key, coarse, cc);
        self.own(key, coarse, false);
        self.tiles.remove(&key);
        true
    }

    fn coarse_cell(&self, key: (u32, u32), a: usize, b: usize) -> usize {
        self.coarse_of(key, a * self.ratio, b * self.ratio)
    }

    /// Marks the coarse cells of tile `key` owned or not, stops the coarse flows between
    /// owned cells, and gives closed cells their own ground back.
    fn own(&self, key: (u32, u32), coarse: &mut Grid, on: bool) {
        if coarse.owned.is_empty() {
            coarse.owned = vec![false; coarse.cells()];
        }
        for b in 0..self.k {
            for a in 0..self.k {
                let c = self.coarse_cell(key, a, b);
                coarse.owned[c] = on;
                if !on {
                    coarse.ground[c] = self.coarse_ground[c];
                }
                coarse.wake_cell(c);
            }
        }
        // Faces between two owned cells carry nothing; an old flow there would still move.
        for b in 0..self.k {
            for a in 0..self.k {
                let c = self.coarse_cell(key, a, b);
                for d in 0..4 {
                    let (x, z) = (
                        (c % coarse.nx) as i64 + i64::from(DIRS[d].0),
                        (c / coarse.nx) as i64 + i64::from(DIRS[d].1),
                    );
                    if x < 0 || z < 0 || x >= coarse.nx as i64 || z >= coarse.nz as i64 {
                        continue;
                    }
                    let n = z as usize * coarse.nx + x as usize;
                    if coarse.owned[c] && coarse.owned[n] {
                        for si in 0..coarse.layers {
                            coarse.out[c * coarse.layers + si][d] = 0;
                            coarse.carry[c * coarse.layers + si][d] = 0;
                            coarse.out[n * coarse.layers + si][BACK[d]] = 0;
                            coarse.carry[n * coarse.layers + si][BACK[d]] = 0;
                        }
                    }
                }
            }
        }
    }

    /// Sets every shadow of tile `key` to the tile's sums per type, at the tile's mean wet
    /// surface (its ground is set so; a dry shadow lies at the lowest fine ground).
    pub fn sync_shadows(&mut self, key: (u32, u32), coarse: &mut Grid, cc: &[Consts]) {
        let Some(tile) = self.tiles.get(&key) else {
            return;
        };
        // The scratch sums are lent out while the tile and footprint are borrowed.
        let mut sums = std::mem::take(&mut self.sums);
        for b in 0..self.k {
            for a in 0..self.k {
                let c = self.coarse_cell(key, a, b);
                sums.fill(0);
                let (mut surf, mut wet, mut low) = (0i128, 0i64, i64::MAX);
                for f in self.footprint(a, b) {
                    let g = &tile.grid;
                    low = low.min(g.ground[f]);
                    if g.cell_slots(f).iter().any(|s| s.kind != EMPTY && s.vol > 0) {
                        surf += i128::from(g.surface_um(f));
                        wet += 1;
                    }
                    for &kind in &self.order {
                        sums[kind as usize] += g.amount(f, kind, &self.consts);
                    }
                }
                for &kind in &self.order {
                    match_amount(coarse, c, kind, sums[kind as usize], cc);
                }
                let depth: i64 = coarse
                    .cell_slots(c)
                    .iter()
                    .filter(|s| s.kind != EMPTY)
                    .map(|s| coarse.depth_um(s.vol))
                    .sum();
                let ground = if wet > 0 {
                    (surf / i128::from(wet)) as i64 - depth
                } else {
                    low
                };
                if coarse.ground[c] != ground {
                    coarse.ground[c] = ground;
                    coarse.wake_cell(c);
                }
            }
        }
        self.sums = sums;
    }

    /// Brings each tile to its shadows: what an edit, source or sink did to a shadow since
    /// the last sync is added to (lowest first) or taken from (in proportion) the fine cells
    /// under it. Returns what no fine cell had room for.
    pub fn reconcile(&mut self, coarse: &Grid) -> Vec<Refused> {
        let mut refused = Vec::new();
        let keys: Vec<(u32, u32)> = self.tiles.keys().copied().collect();
        for key in keys {
            for b in 0..self.k {
                for a in 0..self.k {
                    let c = self.coarse_cell(key, a, b);
                    let cells: Vec<usize> = self.footprint(a, b).collect();
                    let Some(tile) = self.tiles.get_mut(&key) else {
                        continue;
                    };
                    for &kind in &self.order {
                        let want = coarse.amount(c, kind, &self.consts);
                        let have: u64 = cells
                            .iter()
                            .map(|f| tile.grid.amount(*f, kind, &self.consts))
                            .sum();
                        if want > have {
                            let left = fill(&mut tile.grid, &cells, kind, want - have, &self.consts);
                            tile.busy = true;
                            tile.touched = true;
                            if left > 0 {
                                refused.push(Refused { kind, vol: left });
                            }
                        } else if have > want {
                            // A shadow without room for a type the tile holds keeps none of it:
                            // that is not a removal.
                            let room = coarse
                                .cell_slots(c)
                                .iter()
                                .any(|s| s.kind == EMPTY || s.kind == kind)
                                || self.consts[kind as usize].dissolves();
                            if room {
                                take(&mut tile.grid, &cells, kind, have - want, &self.consts);
                                tile.busy = true;
                                tile.touched = true;
                            }
                        }
                    }
                }
            }
        }
        refused
    }

    /// Sets every tile's wind push from the coarse wind `wind` (per coarse cell, m/s; empty:
    /// still air) and keeps a tile with wind on its water stepping (PHY-14).
    pub fn set_wind(&mut self, wind: &[[f32; 2]]) {
        if wind.is_empty() {
            for t in self.tiles.values_mut() {
                t.grid.wind.clear();
            }
            return;
        }
        let (side, t, cell_mm) = (self.side(), self.t, self.cell_mm);
        // Each tile's own buffer is taken out and put back (no allocation once sized), so the
        // tile map is free to read for the coarse cells.
        let keys: Vec<(u32, u32)> = self.tiles.keys().copied().collect();
        for key in keys {
            let Some(mut push) = self.tiles.get_mut(&key).map(|t| std::mem::take(&mut t.grid.wind)) else {
                continue;
            };
            push.clear();
            push.resize(side * side, [0; 2]);
            for j in 0..t {
                for i in 0..t {
                    if let Some(w) = wind.get(self.coarse_of(key, i, j)) {
                        push[self.at(i, j)] = grid::water_push(*w, cell_mm);
                    }
                }
            }
            let Some(tile) = self.tiles.get_mut(&key) else {
                continue;
            };
            for (c, p) in push.iter_mut().enumerate() {
                if *p == [0; 2] {
                    continue;
                }
                if tile
                    .grid
                    .cell_slots(c)
                    .iter()
                    .any(|s| s.kind != EMPTY && s.vol > 0)
                {
                    tile.grid.stir_cell(c);
                    tile.busy = true;
                } else {
                    *p = [0; 2];
                }
            }
            tile.grid.wind = push;
        }
    }

    /// Steps every tile that moved or whose neighbour did: halos filled from the neighbours,
    /// first halves, outflows traded and refusals shared, second halves. Returns the fine
    /// cells stepped.
    pub fn step(&mut self, jobs: &Jobs) -> usize {
        let keys: Vec<(u32, u32)> = self.tiles.keys().copied().collect();
        let near_busy = |tiles: &BTreeMap<(u32, u32), Tile>, k: (u32, u32)| {
            tiles.get(&k).is_some_and(|t| t.busy)
                || (0..4).any(|d| neighbour_key(k, d).is_some_and(|n| tiles.get(&n).is_some_and(|t| t.busy)))
        };
        let run: Vec<(u32, u32)> = keys
            .iter()
            .copied()
            .filter(|k| near_busy(&self.tiles, *k))
            .collect();
        if run.is_empty() {
            return 0;
        }
        for &key in &run {
            self.fill_halo(key, HaloPart::All);
        }
        // The halves of the step run on the pool, a tile per job: each sees only its own
        // grid (the halos hold the copies it needs).
        let consts = &self.consts;
        let mut list: Vec<&mut Tile> = self
            .tiles
            .iter_mut()
            .filter(|(k, _)| run.binary_search(k).is_ok())
            .map(|(_, t)| t)
            .collect();
        jobs.for_each_mut_heavy(&mut list, |_, t| {
            t.pending = t.grid.step_a(consts, &Jobs::inline());
        });
        let new_kind = list
            .iter()
            .any(|t| t.pending.as_ref().is_some_and(|p| p.new_kind));
        // A tile that does not step this tick neither sends nor takes: a pipe from a tile
        // that steps into it stops for this tick (the stepping tile is busy, so its
        // neighbour steps from the next tick on).
        for &key in &run {
            for d in 0..4 {
                let quiet = neighbour_key(key, d)
                    .is_some_and(|n| self.tiles.contains_key(&n) && run.binary_search(&n).is_err());
                if quiet {
                    self.stop_face(key, d);
                }
            }
        }
        // Each side's first half is done: the halos take the neighbours' new outflows, each
        // tile refuses types it has no room for, the zeros go back to their owners, and the
        // halos take the outflows once more.
        for &key in &run {
            self.fill_halo(key, HaloPart::Out);
        }
        if new_kind {
            for &key in &run {
                if let Some(t) = self.tiles.get_mut(&key) {
                    t.grid.refuse_all();
                }
            }
            for &key in &run {
                self.return_refusals(key);
            }
            for &key in &run {
                self.fill_halo(key, HaloPart::Out);
            }
        }
        let consts = &self.consts;
        let mut list: Vec<&mut Tile> = self
            .tiles
            .iter_mut()
            .filter(|(k, _)| run.binary_search(k).is_ok())
            .map(|(_, t)| t)
            .collect();
        jobs.for_each_mut_heavy(&mut list, |_, t| {
            if let Some(p) = t.pending.take() {
                t.grid.step_b(p, consts, &Jobs::inline());
            }
            t.busy = t.grid.awake.iter().any(|a| *a);
            t.touched = true;
            // Halos hold copies only during a step: walls again, so a saved tile holds its
            // own cells alone.
            for cell in 0..t.grid.cells() {
                if t.grid.in_halo(cell) {
                    t.grid.wall(cell);
                }
            }
        });
        run.len() * self.t * self.t
    }

    /// Fills the halo of tile `key` from its neighbours' edge cells (walls where there is
    /// none): every array, or (`Out`) the outflows only.
    fn fill_halo(&mut self, key: (u32, u32), part: HaloPart) {
        let Some(mut tile) = self.tiles.remove(&key) else {
            return;
        };
        let t = self.t;
        for d in 0..4 {
            let other = neighbour_key(key, d).and_then(|n| self.tiles.get(&n));
            for n in 0..t {
                // Halo cell on side d, and the neighbour's interior cell it mirrors.
                let (hi, hj, oi, oj) = match d {
                    0 => (t, n, 0, n),
                    1 => (usize::MAX, n, t - 1, n),
                    2 => (n, t, n, 0),
                    _ => (n, usize::MAX, n, t - 1),
                };
                let h = hj.wrapping_add(1) * self.side() + hi.wrapping_add(1);
                match (other, part) {
                    (Some(o), HaloPart::All) => tile.grid.copy_cell(h, &o.grid, self.at(oi, oj)),
                    (Some(o), HaloPart::Out) => {
                        let (a, b, l) = (
                            h * tile.grid.layers,
                            self.at(oi, oj) * o.grid.layers,
                            tile.grid.layers,
                        );
                        tile.grid.out[a..a + l].copy_from_slice(&o.grid.out[b..b + l]);
                    }
                    (None, HaloPart::All) => tile.grid.wall(h),
                    (None, HaloPart::Out) => {}
                }
            }
        }
        self.tiles.insert(key, tile);
    }

    /// Stops every pipe of tile `key` through its side `d`.
    fn stop_face(&mut self, key: (u32, u32), d: usize) {
        let t = self.t;
        let side = self.side();
        let Some(tile) = self.tiles.get_mut(&key) else {
            return;
        };
        for n in 0..t {
            let (i, j) = match d {
                0 => (t - 1, n),
                1 => (0, n),
                2 => (n, t - 1),
                _ => (n, 0),
            };
            let c = (j + 1) * side + i + 1;
            for si in 0..tile.grid.layers {
                tile.grid.out[c * tile.grid.layers + si][d] = 0;
            }
        }
    }

    /// A refusal zeroes a pipe in a tile's halo: the same pipe in the neighbour that owns it
    /// stops too.
    fn return_refusals(&mut self, key: (u32, u32)) {
        let Some(tile) = self.tiles.remove(&key) else {
            return;
        };
        let t = self.t;
        for d in 0..4 {
            let Some(nk) = neighbour_key(key, d) else {
                continue;
            };
            let Some(o) = self.tiles.get_mut(&nk) else {
                continue;
            };
            for n in 0..t {
                let (hi, hj, oi, oj) = match d {
                    0 => (t, n, 0, n),
                    1 => (usize::MAX, n, t - 1, n),
                    2 => (n, t, n, 0),
                    _ => (n, usize::MAX, n, t - 1),
                };
                let h = hj.wrapping_add(1) * (t + 2) + hi.wrapping_add(1);
                let oc = (oj + 1) * (t + 2) + oi + 1;
                for si in 0..tile.grid.layers {
                    // The halo cell's pipe back into this tile.
                    let f = BACK[d];
                    if tile.grid.out[h * tile.grid.layers + si][f] == 0 {
                        o.grid.out[oc * o.grid.layers + si][f] = 0;
                    }
                }
            }
        }
        self.tiles.insert(key, tile);
    }

    /// What each owned coarse cell sends and receives through faces to unowned cells (or
    /// out of an open edge) in the coarse step now between its halves: `(cell, face, kind,
    /// net cm3 in)`.
    pub fn seam_flows(&self, coarse: &Grid) -> Vec<(usize, usize, u8, i64)> {
        let mut v = Vec::new();
        for &key in self.tiles.keys() {
            for b in 0..self.k {
                for a in 0..self.k {
                    let c = self.coarse_cell(key, a, b);
                    let (x, z) = ((c % coarse.nx) as i64, (c / coarse.nx) as i64);
                    for d in 0..4 {
                        let (nx, nz) = (x + i64::from(DIRS[d].0), z + i64::from(DIRS[d].1));
                        let n = (nx >= 0 && nz >= 0 && nx < coarse.nx as i64 && nz < coarse.nz as i64)
                            .then(|| nz as usize * coarse.nx + nx as usize);
                        if n.is_some_and(|n| coarse.owned[n]) || (n.is_none() && !coarse.open) {
                            continue;
                        }
                        let mut net: Vec<(u8, i64)> = Vec::new();
                        let mut count = |k: u8, v: i64| match net.iter_mut().find(|e| e.0 == k) {
                            Some(e) => e.1 += v,
                            None => net.push((k, v)),
                        };
                        for si in 0..coarse.layers {
                            let s = coarse.slots[c * coarse.layers + si];
                            if s.kind != EMPTY {
                                let m = moved(
                                    coarse.out[c * coarse.layers + si][d],
                                    coarse.carry[c * coarse.layers + si][d],
                                );
                                count(s.kind, -(m as i64));
                            }
                            if let Some(n) = n {
                                let s = coarse.slots[n * coarse.layers + si];
                                if s.kind != EMPTY {
                                    let k = n * coarse.layers + si;
                                    let m = moved(coarse.out[k][BACK[d]], coarse.carry[k][BACK[d]]);
                                    count(s.kind, m as i64);
                                }
                            }
                        }
                        for (k, m) in net {
                            if m != 0 {
                                v.push((c, d, k, m));
                            }
                        }
                    }
                }
            }
        }
        v
    }

    /// Moves the seam flows of a coarse step into the tiles: what came in is added along the
    /// strip of fine cells on that face (lowest first), what went out is taken from that
    /// strip and, where it holds too little, from the rest of the coarse cell. Returns what
    /// no fine cell had room for.
    pub fn apply_seams(&mut self, flows: &[(usize, usize, u8, i64)]) -> Vec<Refused> {
        let mut refused = Vec::new();
        // In first, so a cell that both takes and gives never runs short.
        let ins = flows.iter().filter(|f| f.3 > 0);
        let outs = flows.iter().filter(|f| f.3 < 0);
        for &(c, d, kind, m) in ins.chain(outs) {
            let (cx, cz) = (c % self.coarse.0, c / self.coarse.0);
            let key = ((cx / self.k) as u32, (cz / self.k) as u32);
            let (a, b) = (cx % self.k, cz % self.k);
            let strip = self.strip(a, b, d);
            let cells: Vec<usize> = self.footprint(a, b).collect();
            let Some(tile) = self.tiles.get_mut(&key) else {
                continue;
            };
            tile.busy = true;
            tile.touched = true;
            if m > 0 {
                let left = fill(&mut tile.grid, &strip, kind, m as u64, &self.consts);
                let left = fill(&mut tile.grid, &cells, kind, left, &self.consts);
                if left > 0 {
                    refused.push(Refused { kind, vol: left });
                }
            } else {
                let want = m.unsigned_abs();
                let got = take(&mut tile.grid, &strip, kind, want, &self.consts);
                if got < want {
                    take(&mut tile.grid, &cells, kind, want - got, &self.consts);
                }
            }
        }
        refused
    }

    /// Fluid in the tiles per type, own layers and dissolved (for the ledger check).
    pub fn stored(&self, kind: u8) -> u64 {
        let mut v = 0;
        for tile in self.tiles.values() {
            for j in 0..self.t {
                for i in 0..self.t {
                    v += tile.grid.amount(self.at(i, j), kind, &self.consts);
                }
            }
        }
        v
    }

    /// A tile's grid to change: it steps next tick and its shadows are set again.
    pub fn grid_mut(&mut self, key: (u32, u32)) -> Option<&mut Grid> {
        self.tiles.get_mut(&key).map(|t| {
            t.busy = true;
            t.touched = true;
            &mut t.grid
        })
    }

    pub fn grid(&self, key: (u32, u32)) -> Option<&Grid> {
        self.tiles.get(&key).map(|t| &t.grid)
    }

    /// Fine cells of open tiles whose centres are in `region`, by tile then cell order.
    pub fn cells_in(&self, region: &crate::Region) -> Vec<((u32, u32), usize)> {
        let (_, _, _, o) = self.coarse;
        let l = self.cell_mm as f32 / 1000.0;
        let mut v = Vec::new();
        for key in self.tiles.keys() {
            for j in 0..self.t {
                let z = o[1] + ((key.1 as usize * self.t + j) as f32 + 0.5) * l;
                for i in 0..self.t {
                    let x = o[0] + ((key.0 as usize * self.t + i) as f32 + 0.5) * l;
                    if region.holds(x, z) {
                        v.push((*key, self.at(i, j)));
                    }
                }
            }
        }
        v
    }

    /// The tile and tile grid cell at world (`x`, `z`), when a tile is open there.
    pub fn key_at(&self, x: f32, z: f32) -> Option<((u32, u32), usize)> {
        let (nx, nz, _, o) = self.coarse;
        let lf = self.cell_mm as f32 / 1000.0;
        let (fx, fz) = (((x - o[0]) / lf).floor(), ((z - o[1]) / lf).floor());
        if fx < 0.0 || fz < 0.0 || fx as usize >= nx * self.ratio || fz as usize >= nz * self.ratio {
            return None;
        }
        let (gx, gz) = (fx as usize, fz as usize);
        let key = ((gx / self.t) as u32, (gz / self.t) as u32);
        self.tiles
            .contains_key(&key)
            .then(|| (key, self.at(gx % self.t, gz % self.t)))
    }

    /// Fine cells per coarse cell.
    pub fn per_coarse(&self) -> u64 {
        (self.ratio * self.ratio) as u64
    }

    /// The tile grid and cell at world (`x`, `z`), when a tile is open there.
    pub fn cell_at(&self, x: f32, z: f32) -> Option<(&Grid, usize)> {
        let (nx, nz, _, o) = self.coarse;
        let lf = self.cell_mm as f32 / 1000.0;
        let (fx, fz) = (((x - o[0]) / lf).floor(), ((z - o[1]) / lf).floor());
        if fx < 0.0 || fz < 0.0 || fx as usize >= nx * self.ratio || fz as usize >= nz * self.ratio {
            return None;
        }
        let (gx, gz) = (fx as usize, fz as usize);
        let key = ((gx / self.t) as u32, (gz / self.t) as u32);
        self.tiles
            .get(&key)
            .map(|t| (&t.grid, self.at(gx % self.t, gz % self.t)))
    }

    /// Writes every tile's text into `encoded`; returns whether it changed.
    pub fn encode(&mut self) -> bool {
        let mut v = Vec::with_capacity(self.tiles.len());
        for (key, tile) in &self.tiles {
            let chunks: Vec<String> = (0..tile.grid.awake.len())
                .filter_map(|c| codec::encode(&tile.grid, c))
                .collect();
            v.push(format!("{},{},{}|{}", key.0, key.1, tile.idle, chunks.join(";")));
        }
        let changed = v != self.encoded;
        self.encoded = v;
        changed
    }

    /// Reads saved tiles into their grids and marks their coarse cells owned.
    pub fn decode(
        &mut self,
        texts: &[String],
        coarse: &mut Grid,
        cc: &[Consts],
        dt: f32,
        seam: Seam,
    ) -> std::result::Result<(), String> {
        for text in texts {
            let (head, body) = text.split_once('|').ok_or("a tile string has no `|`")?;
            let nums: Vec<u32> = head
                .split(',')
                .map(|n| {
                    n.parse::<u32>()
                        .map_err(|_| format!("tile `{head}` is not three numbers"))
                })
                .collect::<std::result::Result<_, _>>()?;
            let [tx, tz, idle] = nums[..] else {
                return Err(format!("tile `{head}` is not three numbers"));
            };
            if tx as usize >= self.coarse.0 / self.k || tz as usize >= self.coarse.1 / self.k {
                return Err(format!("tile {tx},{tz} is outside the field"));
            }
            let key = (tx, tz);
            let mut grid = self.new_grid(key, coarse.layers, dt, seam);
            for chunk in body.split(';').filter(|c| !c.is_empty()) {
                codec::decode(&mut grid, chunk, &self.consts).map_err(|m| format!("tile {tx},{tz}: {m}"))?;
            }
            if (0..grid.cells())
                .any(|c| grid.in_halo(c) && grid.cell_slots(c).iter().any(|s| s.kind != EMPTY))
            {
                return Err(format!("tile {tx},{tz} holds fluid in its halo"));
            }
            self.tiles.insert(
                key,
                Tile {
                    grid,
                    idle,
                    busy: true,
                    touched: true,
                    pending: None,
                },
            );
            self.own(key, coarse, true);
        }
        let keys: Vec<(u32, u32)> = self.tiles.keys().copied().collect();
        for key in keys {
            self.sync_shadows(key, coarse, cc);
        }
        self.encode();
        Ok(())
    }

    /// Every shadow set to its tile again (after a step of the tiles or the coarse grid).
    pub fn sync_all(&mut self, coarse: &mut Grid, cc: &[Consts]) {
        let keys: Vec<(u32, u32)> = self
            .tiles
            .iter()
            .filter(|(_, t)| t.touched)
            .map(|(k, _)| *k)
            .collect();
        for key in keys {
            self.sync_shadows(key, coarse, cc);
            if let Some(t) = self.tiles.get_mut(&key) {
                t.touched = false;
            }
        }
    }
}

#[derive(Clone, Copy)]
enum HaloPart {
    All,
    Out,
}

/// The tile beside `key` through face `d`, if the index stays positive.
fn neighbour_key(key: (u32, u32), d: usize) -> Option<(u32, u32)> {
    let x = i64::from(key.0) + i64::from(DIRS[d].0);
    let z = i64::from(key.1) + i64::from(DIRS[d].1);
    (x >= 0 && z >= 0 && x <= i64::from(u32::MAX) && z <= i64::from(u32::MAX)).then_some((x as u32, z as u32))
}

/// Adds `vol` cm3 of `kind` over `cells` to a level, lowest surface first (an integer
/// search for the highest level that does not need more), the few cubic centimetres the
/// floors leave one per cell from the lowest. Returns what did not fit.
pub(crate) fn fill(g: &mut Grid, cells: &[usize], kind: u8, vol: u64, consts: &[Consts]) -> u64 {
    if vol == 0 || cells.is_empty() {
        return vol;
    }
    // A dissolving type goes into carriers where they are; no level to find.
    if consts[kind as usize].dissolves() {
        let n = cells.len() as u64;
        let mut left = vol;
        for (i, &c) in cells.iter().enumerate() {
            let share = vol / n + u64::from((i as u64) < vol % n);
            left -= g.add(c, kind, share, consts);
        }
        // What found no carrier and no free layer: any cell that still takes it.
        for &c in cells {
            if left == 0 {
                break;
            }
            left -= g.add(c, kind, left, consts);
        }
        return left;
    }
    let ok: Vec<usize> = cells
        .iter()
        .copied()
        .filter(|c| g.cell_slots(*c).iter().any(|s| s.kind == kind || s.kind == EMPTY))
        .collect();
    if ok.is_empty() {
        return vol;
    }
    let base: Vec<i64> = ok.iter().map(|c| g.surface_um(*c)).collect();
    let need = |h: i64| -> u128 { base.iter().map(|b| u128::from(g.vol_of_um(h - b))).sum() };
    let lo0 = *base.iter().min().unwrap_or(&0);
    let (mut lo, mut hi) = (lo0, lo0 + 1);
    while need(hi) <= u128::from(vol) {
        hi = lo0 + (hi - lo0) * 2;
    }
    // need(lo) <= vol < need(hi)
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if need(mid) <= u128::from(vol) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let mut left = vol;
    let mut order: Vec<usize> = (0..ok.len()).collect();
    order.sort_by_key(|i| (base[*i], *i));
    for &i in &order {
        let v = g.vol_of_um(lo - base[i]);
        left -= g.add(ok[i], kind, v.min(left), consts);
    }
    // The rest, one cubic centimetre at a time from the lowest cell, round and round.
    while left > 0 {
        let before = left;
        for &i in &order {
            if left == 0 {
                break;
            }
            let each = (left / ok.len() as u64).max(1).min(left);
            left -= g.add(ok[i], kind, each, consts);
        }
        if left == before {
            break;
        }
    }
    left
}

/// Takes up to `vol` cm3 of `kind` from `cells` in proportion to what each holds (floor;
/// the rest from the first cells in order). Returns what was taken.
pub(crate) fn take(g: &mut Grid, cells: &[usize], kind: u8, vol: u64, consts: &[Consts]) -> u64 {
    let have: Vec<u64> = cells.iter().map(|c| g.amount(*c, kind, consts)).collect();
    let total: u128 = have.iter().map(|h| u128::from(*h)).sum();
    let want = u128::from(vol).min(total);
    if want == 0 {
        return 0;
    }
    let mut plan: Vec<u64> = have
        .iter()
        .map(|h| (u128::from(*h) * want / total) as u64)
        .collect();
    let mut left = want - plan.iter().map(|p| u128::from(*p)).sum::<u128>();
    for (p, h) in plan.iter_mut().zip(&have) {
        if left == 0 {
            break;
        }
        let room = u128::from(h - *p).min(left);
        *p += room as u64;
        left -= room;
    }
    let mut got = 0;
    for (p, &c) in plan.iter().zip(cells) {
        if *p > 0 {
            got += g.take(c, kind, *p, consts).got;
        }
    }
    got
}

/// Adds to or takes from coarse cell `c` until it holds `target` cm3 of `kind`.
fn match_amount(g: &mut Grid, c: usize, kind: u8, target: u64, consts: &[Consts]) {
    let cur = g.amount(c, kind, consts);
    if cur < target {
        g.add(c, kind, target - cur, consts);
    } else if cur > target {
        g.take(c, kind, cur - target, consts);
    }
}
