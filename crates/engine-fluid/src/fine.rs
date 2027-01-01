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
//! On a round world (package PHY-18, decision 0599) the tiles lie on the face strip as the
//! coarse cells do. A face is a whole number of tiles, so a tile never crosses a face edge;
//! a tile on an edge fills its halo from the tile across it through the core edge table at
//! fine-cell scale, with the neighbour's four directions turned into its own, and the seam
//! flows of the coarse step look across an edge as the coarse step does.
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
use engine_core::round::{EdgeTable, FACES, STEPS, Sphere};
use engine_core::shared_text::SharedText;
use engine_jobs::Jobs;
use std::collections::BTreeMap;

/// Fine tiles for a field (on the field's entity). Without it a field has one scale.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct FluidFine {
    /// Fine cells per coarse cell side (2 to 64); the coarse `cell_mm` must divide by it.
    /// Water deeper than (0.5 x fine cell / step)^2 / g is pulled as if that deep, so its
    /// waves run slower than real but stay bounded (decision 0874): at 1/60 s, 1 m fine cells
    /// keep true waves to 92 m, 0.5 m to 23 m, 0.25 m to 5.7 m, 0.125 m to 1.4 m.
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
    pub tiles: Vec<SharedText>,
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

/// On a [`FluidFocus`]'s entity: how far past its radius it keeps tiles open, in metres.
/// Without it a focus keeps every tile within its radius plus one tile side, so tiles that
/// opened beside it (for another focus that passed) stay while it stays. With `m` 0 it keeps
/// only the tiles it opens itself; the others close after the field's `keep_ticks`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct FluidFocusKeep {
    /// Metres past the focus's radius (negative counts as 0).
    pub m: f32,
}

/// The world's ground seam, when a field's ground comes from it (PHY-10): the world to read
/// and the ground module's functions (a table of function pointers, copied).
pub(crate) type Seam<'a> = Option<(&'a World, engine_core::ground::GroundAccess)>;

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
    /// Under `FluidSettle` (decision 0965): steps in a row in which almost nothing moved, at
    /// most [`CALM_STEPS`]; there the tile stands still.
    calm: u32,
    /// Cubic centimetres that crossed the seam over those steps and since.
    owed: u64,
    /// The wind's push over its coarse cells when it came to stand (empty: none).
    push: Vec<[i64; 2]>,
    /// Between the halves of a step.
    pending: Option<Pending>,
}

impl Tile {
    fn stands(&self) -> bool {
        self.calm >= CALM_STEPS
    }

    /// Something changed in the tile: it steps next tick, and counts its calm steps afresh.
    pub fn stir(&mut self) {
        self.busy = true;
        self.touched = true;
        self.calm = 0;
        self.owed = 0;
        self.push.clear();
    }

    /// After a step: counts it when almost nothing flowed, and lets the tile stand after
    /// enough of those. The count and the wind it stood in are saved, so a load goes on the
    /// same.
    fn count_calm(&mut self, calm: Calm, ratio: usize) {
        let g = &self.grid;
        let mut flow = 0u64;
        for c in 0..g.cells() {
            if !g.in_halo(c) {
                for si in c * g.layers..(c + 1) * g.layers {
                    flow = g.out[si].iter().fold(flow, |a, o| a.saturating_add(*o));
                }
            }
        }
        if flow > calm.flow_q24 {
            (self.calm, self.owed) = (0, 0);
            self.push.clear();
        } else if !self.stands() {
            self.calm += 1;
            if self.stands() {
                self.push = coarse_push(g, ratio);
            }
        }
        self.busy &= !self.stands();
    }

    /// `vol` cm3 crossed the seam. Under `calm` a little does not count as something moving:
    /// a tile that stands takes it and stands on, until as much as the limit has crossed.
    fn crossed(&mut self, vol: u64, calm: Option<Calm>) {
        self.touched = true;
        self.owed = self.owed.saturating_add(vol);
        if calm.is_none_or(|c| self.owed >= c.stir_cm3) {
            self.stir();
        }
        self.busy |= !self.stands();
    }
}

/// When a tile counts as calm under `FluidSettle` (decision 0965).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Calm {
    /// Outflow of all faces of the tile in one step (1/16777216 cm3) that counts as nothing.
    flow_q24: u64,
    /// Cubic centimetres over the seam that stir the tile.
    stir_cm3: u64,
}

impl Calm {
    /// For a tile `side_mm` wide stepped every `dt` seconds: over the seam it takes `level_mm`
    /// of water over the whole tile to stir it, and inside it less than that must flow in a
    /// second. `None` when the rule is off.
    pub fn new(level_mm: f32, side_mm: f64, dt: f32) -> Option<Calm> {
        if level_mm.is_nan() || level_mm <= 0.0 {
            return None;
        }
        let cm3 = (side_mm * side_mm * f64::from(level_mm) / 1e3).min(1e12);
        let whole = |v: f64| libm::round(v) as u64;
        Some(Calm {
            flow_q24: whole(cm3 * f64::from(dt) * f64::from(1u32 << grid::OUT_SHIFT)),
            stir_cm3: whole(cm3).max(1),
        })
    }
}

/// Calm steps in a row after which a tile stands still: two seconds of 60 ticks, longer than
/// a wave in a tile stands at its turn.
const CALM_STEPS: u32 = 120;

/// Water no deeper than this (micrometres) is a film under `FluidSettle`: left on a slope, it
/// says nothing about the level beside it.
pub(crate) const FILM_UM: i64 = 1000;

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
    pub encoded: Vec<SharedText>,
    /// Kinds in the order differences are settled: own layers first, dissolving types last
    /// (taking a carrier takes what is dissolved in it).
    pub order: Vec<u8>,
    /// Scratch: per kind sums (reused, no allocation per tick).
    sums: Vec<u64>,
    /// A round world's faces, `None` on a flat field.
    round: Option<FineRound>,
    /// Tiles come to stand (`FluidSettle` on the field).
    calm: Option<Calm>,
}

/// Fine cells of the tiles stepping in a tick below which they step on the calling thread:
/// 16 tiles of 16 x 16 cells. Measured on 4 cores (decision 0860): 3 to 12 tiles of 256 cells
/// took 2 to 40 % longer on the pool than on one thread; from about 20 tiles, or 5 tiles of
/// 1,024 cells, the pool wins.
pub const PARALLEL_MIN_CELLS: usize = 4096;

/// How fine tiles meet across a round world's face edges (PHY-18, decision 0599). Plain
/// tables held by value (a few kilobytes), made once when the field loads.
pub(crate) struct FineRound {
    sphere: Sphere,
    /// Tiles along a face side.
    nt: usize,
    /// Steps between tiles of the tile strip.
    tiles: EdgeTable,
    /// Steps between fine cells of the fine strip (`nt * t` a face side).
    cells: EdgeTable,
    /// Per face and side: `turn[e]` is the direction on this face of the neighbour face's
    /// direction `e` (a quarter turn, or none, at each edge).
    turn: [[[usize; 4]; 4]; FACES],
}

impl FineRound {
    fn new(sphere: Sphere, nt: usize, t: usize) -> FineRound {
        let nf = (nt * t) as i64;
        let cells = EdgeTable::new(nf);
        let mut turn = [[[0, 1, 2, 3]; 4]; FACES];
        for (f, sides) in turn.iter_mut().enumerate() {
            for (d, tr) in sides.iter_mut().enumerate() {
                // Two cells along the edge and the two cells beyond them: the step between the
                // latter is this face's direction along the edge, seen from the other face.
                let edge = |k: i64| match d {
                    0 => (nf - 1, k),
                    1 => (0, k),
                    2 => (k, nf - 1),
                    _ => (k, 0),
                };
                let (i0, j0) = edge(0);
                let (i1, j1) = edge(1);
                let (_, a0, b0, back) = cells.step(f, i0, j0, d);
                let (_, a1, b1, _) = cells.step(f, i1, j1, d);
                let along_there = STEPS.iter().position(|s| *s == (a1 - a0, b1 - b0)).unwrap_or(0);
                let along_here = if d < 2 { 2 } else { 0 };
                tr[back] = BACK[d];
                tr[BACK[back]] = d;
                tr[along_there] = along_here;
                tr[BACK[along_there]] = BACK[along_here];
            }
        }
        FineRound {
            sphere,
            nt,
            tiles: EdgeTable::new(nt as i64),
            cells,
            turn,
        }
    }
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
    /// Fine tiles over `coarse`; `round` is the sphere when the field is a round world's face
    /// strip (its faces are `coarse.nz` cells a side).
    pub fn new(
        f: &FluidFine,
        coarse: &Grid,
        origin: [f32; 3],
        consts: Vec<Consts>,
        ground: GroundSrc,
        round: Option<Sphere>,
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
            calm: None,
            order,
            // A face of `nz` cells is `nz / k` tiles (the check above): no tile crosses an edge.
            round: round.map(|sp| FineRound::new(sp, coarse.nz / k, t)),
        })
    }

    /// The tile beside `key` through side `d`: across a face edge on a round world.
    fn nbr(&self, key: (u32, u32), d: usize) -> Option<(u32, u32)> {
        let Some(r) = &self.round else {
            return neighbour_key(key, d);
        };
        let (f, i) = (key.0 as usize / r.nt, key.0 as usize % r.nt);
        let (g, a, b, _) = r.tiles.step(f, i as i64, i64::from(key.1), d);
        Some(((g * r.nt) as u32 + a as u32, b as u32))
    }

    /// The neighbour cells beyond side `d` of tile `key`, in the order of the halo cells
    /// there: a side maps onto the neighbour tile's side in a line, so two cells give it.
    fn side_map(&self, key: (u32, u32), d: usize) -> Option<Beyond> {
        let (_, _, i0, j0) = halo_cell(self.t, 0, d);
        let (_, _, i1, j1) = halo_cell(self.t, 1, d);
        let a = self.beyond(key, i0, j0, d)?;
        let b = self.beyond(key, i1, j1, d)?;
        Some(Beyond {
            stride: b.cell as isize - a.cell as isize,
            ..a
        })
    }

    /// The cell beyond interior cell (`i`, `j`) of tile `key` through side `d`: its cell in
    /// the tile [`Fine::nbr`] names, the direction there that looks back, and the turn of its directions
    /// into this tile's (`None`: the same directions).
    fn beyond(&self, key: (u32, u32), i: usize, j: usize, d: usize) -> Option<Beyond> {
        let t = self.t;
        // A side inside a face (most of them) meets its neighbour as on flat ground.
        let inner = self.round.as_ref().is_none_or(|r| {
            let i = i64::from(key.0) % r.nt as i64 + i64::from(DIRS[d].0);
            let j = i64::from(key.1) + i64::from(DIRS[d].1);
            i >= 0 && j >= 0 && i < r.nt as i64 && j < r.nt as i64
        });
        let r = match &self.round {
            Some(r) if !inner => r,
            _ => {
                let (oi, oj) = match d {
                    0 => (0, j),
                    1 => (t - 1, j),
                    2 => (i, 0),
                    _ => (i, t - 1),
                };
                return neighbour_key(key, d).map(|_| Beyond {
                    cell: self.at(oi, oj),
                    stride: 0,
                    back: BACK[d],
                    turn: None,
                });
            }
        };
        let f = key.0 as usize / r.nt;
        let gi = ((key.0 as usize % r.nt) * t + i) as i64;
        let gj = (key.1 as usize * t + j) as i64;
        let (g, a, b, back) = r.cells.step(f, gi, gj, d);
        let (a, b) = (a as usize, b as usize);
        // Its tile is `nbr(key, d)`: a side meets one tile.
        Some(Beyond {
            cell: self.at(a % t, b % t),
            stride: 0,
            back,
            turn: (g != f).then_some(r.turn[f][d]),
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
        if let (GroundSrc::Seam, Some((world, access))) = (&self.ground, seam) {
            let read = engine_core::ground::GroundRead {
                x_mm,
                z_mm,
                cell_mm: cell,
                columns: self.t,
                rows: self.t,
            };
            out.resize(read.len(), 0);
            (access.heights)(world, &read, &mut out);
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

    /// Whether some ground under tile `key` is there but not loaded: the ground module answers
    /// no height for the tile's own cells and one for the field's coarse cells, which it gives
    /// whatever is loaded (decision 0652). Ground that is nowhere (past the terrain's edge) is
    /// a wall for both and does not count. The tile's corners are asked first: a focus resting
    /// over unloaded ground asks every tick.
    pub fn unloaded(&self, key: (u32, u32), seam: Seam) -> bool {
        let (GroundSrc::Seam, Some((world, access))) = (&self.ground, seam) else {
            return false;
        };
        let cell = i64::from(self.cell_mm);
        let reader = cell * self.ratio as i64;
        let (x_mm, z_mm) = (
            self.corner.0 + i64::from(key.0) * self.t as i64 * cell,
            self.corner.1 + i64::from(key.1) * self.t as i64 * cell,
        );
        let gone = |i: usize, j: usize, n: usize| {
            let read = engine_core::ground::GroundRead {
                x_mm: x_mm + i as i64 * cell,
                z_mm: z_mm + j as i64 * cell,
                cell_mm: cell,
                columns: n,
                rows: n,
            };
            let none = engine_core::ground::NO_GROUND;
            let mut own = vec![none; read.len()];
            if (access.heights)(world, &read, &mut own) == read.len() {
                return false;
            }
            let mut any = vec![none; read.len()];
            (access.coarse_heights)(world, &read, reader, &mut any);
            own.iter().zip(&any).any(|(a, b)| *a == none && *b != none)
        };
        let last = self.t - 1;
        [(0, 0), (last, 0), (0, last), (last, last)]
            .iter()
            .any(|&(i, j)| gone(i, j, 1))
            || gone(0, 0, self.t)
    }

    /// Tiles within `r` metres of focus `p` (a world position), clipped to the field. On a
    /// round world, per face that faces `p`: the tiles near its point on that face, so
    /// tiles open on both sides of an edge.
    fn tiles_near(&self, p: [f32; 3], r: f32) -> Vec<(u32, u32)> {
        let Some(rd) = &self.round else {
            return self.tiles_near_flat(p[0], p[2], r, 0, None);
        };
        let q = p.map(f64::from);
        let mut out = Vec::new();
        for f in 0..FACES {
            if let Some((s, t)) = rd.sphere.on_face(f, q) {
                // A point further past this face's edge than the radius opens nothing on it.
                let (side, m) = (rd.sphere.side, f64::from(r));
                if s < -m || t < -m || s > side + m || t > side + m {
                    continue;
                }
                out.extend(self.tiles_near_flat(s as f32, t as f32, r, f, Some(rd.nt)));
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// [`Fine::tiles_near`] on a flat field, or (`face_nt`: tiles a face side) on face
    /// `face` of a round world with (`x`, `z`) in metres on that face.
    fn tiles_near_flat(
        &self,
        x: f32,
        z: f32,
        r: f32,
        face: usize,
        face_nt: Option<usize>,
    ) -> Vec<(u32, u32)> {
        let (nx, nz, l, o) = self.coarse;
        let o = if face_nt.is_some() { [0.0; 2] } else { o };
        let side = self.k as f32 * l;
        let (ntx, ntz) = match face_nt {
            Some(n) => (n as i64, n as i64),
            None => ((nx / self.k) as i64, (nz / self.k) as i64),
        };
        let first = (face * face_nt.unwrap_or(0)) as i64;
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
                    out.push(((first + tx) as u32, tz as u32));
                }
            }
        }
        out
    }

    /// Takes the field's `FluidSettle` for steps of `dt` seconds. When it came, went or
    /// changed, every tile steps again and sets its shadows by the new rule.
    pub fn set_calm(&mut self, settle: Option<&crate::FluidSettle>, dt: f32) {
        let side_mm = f64::from(self.cell_mm) * self.t as f64;
        let calm = settle.and_then(|s| Calm::new(s.level_mm, side_mm, dt));
        if calm != self.calm {
            self.calm = calm;
            for t in self.tiles.values_mut() {
                t.stir();
            }
        }
    }

    /// Opens and closes tiles for the foci `(position, radius, keep)`. A tile opens when a
    /// focus is within its radius and its ground is loaded, stays while one is within its
    /// radius plus `keep` metres (`None`: one tile side, [`FluidFocusKeep`]), and closes
    /// `keep_ticks` after the last one left. Returns whether any opened or closed.
    pub fn place(
        &mut self,
        foci: &[([f32; 3], f32, Option<f32>)],
        coarse: &mut Grid,
        cc: &[Consts],
        dt: f32,
        seam: Seam,
    ) -> bool {
        let side = self.k as f32 * self.coarse.2;
        let mut open: Vec<(u32, u32)> = Vec::new();
        let mut keep: Vec<(u32, u32)> = Vec::new();
        for &(p, r, extra) in foci {
            let r = if r > 0.0 { r } else { self.radius };
            open.extend(self.tiles_near(p, r));
            keep.extend(self.tiles_near(p, r + extra.map_or(side, |m| m.max(0.0))));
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
            // Not over ground that is not loaded: its cells would all be walls.
            if !self.tiles.contains_key(&key) && !self.unloaded(key, seam) {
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
            calm: 0,
            owed: 0,
            push: Vec::new(),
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
        self.own(key, coarse, true, true);
        self.tiles.insert(key, tile);
    }

    /// Closes tile `key` if every coarse cell under it can hold its types; the shadows
    /// already hold the tile's sums. Returns whether it closed.
    pub fn close(&mut self, key: (u32, u32), coarse: &mut Grid, cc: &[Consts]) -> bool {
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
        self.own(key, coarse, false, true);
        self.tiles.remove(&key);
        true
    }

    fn coarse_cell(&self, key: (u32, u32), a: usize, b: usize) -> usize {
        self.coarse_of(key, a * self.ratio, b * self.ratio)
    }

    /// Marks the coarse cells of tile `key` owned or not, stops the coarse flows between
    /// owned cells when `stop` (a tile that opens), and gives closed cells their own ground
    /// back. A loaded tile passes `stop` false: its coarse cells were saved as they were, and
    /// the momentum the coarse step's second half leaves on faces between owned cells (the
    /// next first half sets it to zero) must load as saved, or the hash right after a load
    /// differs from the saved one (decision 0862).
    fn own(&self, key: (u32, u32), coarse: &mut Grid, on: bool, stop: bool) {
        if coarse.owned.is_empty() {
            coarse.owned = vec![false; coarse.cells()];
        }
        coarse.seam_still_um = crate::grid::still_um(self.cell_mm);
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
        if !stop {
            return;
        }
        // Faces between two owned cells carry nothing; an old flow there would still move.
        for b in 0..self.k {
            for a in 0..self.k {
                let c = self.coarse_cell(key, a, b);
                for d in 0..4 {
                    // Across a round world's face edge the neighbour looks back another way.
                    let Some((n, back)) = coarse.neighbour(c, d) else {
                        continue;
                    };
                    if coarse.owned[c] && coarse.owned[n] {
                        for si in 0..coarse.layers {
                            coarse.out[c * coarse.layers + si][d] = 0;
                            coarse.carry[c * coarse.layers + si][d] = 0;
                            coarse.out[n * coarse.layers + si][back] = 0;
                            coarse.carry[n * coarse.layers + si][back] = 0;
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
        // Under `FluidSettle` films say nothing about the level, and a cell that holds only
        // films sends nothing (decision 0965).
        let film_um = if self.calm.is_some() { FILM_UM } else { 0 };
        if self.calm.is_some() {
            coarse.held.resize(coarse.owned.len(), false);
        }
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
                    // Water held where the ground went (`Grid::outflow`) has no surface.
                    if g.ground[f] < crate::grid::WALL_UM
                        && g.cell_slots(f).iter().any(|s| s.kind != EMPTY && s.vol > 0)
                    {
                        let level = g.surface_um(f);
                        if level - g.ground[f] > film_um {
                            surf += i128::from(level);
                            wet += 1;
                        }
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
                if self.calm.is_some() && coarse.held[c] != (wet == 0) {
                    coarse.held[c] = wet == 0;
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
                            tile.stir();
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
                                tile.stir();
                            }
                        }
                    }
                }
            }
        }
        refused
    }

    /// Sets every tile's wind push from the coarse wind `wind` (per coarse cell, m/s; empty:
    /// still air) and keeps a tile with wind on its water stepping (PHY-14). With `rest`
    /// (`FluidWindRest`), the wind is held in steps and only wet cells whose push
    /// changed wake their tile.
    pub fn set_wind(&mut self, wind: &[[f32; 2]], rest: Option<crate::FluidWindRest>) {
        for t in self.tiles.values_mut() {
            t.grid.wind_min_pull = if rest.is_some() { grid::WIND_MIN_PULL } else { 0 };
            if wind.is_empty() {
                t.grid.wind.clear();
            }
        }
        if wind.is_empty() {
            for t in self.tiles.values_mut().filter(|t| !t.push.is_empty()) {
                t.stir();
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
            // A tile that had no push yet (just opened, or the wind just rose) wakes wherever
            // it is wet, as without `rest`.
            let fresh = rest.is_none() || push.len() != side * side;
            push.resize(side * side, [0; 2]);
            let Some(tile) = self.tiles.get(&key) else {
                continue;
            };
            let mut stir: Vec<usize> = Vec::new();
            for j in 0..t {
                for i in 0..t {
                    let c = self.at(i, j);
                    let p = match wind.get(self.coarse_of(key, i, j)) {
                        Some(w) => grid::water_push(rest.map_or(*w, |r| r.hold(*w)), cell_mm),
                        None => [0; 2],
                    };
                    let wet = tile
                        .grid
                        .cell_slots(c)
                        .iter()
                        .any(|s| s.kind != EMPTY && s.vol > 0);
                    // A dry cell's push is kept at zero, so water reaching it later counts as
                    // a change and wakes the tile.
                    let p = if wet { p } else { [0; 2] };
                    let changed = if fresh { p != [0; 2] } else { p != push[c] };
                    if wet && changed {
                        stir.push(c);
                    }
                    push[c] = p;
                }
            }
            let ratio = self.ratio;
            let Some(tile) = self.tiles.get_mut(&key) else {
                continue;
            };
            tile.grid.wind = push;
            if tile.stands() {
                // Compared with the wind it came to stand in, which is saved: after a load
                // there is no last push to compare with.
                if coarse_push(&tile.grid, ratio) == tile.push {
                    continue;
                }
                tile.stir();
            }
            for &c in &stir {
                tile.grid.stir_cell(c);
                tile.busy = true;
            }
            if rest.is_none() && !stir.is_empty() {
                tile.stir();
            }
        }
    }

    /// Steps every tile that moved or whose neighbour did: halos filled from the neighbours,
    /// first halves, outflows traded and refusals shared, second halves. Returns the fine
    /// cells stepped.
    pub fn step(&mut self, jobs: &Jobs) -> usize {
        let busy = |k: (u32, u32)| self.tiles.get(&k).is_some_and(|t| t.busy);
        let run: Vec<(u32, u32)> = self
            .tiles
            .keys()
            .copied()
            .filter(|&k| busy(k) || (0..4).any(|d| self.nbr(k, d).is_some_and(busy)))
            .collect();
        if run.is_empty() {
            return 0;
        }
        for &key in &run {
            self.fill_halo(key, HaloPart::All, &run);
        }
        // The halves of the step run on the pool, a tile per job: each sees only its own
        // grid (the halos hold the copies it needs). A few small tiles go faster on this
        // thread than handed out (waking the pool costs more than the work), so the pool is
        // used only from `PARALLEL_MIN_CELLS` cells; each tile steps alone either way, so the
        // result is the same bits.
        let inline = Jobs::inline();
        let jobs = if run.len() * self.t * self.t >= PARALLEL_MIN_CELLS {
            jobs
        } else {
            &inline
        };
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
                let quiet = self
                    .nbr(key, d)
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
            self.fill_halo(key, HaloPart::Out, &run);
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
                self.fill_halo(key, HaloPart::Out, &run);
            }
        }
        let (consts, calm, ratio) = (&self.consts, self.calm, self.ratio);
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
            if let Some(calm) = calm {
                t.count_calm(calm, ratio);
            }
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
    /// none): every array, or (`Out`) the outflows only. `run`: the tiles stepping this tick,
    /// in order; one that does not sends nothing, whatever it last sent (a tile can come to
    /// stand with a film still creeping, decision 0965).
    fn fill_halo(&mut self, key: (u32, u32), part: HaloPart, run: &[(u32, u32)]) {
        let Some(mut tile) = self.tiles.remove(&key) else {
            return;
        };
        let t = self.t;
        for d in 0..4 {
            // A side of a tile meets one tile (faces are whole tiles), so it is looked up once.
            let nbr = self.nbr(key, d);
            let other = nbr.and_then(|k| self.tiles.get(&k));
            let sends = nbr.is_some_and(|k| run.binary_search(&k).is_ok());
            let map = self.side_map(key, d);
            for n in 0..t {
                // Halo cell on side d, and the neighbour's interior cell it mirrors.
                let (hi, hj, _, _) = halo_cell(t, n, d);
                let h = hj.wrapping_add(1) * self.side() + hi.wrapping_add(1);
                let (o, b) = match (other, map) {
                    (Some(o), Some(m)) => (o, m),
                    _ => {
                        if let HaloPart::All = part {
                            tile.grid.wall(h);
                        }
                        continue;
                    }
                };
                let cell = b.cell(n);
                match (part, b.turn) {
                    (HaloPart::All, None) => tile.grid.copy_cell(h, &o.grid, cell),
                    (HaloPart::All, Some(turn)) => tile.grid.copy_cell_turned(h, &o.grid, cell, turn),
                    (HaloPart::Out, turn) => {
                        let (a, c, l) = (h * tile.grid.layers, cell * o.grid.layers, tile.grid.layers);
                        match turn {
                            _ if !sends => tile.grid.out[a..a + l].fill([0; 4]),
                            None => tile.grid.out[a..a + l].copy_from_slice(&o.grid.out[c..c + l]),
                            Some(turn) => {
                                for s in 0..l {
                                    tile.grid.out[a + s] = grid::turned(o.grid.out[c + s], turn);
                                }
                            }
                        }
                    }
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
            let Some(nk) = self.nbr(key, d) else {
                continue;
            };
            let Some(b) = self.side_map(key, d) else {
                continue;
            };
            let Some(o) = self.tiles.get_mut(&nk) else {
                continue;
            };
            for n in 0..t {
                let (hi, hj, _, _) = halo_cell(t, n, d);
                let h = hj.wrapping_add(1) * (t + 2) + hi.wrapping_add(1);
                let oc = b.cell(n);
                for si in 0..tile.grid.layers {
                    // The halo cell's pipe back into this tile is the neighbour cell's pipe
                    // through its side that looks back.
                    if tile.grid.out[h * tile.grid.layers + si][BACK[d]] == 0 {
                        o.grid.out[oc * o.grid.layers + si][b.back] = 0;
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
                    for d in 0..4 {
                        // The neighbour and its side that looks back (another side across a
                        // round world's face edge).
                        let nb = coarse.neighbour(c, d);
                        if nb.is_some_and(|(n, _)| coarse.owned[n]) || (nb.is_none() && !coarse.open) {
                            continue;
                        }
                        let mut net: Vec<(u8, i64)> = Vec::new();
                        let mut count = |k: u8, v: i64| match net.iter_mut().find(|e| e.0 == k) {
                            Some(e) => e.1 += v,
                            None => net.push((k, v)),
                        };
                        for si in 0..coarse.layers {
                            let s = coarse.slots[c * coarse.layers + si];
                            // In bands (decision 0863) only cells of the band send.
                            if s.kind != EMPTY && coarse.sends(c) {
                                let m = moved(
                                    coarse.out[c * coarse.layers + si][d],
                                    coarse.carry[c * coarse.layers + si][d],
                                );
                                count(s.kind, -(m as i64));
                            }
                            if let Some((n, back)) = nb {
                                let s = coarse.slots[n * coarse.layers + si];
                                if s.kind != EMPTY && coarse.sends(n) {
                                    let k = n * coarse.layers + si;
                                    let m = moved(coarse.out[k][back], coarse.carry[k][back]);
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
        let calm = self.calm;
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
            tile.crossed(m.unsigned_abs(), calm);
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
            t.stir();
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

    /// Every interior cell of every open tile, by tile then row, with its centre in world
    /// metres (WLD-23's bulk seam groups them by weather cell in one visit).
    pub fn each_cell(&self, mut f: impl FnMut((u32, u32), usize, f32, f32)) {
        let (_, _, _, o) = self.coarse;
        let l = self.cell_mm as f32 / 1000.0;
        for key in self.tiles.keys() {
            for j in 0..self.t {
                let z = o[1] + ((key.1 as usize * self.t + j) as f32 + 0.5) * l;
                for i in 0..self.t {
                    let x = o[0] + ((key.0 as usize * self.t + i) as f32 + 0.5) * l;
                    f(*key, self.at(i, j), x, z);
                }
            }
        }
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

    /// How far off level fine water at rest may stand from one coarse cell to the next,
    /// micrometres: its own threshold on each of the fine faces between them.
    pub fn slack_um(&self) -> i64 {
        crate::grid::still_um(self.cell_mm) * self.ratio as i64
    }

    /// Fine cells per coarse cell.
    pub fn per_coarse(&self) -> u64 {
        (self.ratio * self.ratio) as u64
    }

    /// The tile grid and cell at world (`x`, `z`), when a tile is open there.
    pub fn cell_at(&self, x: f32, z: f32) -> Option<(&Grid, usize)> {
        let (nx, nz, _, o) = self.coarse;
        let lf = self.cell_mm as f32 / 1000.0;
        let (fx, fz) = ((x - o[0]) / lf, (z - o[1]) / lf);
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
            let mut head = format!("{},{},{}", key.0, key.1, tile.idle);
            if self.calm.is_some() {
                head += &format!(",{},{},{}", u8::from(tile.busy), tile.calm, tile.owed);
                for p in &tile.push {
                    head += &format!(",{},{}", p[0], p[1]);
                }
            }
            v.push(SharedText::from(format!("{head}|{}", chunks.join(";"))));
        }
        let changed = v != self.encoded;
        self.encoded = v;
        changed
    }

    /// Reads saved tiles into their grids and marks their coarse cells owned.
    pub fn decode(
        &mut self,
        texts: &[SharedText],
        coarse: &mut Grid,
        cc: &[Consts],
        dt: f32,
        seam: Seam,
    ) -> std::result::Result<(), String> {
        for text in texts {
            let (head, body) = text.split_once('|').ok_or("a tile string has no `|`")?;
            let bad = || format!("tile `{head}` is not three numbers, or those and its rest");
            let nums: Vec<i64> = head
                .split(',')
                .map(|n| n.parse::<i64>().map_err(|_| bad()))
                .collect::<std::result::Result<_, _>>()?;
            let (at, rest) = nums.split_at_checked(3).ok_or_else(bad)?;
            let small = |n: i64| u32::try_from(n).map_err(|_| bad());
            let (tx, tz, idle) = (small(at[0])?, small(at[1])?, small(at[2])?);
            // How it stood (decision 0965); without `FluidSettle`, or saved without, it steps.
            let (mut busy, mut calm, mut owed, mut push) = (true, 0, 0, Vec::new());
            match rest {
                [] => {}
                [b, c, o, p @ ..] if p.is_empty() || p.len() == 2 * self.k * self.k => {
                    if self.calm.is_some() {
                        (busy, calm) = (*b != 0, small(*c)?.min(CALM_STEPS));
                        owed = u64::try_from(*o).map_err(|_| bad())?;
                        push = p.as_chunks::<2>().0.to_vec();
                    }
                }
                _ => return Err(bad()),
            }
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
                    busy,
                    touched: true,
                    calm,
                    owed,
                    push,
                    pending: None,
                },
            );
            self.own(key, coarse, true, false);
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

/// The wind's push in a tile, one per coarse cell (equal over it, but zero where dry); empty
/// without any.
fn coarse_push(g: &Grid, ratio: usize) -> Vec<[i64; 2]> {
    if g.wind.iter().all(|p| *p == [0; 2]) {
        return Vec::new();
    }
    let k = (g.nx - 2) / ratio;
    let mut v = vec![[0; 2]; k * k];
    for z in 0..k * ratio {
        for x in 0..k * ratio {
            let p = g.wind[(z + 1) * g.nx + x + 1];
            if p != [0; 2] {
                v[(z / ratio) * k + x / ratio] = p;
            }
        }
    }
    v
}

/// The cell beyond a tile's border cell (see [`Fine::beyond`]).
#[derive(Clone, Copy)]
struct Beyond {
    /// Tile grid cell (halo ring counted).
    cell: usize,
    /// From [`Fine::side_map`]: the step in tile grid cells from one halo cell's neighbour
    /// to the next one's.
    stride: isize,
    /// Its side that looks back into the asking tile.
    back: usize,
    /// `turn[e]`: the asking tile's direction for direction `e` there (across a face edge).
    turn: Option<[usize; 4]>,
}

impl Beyond {
    /// The neighbour cell of halo cell `n` along the side.
    fn cell(&self, n: usize) -> usize {
        self.cell.wrapping_add_signed(self.stride * n as isize)
    }
}

/// Halo cell `n` on side `d` of a tile of `t` interior cells a side, and the interior cell
/// next to it: `(halo i, halo j, i, j)`, `usize::MAX` standing for -1.
fn halo_cell(t: usize, n: usize, d: usize) -> (usize, usize, usize, usize) {
    match d {
        0 => (t, n, t - 1, n),
        1 => (usize::MAX, n, 0, n),
        2 => (n, t, n, t - 1),
        _ => (n, usize::MAX, n, 0),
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
