//! The column grid and its step (decision 0719): integer virtual pipes per layer.
//!
//! Layout, in C terms: one struct owns flat heap arrays indexed by cell (`z * nx + x`):
//! `ground[cells]` in micrometres and `slots[cells * layers]`, `out[cells * layers]` per
//! layer slot. A slot is a `(kind, volume)` pair; `out` is the flow it sends through each of
//! its four faces per step, in 1/16777216 cm3 (the flow is momentum that carries to the next
//! step). Only whole cubic centimetres move: `carry` keeps the part of one that a face still
//! owes, so a slow flow moves its exact share over several steps. Slots of a cell are kept densest first.
//!
//! A step has two passes that each read only the state before the step, so they run on
//! `Jobs` by bands of 32 cell rows (cut at chunk edges along X when there are few bands)
//! in any order and give the same bytes on any thread
//! count:
//! - A: each slot's outflow per face grows with the head difference, is damped by the type's
//!   viscosity and cut so the slot never sends more than it holds;
//! - B: each cell takes off what it sends and adds what its neighbours send it.
//!
//! What a face moves leaves one cell and enters another in the same integer, so the total
//! never changes except through open edges (counted by the caller) and explicit edits.
//!
//! Dissolved amounts (package PHY-8): a slot of a carrier type holds up to two dissolved
//! volumes (`dis`, places fixed per carrier by the types file). They add no depth and leave
//! with the carrier's flow in proportion. Only whole cubic centimetres move, so `drem` keeps
//! the part of one a slot still owes (1/2^32 cm3), as `carry` does for the carrier: a weak
//! flow or a faint trace still moves its share over several steps instead of sticking. When a
//! slot sends everything its dissolved amounts go with it. Sender and receiver work out the
//! same shares from the state before the step, so dissolved volume is kept exactly too. A
//! dissolving type that shares a cell with its carrier joins it.
//!
//! Sleep: chunks of 32 x 32 cells whose outflows are all zero and whose cells and neighbours
//! did not change are skipped. Stepping them would give the same result (see `rest` below),
//! so sleep never changes a hash; `always_awake` lets tests prove it.

// A face number `d` indexes several parallel tables at once (`DIRS`, `BACK`, a slot's four
// flows and carries), as a C loop would; iterators over one of them would hide the others.
#![allow(clippy::needless_range_loop)]

use crate::types::{Consts, MAX_SOLUTES};
use engine_jobs::Jobs;

/// Chunk side in cells.
pub const CHUNK: usize = 32;
/// Most layer slots per cell.
pub const MAX_LAYERS: usize = 4;
/// `kind` of an unused slot.
pub const EMPTY: u8 = u8::MAX;
/// Fraction bits of `out`.
pub const OUT_SHIFT: u32 = 24;
/// Head differences up to this many micrometres count as level at least: flow there only
/// fades, so still water comes to rest and its chunks sleep. A grid widens it to two depth
/// steps of one cubic centimetre (`Grid::still_um`): two cells a single cubic centimetre
/// apart could otherwise trade it back and forth for ever.
pub const STILL_UM: i64 = 4;
/// Gravity, m/s2.
const G: f64 = 9.81;
/// Ground of a wall cell, micrometres (1,000 km: above any head, small enough to add to).
pub const WALL_UM: i64 = 1_000_000_000_000;

/// Ground heights kept per cell for its volume-to-level table (PHY-10, decision 0482).
pub const HYPS: usize = 8;
/// No table for this cell (`Grid::hyp_of`).
pub const NO_HYPS: u32 = u32::MAX;

/// Face directions: +x, -x, +z, -z.
pub const DIRS: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
/// The face of the neighbour that looks back.
pub const BACK: [usize; 4] = [1, 0, 3, 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub kind: u8,
    /// Cubic centimetres.
    pub vol: u64,
}

impl Slot {
    pub const NONE: Slot = Slot { kind: EMPTY, vol: 0 };
}

/// One field's simulation state.
#[derive(Clone, Debug)]
pub struct Grid {
    pub nx: usize,
    pub nz: usize,
    pub layers: usize,
    pub cell_mm: u32,
    /// Fluid leaves through the field's edges (counted as removed by the caller).
    pub open: bool,
    pub ground: Vec<i64>,
    pub slots: Vec<Slot>,
    pub out: Vec<[u64; 4]>,
    /// Per slot and face, the part of a cubic centimetre that `out` still owes (1/16777216
    /// cm3): a face moves `(out + carry) >> OUT_SHIFT` whole cm3 and keeps the rest, so a
    /// flow below one cm3 a step still moves its share over several steps instead of nothing.
    pub carry: Vec<[u32; 4]>,
    /// Per slot, cubic centimetres dissolved in it, by the carrier's places
    /// (`Consts::solutes`).
    pub dis: Vec<[u64; MAX_SOLUTES]>,
    /// Per slot and place, the part of a dissolved cubic centimetre the slot still owes its
    /// flow (1/2^32 cm3); 0 where nothing is dissolved.
    pub drem: Vec<[u32; MAX_SOLUTES]>,
    /// Per cell, micrometres that bodies floating or sunk in it add to its head: the fluid
    /// they push aside (PHY-11, decision 0483). Worked out again every tick from the bodies'
    /// poses and the level around them, which includes last tick's; so it is saved with the
    /// cells (decision 0777). Zero without bodies.
    pub disp: Vec<i64>,
    /// Per cell, the wind's push on a water surface (PHY-14, decision 0372): wind stress over
    /// water's density and g, times the cell side, in square micrometres along X and Z. A
    /// surface `h` deep leans by `push / h` across the cell, as a slope would. Empty: still
    /// air (nothing is computed). Set before each step from the wind; not state.
    pub wind: Vec<[i64; 2]>,
    /// Cells whose `disp` is not zero, sorted.
    disp_cells: Vec<usize>,
    /// Per chunk: step it next time.
    pub awake: Vec<bool>,
    /// Per chunk: changed since it was last encoded.
    pub dirty: Vec<bool>,
    /// Per chunk: changed since its surface was last drawn (WLD-10, decision 0439). Set with
    /// `dirty`, cleared by the drawing, so saves and drawing do not clear each other's marks.
    pub redraw: Vec<bool>,
    /// Per chunk: something in it may have changed since the calm bodies (WLD-23) were last
    /// brought up to date: a step changed an outflow or a cell in it (a step over water at
    /// rest changes nothing and marks nothing), or a cell in it was woken, walled, copied or
    /// given new ground. Cleared by the calm trade that rebuilds those chunks.
    pub touched: Vec<bool>,
    /// Whether steps keep `touched` up to date: set by the first calm search. Comparing every
    /// cell's flows costs 4 % of a step, and only a field with counted air water reads the
    /// marks (decision 0963); a fine tile's never are.
    pub track: bool,
    /// Per cell, the index of its volume-to-level table in `hyps`, or [`NO_HYPS`]: a cell
    /// whose ground is uneven inside (a pond smaller than the cell) fills from its lowest
    /// part (PHY-10, decision 0482). Empty: no cell has one.
    pub hyp_of: Vec<u32>,
    /// Tables: `HYPS` ground heights inside the cell (micrometres, lowest first), each for
    /// an equal share of its area. `ground[cell]` is the lowest of them.
    pub hyps: Vec<[i64; HYPS]>,
    /// Tests only: step every chunk.
    pub always_awake: bool,
    /// A fine tile (PHY-9, decision 0481): the outer ring of cells is a halo holding copies
    /// of the neighbours' cells (or walls), read by the step but never stepped itself.
    pub halo: bool,
    /// Per cell (or empty: none): owned by a fine tile. Faces between two owned cells do not
    /// flow here; the tile moves that fluid at its own resolution.
    pub owned: Vec<bool>,
    /// Per cell under a fine tile: only films lie there, so it sends nothing over the seam
    /// (decision 0965). Empty without `FluidSettle`; worked out from the tile, not saved.
    pub held: Vec<bool>,
    /// Micrometres of depth per cm3, as a 32-bit fraction (cell area dependent).
    um_q32: u64,
    /// Flow gained per step per (micrometre of depth x micrometre of head difference), in
    /// 1/16777216 cm3 with a 40-bit fraction.
    k_q40: i64,
    /// Head differences up to this count as level (see [`STILL_UM`]).
    pub still_um: i64,
    /// Head differences up to this count as level on a face of a cell that a fine tile owns
    /// (0 without tiles): the fine tile's own [`Grid::still_um`]. A fine cell holds whole
    /// cubic centimetres, a far coarser step in level than a coarse cell's, so fine water
    /// at rest over uneven ground stands a few hundredths of a millimetre off level; the
    /// coarse grid saw that as a slope across the seam and kept a current going round it.
    pub seam_still_um: i64,
    /// What counts as settled under `FluidSettle` (nothing without it).
    pub settle: Settle,
    /// Deepest face, micrometres, the pull counts (see [`deep_um`]).
    pub deep_um: i64,
    /// Under `FluidWindRest`: on a face the wind leans, a trickle (under one cubic
    /// centimetre a step) whose pull adds less than this a step fades instead of building
    /// up (1/16777216 cm3; 0 without it). Water tilted by the wind settles with its head
    /// differences a hair over the level band, where a pull that took hundreds of steps to
    /// move one cubic centimetre kept it creeping downwind and awake for good. Set before
    /// each step; not state.
    pub wind_min_pull: i64,
    /// A round world's faces (PHY-15, decision 0607): `None` on a flat field.
    pub round: Option<Box<RoundJoin>>,
    /// The band of a step in bands (decision 0863): cells `[first, end)`, whole chunk rows.
    /// Only its cells send this step; every cell takes what a band cell sends it, so each
    /// face's flow moves once, from one side. `None`: every cell steps. Set before each step
    /// by the caller; not state.
    pub band: Option<[usize; 2]>,
}

/// How a field on a round world joins its faces (package PHY-15, decision 0607). The grid is
/// the face strip (six faces of `n` by `n` cells side by side along X); a step off a face's
/// side goes through the core edge table to the cell beyond and arrives there through the
/// face that looks back, which is not the opposite one where the quarter turn between two
/// faces is not zero. Owned by the grid (one heap block for the chunk links).
#[derive(Clone, Debug)]
pub struct RoundJoin {
    pub table: engine_core::round::EdgeTable,
    pub n: usize,
    /// Per chunk, the chunks across a face edge from its cells (empty inside faces), sorted:
    /// waking spreads through them as through strip neighbours.
    links: Vec<Vec<usize>>,
    /// Per strip column, whether it is a face's first or last column: a cell off those
    /// columns and off the first and last rows steps inside its face, as on a flat grid.
    edge_col: Vec<bool>,
}

impl RoundJoin {
    /// The join of a strip grid of `nx` (six times `nz`) by `nz` cells.
    pub fn new(nx: usize, nz: usize) -> RoundJoin {
        let n = nz.max(1);
        let table = engine_core::round::EdgeTable::new(n as i64);
        let ncx = nx.div_ceil(CHUNK);
        let mut links = vec![Vec::new(); ncx * nz.div_ceil(CHUNK)];
        let join = RoundJoin {
            table,
            n,
            links: Vec::new(),
            edge_col: (0..nx).map(|x| x % n == 0 || x % n + 1 == n).collect(),
        };
        for z in 0..nz {
            for x in 0..nx.min(6 * n) {
                let i = x % n;
                if i != 0 && i + 1 != n && z != 0 && z + 1 != n {
                    continue;
                }
                let from = (z / CHUNK) * ncx + x / CHUNK;
                for d in 0..4 {
                    let (to, _) = join.step(x, z, d, nx);
                    let c = ((to / nx) / CHUNK) * ncx + (to % nx) / CHUNK;
                    if c != from && !links[from].contains(&c) {
                        links[from].push(c);
                    }
                }
            }
        }
        for l in &mut links {
            l.sort_unstable();
        }
        RoundJoin { links, ..join }
    }

    /// The cell a step from strip cell `(x, z)` in direction `d` reaches, and the direction
    /// there that looks back.
    #[inline]
    pub fn step(&self, x: usize, z: usize, d: usize, nx: usize) -> (usize, usize) {
        let n = self.n;
        let (f, i) = (x / n, x % n);
        let (g, a, b, back) = self.table.step(f, i as i64, z as i64, d);
        (b as usize * nx + g * n + a as usize, back)
    }
}

/// Four per-direction values put in this grid's directions: `turn[e]` is where direction
/// `e` of the source lands.
#[inline]
pub fn turned<T: Copy + Default>(v: [T; 4], turn: [usize; 4]) -> [T; 4] {
    let mut o = [T::default(); 4];
    for e in 0..4 {
        o[turn[e]] = v[e];
    }
    o
}

/// A field with fewer bands of chunk rows than this has its bands cut along X too, into
/// about [`SPLIT_PIECES`] pieces (see [`Grid::pieces`]); a field with more is cut by bands
/// only, as before.
const MIN_BANDS: usize = 8;
const SPLIT_PIECES: usize = 16;

/// A part of a step one job runs: band `bz` of chunk rows, chunk columns `cx0..cx1`.
pub(crate) struct Piece {
    bz: usize,
    cx0: usize,
    cx1: usize,
}

/// Marks the chunks of `set` touched.
fn mark(touched: &mut [bool], set: &[bool]) {
    for (t, s) in touched.iter_mut().zip(set) {
        *t |= *s;
    }
}

/// Puts a piece's copy (see [`Grid::gather`]) back into the grid's array, row after row.
fn scatter<T: Copy>(dst: &mut [T], src: &[T], p: &Piece, nx: usize, nz: usize, layers: usize) {
    let (z0, z1) = (p.bz * CHUNK, ((p.bz + 1) * CHUNK).min(nz));
    let (x0, x1) = (p.cx0 * CHUNK, (p.cx1 * CHUNK).min(nx));
    let row = (x1 - x0) * layers;
    for (k, z) in (z0..z1).enumerate() {
        let at = (z * nx + x0) * layers;
        dst[at..at + row].copy_from_slice(&src[k * row..(k + 1) * row]);
    }
}

/// A step between its halves (see [`Grid::step_a`]).
pub struct Pending {
    awake: Vec<bool>,
    /// The chunks pass B goes through (in bands, only those in the band's rows).
    set_b: Vec<bool>,
    report: StepReport,
    /// Some flow goes to a cell with no slot of its type yet.
    pub new_kind: bool,
}

/// A cell outside a band after taking what the band sent it (decision 0863): its index, then
/// its slots, flows, carries, dissolved volumes and owed parts, and whether it stays awake.
type Taker = (
    usize,
    Vec<Slot>,
    Vec<[u64; 4]>,
    Vec<[u32; 4]>,
    Vec<[u64; MAX_SOLUTES]>,
    Vec<[u32; MAX_SOLUTES]>,
    bool,
);

/// What a step did, for the ledger and for budgets.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct StepReport {
    /// Cubic centimetres that left through open edges, by type id.
    pub left: Vec<(u8, u64)>,
    /// Chunks stepped.
    pub chunks: usize,
}

/// Air density, kg/m3, and the drag of wind on a water surface (a textbook constant;
/// measured values run from about 1.0e-3 in light wind to 2.5e-3 in a gale).
const AIR_RHO: f64 = 1.225;
const WATER_DRAG: f64 = 1.3e-3;

/// The wind's push on a water surface for [`Grid::wind`] (PHY-14, decision 0372): stress
/// (air density x drag x |U| U, N/m2) over water's density and g, times the cell side, in
/// square micrometres. `w` is the wind in m/s along X and Z.
/// Held under 2^36 (a 1 km cell in a 150 m/s wind), so [`Grid::outflow`]'s product fits.
pub fn water_push(w: [f32; 2], cell_mm: u32) -> [i64; 2] {
    let k = AIR_RHO * WATER_DRAG * (f64::from(cell_mm) / 1000.0) / (1000.0 * 9.81) * 1e12;
    let speed = f64::from(w[0].hypot(w[1]));
    let max = (1i64 << 36) as f64;
    let p = |v: f32| libm::round((k * speed * f64::from(v)).clamp(-max, max)) as i64;
    [p(w[0]), p(w[1])]
}

/// [`Grid::wind_min_pull`] under `FluidWindRest`: 1/64 cm3 a step, so a trickle that would
/// take more than 64 steps to move one cubic centimetre stops.
pub const WIND_MIN_PULL: i64 = 1 << (OUT_SHIFT - 6);

impl Grid {
    /// A dry grid. `dt` is the step length in seconds (ticks per step times the tick).
    pub fn new(nx: usize, nz: usize, layers: usize, cell_mm: u32, dt: f32, open: bool) -> Self {
        let cells = nx * nz;
        let layers = layers.clamp(1, MAX_LAYERS);
        let area = u128::from(cell_mm) * u128::from(cell_mm);
        let um_q32 = ((1_000_000u128 << 32) / area.max(1)) as u64;
        // Shallow water through a face of width l: the flow Q gains g * h * dh per second
        // (pipe area l * h over pipe length l), so a step's volume V = Q * dt gains
        // dt^2 * g * h * dh, whatever the cell size; waves run at sqrt(g h). With h and dh in
        // micrometres that is dt^2 * g * 1e-6 cm3 per um^2, kept in 1/16777216 cm3, 40-bit fraction.
        let k = f64::from(dt) * f64::from(dt) * G * 1e-6 * (1u64 << OUT_SHIFT) as f64 * (1u64 << 40) as f64;
        let chunks = nx.div_ceil(CHUNK) * nz.div_ceil(CHUNK);
        Grid {
            nx,
            nz,
            layers,
            cell_mm,
            open,
            ground: vec![0; cells],
            slots: vec![Slot::NONE; cells * layers],
            out: vec![[0; 4]; cells * layers],
            carry: vec![[0; 4]; cells * layers],
            dis: vec![[0; MAX_SOLUTES]; cells * layers],
            drem: vec![[0; MAX_SOLUTES]; cells * layers],
            disp: vec![0; cells],
            disp_cells: Vec::new(),
            awake: vec![false; chunks],
            dirty: vec![false; chunks],
            redraw: vec![true; chunks],
            touched: vec![true; chunks],
            track: false,
            hyp_of: Vec::new(),
            hyps: Vec::new(),
            wind: Vec::new(),
            always_awake: false,
            halo: false,
            owned: Vec::new(),
            held: Vec::new(),
            um_q32,
            k_q40: (libm::round(k) as i64).max(1),
            still_um: still_um(cell_mm),
            seam_still_um: 0,
            settle: Settle::default(),
            deep_um: deep_um(cell_mm, dt),
            wind_min_pull: 0,
            round: None,
            band: None,
        }
    }

    /// Whether `cell` sends this step (see [`Grid::band`]). A band is whole rows of the
    /// strip, so one comparison of the index, no division.
    #[inline]
    pub fn sends(&self, cell: usize) -> bool {
        self.band.is_none_or(|[a, b]| (a..b).contains(&cell))
    }

    /// Cells `[first, end)` of band `k` of `n`: the chunk rows cut into `n` runs as even as
    /// whole rows allow (a run is empty when there are fewer chunk rows than bands).
    pub fn band_cells(&self, n: usize, k: usize) -> [usize; 2] {
        let ncz = self.nz.div_ceil(CHUNK);
        let n = n.max(1);
        let row = |b: usize| ((b * ncz / n) * CHUNK).min(self.nz) * self.nx;
        [row(k), row(k + 1)]
    }

    pub fn cells(&self) -> usize {
        self.nx * self.nz
    }

    pub fn chunks_x(&self) -> usize {
        self.nx.div_ceil(CHUNK)
    }

    pub fn chunk_of(&self, cell: usize) -> usize {
        let (x, z) = (cell % self.nx, cell / self.nx);
        (z / CHUNK) * self.chunks_x() + x / CHUNK
    }

    /// Depth in micrometres of `vol` cm3 in one cell.
    pub fn depth_um(&self, vol: u64) -> i64 {
        ((u128::from(vol) * u128::from(self.um_q32)) >> 32) as i64
    }

    /// Cubic centimetres that fill one cell `um` micrometres deep.
    pub fn vol_of_um(&self, um: i64) -> u64 {
        let area = u128::from(self.cell_mm) * u128::from(self.cell_mm);
        // um * area_mm2 / 1e6 = cm3 (1 mm2 x 1 um = 1e-3 mm3... 1e-6 cm3 per um.mm2).
        ((um.max(0) as u128 * area) / 1_000_000) as u64
    }

    pub fn cell_slots(&self, cell: usize) -> &[Slot] {
        &self.slots[cell * self.layers..(cell + 1) * self.layers]
    }

    /// Volume of a type in a cell.
    pub fn vol_in(&self, cell: usize, kind: u8) -> u64 {
        self.cell_slots(cell)
            .iter()
            .find(|s| s.kind == kind)
            .map_or(0, |s| s.vol)
    }

    /// Volume of a type in a cell, its own layer and what is dissolved in carriers.
    pub fn amount(&self, cell: usize, kind: u8, consts: &[Consts]) -> u64 {
        let base = cell * self.layers;
        let mut v = 0;
        for (i, s) in self.cell_slots(cell).iter().enumerate() {
            if s.kind == kind {
                v += s.vol;
            } else if s.kind != EMPTY
                && let Some(p) = consts[s.kind as usize].place(kind)
            {
                v += self.dis[base + i][p];
            }
        }
        v
    }

    /// Whether a type is in a cell, in its own layer or dissolved.
    pub fn holds(&self, cell: usize, kind: u8, consts: &[Consts]) -> bool {
        self.amount(cell, kind, consts) > 0
    }

    /// The arrays of one cell, borrowed together.
    fn cell_mut(&mut self, cell: usize) -> CellMut<'_> {
        let r = cell * self.layers..(cell + 1) * self.layers;
        CellMut {
            cs: &mut self.slots[r.clone()],
            os: &mut self.out[r.clone()],
            rs: &mut self.carry[r.clone()],
            ds: &mut self.dis[r.clone()],
            qs: &mut self.drem[r],
        }
    }

    /// Ground plus every layer, micrometres (for a cell with a table, the level its volume
    /// fills to).
    pub fn surface_um(&self, cell: usize) -> i64 {
        let total: u64 = self
            .cell_slots(cell)
            .iter()
            .filter(|s| s.kind != EMPTY)
            .map(|s| s.vol)
            .sum();
        if let Some(t) = self.table(cell) {
            return level_in(t, self.depth_um(total)) + self.disp[cell];
        }
        self.ground[cell]
            + self.disp[cell]
            + self
                .cell_slots(cell)
                .iter()
                .filter(|s| s.kind != EMPTY)
                .map(|s| self.depth_um(s.vol))
                .sum::<i64>()
    }

    /// Volume (cm3) that would raise the surface of `cell` to `target` micrometres, 0 when
    /// it is there already (with a table, the lowest parts fill first).
    pub fn vol_to_reach(&self, cell: usize, target: i64) -> u64 {
        let Some(t) = self.table(cell) else {
            return self.vol_of_um((target - self.surface_um(cell)).max(0));
        };
        let total: u64 = self
            .cell_slots(cell)
            .iter()
            .filter(|s| s.kind != EMPTY)
            .map(|s| s.vol)
            .sum();
        let need = depth_in(t, target - self.disp[cell]) - self.depth_um(total);
        self.vol_of_um(need.max(0))
    }

    /// The volume-to-level table of `cell`, when it has one and is not under a fine tile
    /// (a shadow's ground is the tile's mean level, set each sync).
    #[inline]
    pub fn table(&self, cell: usize) -> Option<&[i64; HYPS]> {
        let i = *self.hyp_of.get(cell)?;
        if i == NO_HYPS || (!self.owned.is_empty() && self.owned[cell]) {
            return None;
        }
        self.hyps.get(i as usize)
    }

    /// Sets the ground of `cell` from `HYPS` or more samples inside it (any order): a table
    /// when they differ by more than `flat_um`, else their mean as flat ground.
    pub fn set_ground_samples(&mut self, cell: usize, samples: &mut [i64], flat_um: i64) {
        let ch = self.chunk_of(cell);
        self.touched[ch] = true;
        samples.sort_unstable();
        let (lo, hi) = (samples[0], samples[samples.len() - 1]);
        if samples.len() < HYPS || hi - lo <= flat_um {
            let n = samples.len().max(1) as i64;
            self.ground[cell] = samples.iter().sum::<i64>() / n;
            if let Some(i) = self.hyp_of.get_mut(cell) {
                *i = NO_HYPS;
            }
            return;
        }
        // Quantiles at the middle of each of HYPS equal shares.
        let n = samples.len();
        let t: [i64; HYPS] = std::array::from_fn(|k| samples[(2 * k + 1) * n / (2 * HYPS)]);
        if self.hyp_of.is_empty() {
            self.hyp_of = vec![NO_HYPS; self.cells()];
        }
        match self.hyp_of[cell] {
            NO_HYPS => {
                self.hyp_of[cell] = self.hyps.len() as u32;
                self.hyps.push(t);
            }
            i => self.hyps[i as usize] = t,
        }
        self.ground[cell] = t[0];
    }

    /// Puts back what bodies pushed aside in one cell when the state was saved.
    pub fn load_disp(&mut self, cell: usize, um: i64) {
        self.disp[cell] = um;
        self.disp_cells.push(cell);
    }

    /// Sets what bodies push aside: `cells` sorted by cell, each `(cell, micrometres)`;
    /// every other cell goes back to zero. A cell whose value changes wakes its chunk.
    pub fn set_disp(&mut self, cells: &[(usize, i64)]) {
        // By index, not by taking the list: its buffer is reused tick after tick.
        for i in 0..self.disp_cells.len() {
            let c = self.disp_cells[i];
            if self.disp[c] != 0 && cells.binary_search_by_key(&c, |e| e.0).is_err() {
                self.disp[c] = 0;
                self.wake_cell(c);
            }
        }
        self.disp_cells.clear();
        for &(c, um) in cells {
            if self.disp[c] != um {
                self.disp[c] = um;
                self.wake_cell(c);
            }
            if um != 0 {
                self.disp_cells.push(c);
            }
        }
    }

    /// The four cells beside `cell` (fewer at a flat grid's edge), across face edges on a
    /// round world.
    pub fn cells_beside(&self, cell: usize) -> [Option<usize>; 4] {
        let (x, z) = (cell % self.nx, cell / self.nx);
        self.neighbours(cell, x, z).map(|n| n.map(|(c, _)| c))
    }

    /// Whether the cell at column `x`, row `z` has the plain neighbours `cell ± 1` and
    /// `cell ± nx` (those inside the grid): false only for a round world's edge cells.
    pub fn plain_at(&self, x: usize, z: usize) -> bool {
        match &self.round {
            Some(r) => !(r.edge_col[x] || z == 0 || z + 1 == self.nz),
            None => true,
        }
    }

    pub fn wake_cell(&mut self, cell: usize) {
        let c = self.chunk_of(cell);
        self.touched[c] = true;
        self.awake[c] = true;
        self.dirty[c] = true;
        self.redraw[c] = true;
    }

    /// Steps the chunk of `cell` next time without marking it changed (the wind on its
    /// water): a step that moves anything marks it then.
    pub fn stir_cell(&mut self, cell: usize) {
        let c = self.chunk_of(cell);
        self.awake[c] = true;
    }

    /// Steps next time every sleeping chunk that holds fluid, without marking it changed (the
    /// wind on its water): a chunk stops looking at its first wet cell.
    pub fn stir_wet(&mut self) {
        self.stir_wet_rows(0, self.nz);
    }

    /// [`Self::stir_wet`] over the chunks of cell rows `z0..z1` (whole chunk rows).
    pub fn stir_wet_rows(&mut self, z0: usize, z1: usize) {
        let ncx = self.chunks_x();
        let chunks = (z0 / CHUNK) * ncx..z1.div_ceil(CHUNK).min(self.nz.div_ceil(CHUNK)) * ncx;
        for ch in chunks {
            if self.awake[ch] {
                continue;
            }
            let (x0, z0) = ((ch % ncx) * CHUNK, (ch / ncx) * CHUNK);
            let wet = (z0..(z0 + CHUNK).min(self.nz)).any(|z| {
                (x0..(x0 + CHUNK).min(self.nx)).any(|x| {
                    self.cell_slots(z * self.nx + x)
                        .iter()
                        .any(|s| s.kind != EMPTY && s.vol > 0)
                })
            });
            self.awake[ch] = wet;
        }
    }

    /// Steps next time every sleeping chunk of cell rows `z0..z1` that holds fluid where the
    /// wind's push differs from `last` (the push those rows last stepped under, row by row
    /// from `z0`), without marking it changed. Water at rest under an unchanged push stays
    /// asleep.
    pub fn stir_changed_rows(&mut self, last: &[[i64; 2]], z0: usize, z1: usize) {
        let ncx = self.chunks_x();
        let (z1, base) = (z1.min(self.nz), z0 * self.nx);
        let chunks = (z0 / CHUNK) * ncx..z1.div_ceil(CHUNK) * ncx;
        for ch in chunks {
            if self.awake[ch] {
                continue;
            }
            let (x0, cz) = ((ch % ncx) * CHUNK, (ch / ncx) * CHUNK);
            let x1 = (x0 + CHUNK).min(self.nx);
            let stir = (cz.max(z0)..(cz + CHUNK).min(z1)).any(|z| {
                let row = z * self.nx;
                (row + x0..row + x1).any(|c| {
                    self.wind[c] != last[c - base]
                        && self.cell_slots(c).iter().any(|s| s.kind != EMPTY && s.vol > 0)
                })
            });
            self.awake[ch] = stir;
        }
    }

    /// The wind's lean (micrometres across the cell, along X and Z) on the water of `cell`
    /// under push `push`, as [`Grid::outflow`] works it out; `None` when the cell is not
    /// plain water the tilt may move: one layer of a type the wind takes, deep enough to flow,
    /// nothing dissolved, no fine tile over it, no volume-to-level table.
    fn tilt_lean(&self, cell: usize, push: [i64; 2], consts: &[Consts]) -> Option<[i64; 2]> {
        let slots = self.cell_slots(cell);
        let s = slots[0];
        if s.kind == EMPTY || s.vol == 0 || slots[1..].iter().any(|o| o.kind != EMPTY) {
            return None;
        }
        if self.owned.get(cell).copied().unwrap_or(false)
            || self.hyp_of.get(cell).is_some_and(|&h| h != NO_HYPS)
            || self.dis[cell * self.layers].iter().any(|&d| d != 0)
        {
            return None;
        }
        let c = consts[s.kind as usize];
        let depth = self.depth_um(s.vol);
        if c.wind_k == 0 || depth <= c.rest_um {
            return None;
        }
        let d = depth.max(10_000);
        let w = |v: i64| (((v * c.wind_k) >> 16) / d).clamp(-depth / 4, depth / 4);
        Some([w(push[0]), w(push[1])])
    }

    /// Moves the water straight to the tilt of a changed wind (decision 0878): `old` is the
    /// push the water last stood under (one per cell, like [`Grid::wind`]), `self.wind` the
    /// new one. Each connected body of plain water ([`Grid::tilt_lean`]) gets the plane
    /// whose slope is the body's mean change of lean, about the body's middle, so its
    /// surface leans as far as the new wind holds it and no slosh across the body starts.
    /// Whatever already moves on it (waves, a pour, a thrown thing's splash) is kept: the
    /// plane is added to the water there. Volumes stay exact: what rounding and dry cells
    /// leave over is taken from or given to the body's cells in cell order. Changed cells'
    /// chunks wake. Returns the cells changed.
    pub fn settle_tilt(&mut self, old: &[[i64; 2]], consts: &[Consts]) -> usize {
        let n = self.cells();
        if old.len() != n || self.wind.len() != n {
            return 0;
        }
        // Bodies: 4-connected plain water, labelled in cell order so every machine agrees.
        const NONE: u32 = u32::MAX;
        let mut label = vec![NONE; n];
        let mut dl: Vec<[i64; 2]> = vec![[0; 2]; n];
        for c in 0..n {
            if let (Some(a), Some(b)) = (
                self.tilt_lean(c, self.wind[c], consts),
                self.tilt_lean(c, old[c], consts),
            ) {
                dl[c] = [a[0] - b[0], a[1] - b[1]];
                label[c] = NONE - 1;
            }
        }
        // Per body: cells, the sums of their columns and rows, and of the change of lean.
        struct Body {
            n: i128,
            si: i128,
            sj: i128,
            sdx: i128,
            sdz: i128,
        }
        let mut bodies: Vec<Body> = Vec::new();
        let mut stack = Vec::new();
        // Each body's cells in the order found, one after another; body `b` is
        // `members[starts[b]..starts[b + 1]]`.
        let (mut members, mut starts) = (Vec::new(), vec![0usize]);
        for start in 0..n {
            if label[start] != NONE - 1 {
                continue;
            }
            let id = bodies.len() as u32;
            let mut b = Body {
                n: 0,
                si: 0,
                sj: 0,
                sdx: 0,
                sdz: 0,
            };
            label[start] = id;
            stack.push(start);
            while let Some(c) = stack.pop() {
                let (i, j) = (c % self.nx, c / self.nx);
                members.push(c);
                b.n += 1;
                b.si += i as i128;
                b.sj += j as i128;
                b.sdx += i128::from(dl[c][0]);
                b.sdz += i128::from(dl[c][1]);
                let mut visit = |m: usize| {
                    if label[m] == NONE - 1 {
                        label[m] = id;
                        stack.push(m);
                    }
                };
                if i + 1 < self.nx {
                    visit(c + 1);
                }
                if i > 0 {
                    visit(c - 1);
                }
                if j + 1 < self.nz {
                    visit(c + self.nx);
                }
                if j > 0 {
                    visit(c - self.nx);
                }
            }
            bodies.push(b);
            starts.push(members.len());
        }
        if bodies.iter().all(|b| b.sdx == 0 && b.sdz == 0) {
            return 0;
        }
        // The plane: a cell `i - mean` columns downwind of the middle stands `slope * (i -
        // mean)` higher, slope = sdx / n; in whole micrometres, as cubic centimetres of the
        // cell. `left` is what each body still owes (positive: water added too much).
        let area = i128::from(self.cell_mm) * i128::from(self.cell_mm);
        let mut left = vec![0i128; bodies.len()];
        let mut changed = 0usize;
        for c in 0..n {
            let id = label[c];
            if id >= NONE - 1 {
                continue;
            }
            let b = &bodies[id as usize];
            if b.sdx == 0 && b.sdz == 0 {
                continue;
            }
            let (i, j) = ((c % self.nx) as i128, (c / self.nx) as i128);
            let um = (b.sdx * (i * b.n - b.si) + b.sdz * (j * b.n - b.sj)).div_euclid(b.n * b.n);
            let dv = (um * area).div_euclid(1_000_000);
            let slot = &mut self.slots[c * self.layers];
            let vol = i128::from(slot.vol);
            let new = (vol + dv).max(0);
            if new != vol {
                slot.vol = new as u64;
                left[id as usize] += new - vol;
                changed += 1;
                let ch = self.chunk_of(c);
                self.touched[ch] = true;
                self.awake[ch] = true;
                self.dirty[ch] = true;
                self.redraw[ch] = true;
            }
        }
        // Give back what the plane's rounding and clamped cells left over, over the body's
        // cells in the order the body was found: evenly, the remainder a cubic centimetre
        // each from the first. Adding always fits; taking may meet empty cells, so it goes
        // round again with the cells still holding water (the water it takes was just put
        // in, so there is enough). A round either pays all it owes or empties a cell, so it
        // ends within as many rounds as the body has cells.
        for (id, owed) in left.iter_mut().enumerate() {
            let cells = &members[starts[id]..starts[id + 1]];
            while *owed != 0 {
                let take = *owed > 0;
                let k = if take {
                    cells
                        .iter()
                        .filter(|&&c| self.slots[c * self.layers].vol > 0)
                        .count() as i128
                } else {
                    cells.len() as i128
                };
                if k == 0 {
                    break;
                }
                let (share, mut extra) = (owed.abs() / k, owed.abs() % k);
                for &c in cells {
                    let slot = &mut self.slots[c * self.layers];
                    if take && slot.vol == 0 {
                        continue;
                    }
                    let mut amt = share + i128::from(extra > 0);
                    extra -= i128::from(extra > 0);
                    if take {
                        amt = amt.min(i128::from(slot.vol));
                        slot.vol -= amt as u64;
                        *owed -= amt;
                    } else {
                        slot.vol += amt as u64;
                        *owed += amt;
                    }
                    if amt != 0 {
                        let ch = self.chunk_of(c);
                        self.touched[ch] = true;
                        self.awake[ch] = true;
                        self.dirty[ch] = true;
                        self.redraw[ch] = true;
                    }
                }
            }
        }
        changed
    }

    /// Wakes and marks every chunk (after its ground changed under it).
    pub fn wake_all(&mut self) {
        self.awake.fill(true);
        self.dirty.fill(true);
        self.redraw.fill(true);
    }

    /// Wakes and marks every chunk that holds fluid (after a load or a ground change).
    pub fn wake_wet(&mut self) {
        for cell in 0..self.cells() {
            if self.cell_slots(cell).iter().any(|s| s.kind != EMPTY) {
                let c = self.chunk_of(cell);
                self.awake[c] = true;
            }
        }
    }

    /// Adds up to `vol` cm3 of `kind` to a cell; returns what fitted (0 when every slot holds
    /// another type).
    pub fn add(&mut self, cell: usize, kind: u8, vol: u64, consts: &[Consts]) -> u64 {
        if vol == 0 {
            return 0;
        }
        let mut c = self.cell_mut(cell);
        // A dissolving type goes straight into a carrier that is there.
        let carrier = consts[kind as usize]
            .carriers
            .iter()
            .filter(|k| **k != EMPTY)
            .find_map(|k| c.cs.iter().position(|s| s.kind == *k));
        let put = if let Some(i) = carrier {
            let p = consts[c.cs[i].kind as usize].place(kind).unwrap_or(0);
            let put = vol.min(u64::MAX - c.ds[i][p]);
            c.ds[i][p] += put;
            put
        } else {
            let at = match c.cs.iter().position(|s| s.kind == kind) {
                Some(i) => i,
                None => match c.cs.iter().position(|s| s.kind == EMPTY) {
                    Some(i) => {
                        c.clear(i);
                        c.cs[i].kind = kind;
                        i
                    }
                    None => return 0,
                },
            };
            let put = vol.min(u64::MAX - c.cs[at].vol);
            c.cs[at].vol += put;
            put
        };
        c.dissolve(consts);
        c.sort(consts);
        self.wake_cell(cell);
        put
    }

    /// Takes up to `vol` cm3 of `kind` from a cell, from its own layer first, then from what
    /// is dissolved in carriers. Taking a carrier takes its dissolved types in proportion
    /// (floor; all of them with the last of it).
    pub fn take(&mut self, cell: usize, kind: u8, vol: u64, consts: &[Consts]) -> Taken {
        let mut c = self.cell_mut(cell);
        let mut t = Taken::default();
        if let Some(i) = c.cs.iter().position(|s| s.kind == kind) {
            let have = c.cs[i].vol;
            let got = vol.min(have);
            let solutes = consts[kind as usize].solutes;
            for (p, &k) in solutes.iter().enumerate() {
                if k == EMPTY || c.ds[i][p] == 0 {
                    continue;
                }
                let d = if got == have {
                    c.ds[i][p]
                } else {
                    (u128::from(c.ds[i][p]) * u128::from(got) / u128::from(have)) as u64
                };
                c.ds[i][p] -= d;
                if c.ds[i][p] == 0 {
                    c.qs[i][p] = 0;
                }
                t.with[p] = (k, d);
            }
            c.cs[i].vol -= got;
            if c.cs[i].vol == 0 {
                c.clear(i);
            }
            t.got = got;
        }
        for i in 0..c.cs.len() {
            if t.got == vol || c.cs[i].kind == EMPTY {
                continue;
            }
            if let Some(p) = consts[c.cs[i].kind as usize].place(kind) {
                let d = (vol - t.got).min(c.ds[i][p]);
                c.ds[i][p] -= d;
                if c.ds[i][p] == 0 {
                    c.qs[i][p] = 0;
                }
                t.got += d;
            }
        }
        c.sort(consts);
        if t.got > 0 || t.with.iter().any(|w| w.1 > 0) {
            self.wake_cell(cell);
        }
        t
    }

    /// Cells where both types of a meeting rule `(a, b, _)` are, in cell order, at most
    /// `max`: `(cell, rule index)`.
    pub fn meets<T>(&self, rules: &[(u8, u8, T)], consts: &[Consts], max: usize) -> Vec<(usize, usize)> {
        let mut v = Vec::new();
        if rules.is_empty() {
            return v;
        }
        for cell in 0..self.cells() {
            // Most cells hold one layer of a type that carries nothing: no meeting there.
            let slots = self.cell_slots(cell);
            let used = slots.iter().filter(|s| s.kind != EMPTY).count();
            if used == 0 || (used == 1 && !consts[slots[0].kind as usize].carries()) {
                continue;
            }
            for (ri, (a, b, _)) in rules.iter().enumerate() {
                if self.holds(cell, *a, consts) && self.holds(cell, *b, consts) {
                    v.push((cell, ri));
                    if v.len() == max {
                        return v;
                    }
                }
            }
        }
        v
    }

    /// One step. `consts` are the field's type constants.
    pub fn step(&mut self, consts: &[Consts], jobs: &Jobs) -> StepReport {
        match self.step_a(consts, jobs) {
            Some(p) => self.step_b(p, consts, jobs),
            None => StepReport::default(),
        }
    }

    /// The first half of a step: new outflows (pass A), types refused where there is no room,
    /// losses at open edges. `None` when nothing is awake. Between the halves a caller may
    /// read or exchange outflows (fine tiles trade them across their halos).
    pub fn step_a(&mut self, consts: &[Consts], jobs: &Jobs) -> Option<Pending> {
        let ncx = self.chunks_x();
        let ncz = self.nz.div_ceil(CHUNK);
        let awake: Vec<bool> = if self.always_awake {
            vec![true; self.awake.len()]
        } else {
            self.awake.clone()
        };
        let (set_a, set_b) = self.step_sets(&awake, ncx, ncz);
        let mut report = StepReport {
            chunks: set_a.iter().filter(|a| **a).count(),
            ..StepReport::default()
        };
        if report.chunks == 0 {
            return None;
        }
        // Pass A: outflows of the cells of chunks in set A, piece by piece, from the old state.
        let me = &*self;
        let extra = !me.owned.is_empty() || me.settle.head_um > 0;
        let pieces = self.pieces_in(&set_a);
        type PartA = (Vec<[u64; 4]>, bool, Vec<bool>);
        let parts_a: Vec<Option<PartA>> = self.run_pieces(jobs, &pieces, |p| {
            if !(p.cx0..p.cx1).any(|cx| set_a[p.bz * ncx + cx]) {
                return None;
            }
            let mut outs = me.gather(&me.out, p);
            let mut new_kind = false;
            // Per chunk of the piece: whether any outflow changed (the calm bodies' marks).
            let mut moved = vec![false; p.cx1 - p.cx0];
            me.each_cell(p, &set_a, |cell, x, z, local| {
                let (local, l) = (local * me.layers, me.layers);
                if !me.track {
                    let outs = &mut outs[local..local + l];
                    new_kind |= if extra {
                        me.outflow::<true>(cell, x, z, consts, outs)
                    } else {
                        me.outflow::<false>(cell, x, z, consts, outs)
                    };
                    return;
                }
                let mut old = [[0u64; 4]; MAX_LAYERS];
                old[..l].copy_from_slice(&outs[local..local + l]);
                new_kind |= me.outflow::<true>(cell, x, z, consts, &mut outs[local..local + l]);
                if outs[local..local + l] != old[..l] {
                    moved[x / CHUNK - p.cx0] = true;
                }
            });
            Some((outs, new_kind, moved))
        });
        let mut new_kind = false;
        for (p, part) in pieces.iter().zip(parts_a) {
            if let Some((outs, nk, moved)) = part {
                scatter(&mut self.out, &outs, p, self.nx, self.nz, self.layers);
                new_kind |= nk;
                for (i, m) in moved.into_iter().enumerate() {
                    if m {
                        self.touched[p.bz * ncx + p.cx0 + i] = true;
                    }
                }
            }
        }
        // A type that would enter a cell with no slot for it: the first free slots go to the
        // lowest type ids, the rest is refused (in cell order, so the result is the same on
        // any thread count). Only at the fronts of a type entering new cells.
        // A tile refuses after trading outflows with its neighbours (`refuse_all`).
        // A type takes one slot of a cell, so a cell holding `h` types has `layers - h` free
        // slots and at most `types - h` types can come in: with no more types than layers
        // nothing is ever refused, and the scan of every cell of set B (most of a step's
        // time on a one-type sea whose shore keeps a chunk awake) is skipped.
        if new_kind && !self.halo && consts.len() > self.layers {
            self.refuse_new_kinds(&set_b);
            mark(&mut self.touched, &set_b);
        }
        // Open edges: what leaves the field.
        if self.open {
            report.left = self.edge_losses(&set_a, consts);
            mark(&mut self.touched, &set_a);
        }
        // In bands pass B goes through set B's chunks in the band's rows only: set A, and
        // the dry chunks beside it in those rows that it sends to. The cells beyond the
        // band's rows that a band cell sends to take what they get on their own in pass B:
        // going through the neighbouring chunks whole cost nearly a whole step.
        let mut set_b = set_b;
        if let Some([a, b]) = self.band {
            let (r0, r1) = (a / self.nx / CHUNK, (b / self.nx).div_ceil(CHUNK));
            for (k, on) in set_b.iter_mut().enumerate() {
                *on &= (r0..r1).contains(&(k / ncx));
            }
        }
        Some(Pending {
            awake,
            set_b,
            report,
            new_kind,
        })
    }

    /// The second half of a step (pass B): every cell of set B takes off what it sends and
    /// adds what it receives.
    pub fn step_b(&mut self, pending: Pending, consts: &[Consts], jobs: &Jobs) -> StepReport {
        let Pending {
            awake, set_b, report, ..
        } = pending;
        let takers = self.takers(&set_b, consts);
        let mixing = consts.iter().any(|c| c.carries());
        let ncx = self.chunks_x();
        let me = &*self;
        type Part = (
            Vec<Slot>,
            Vec<[u64; 4]>,
            Vec<[u32; 4]>,
            Vec<[u64; MAX_SOLUTES]>,
            Vec<[u32; MAX_SOLUTES]>,
            Vec<bool>,
            Vec<bool>,
        );
        let pieces = self.pieces_in(&set_b);
        let parts_b: Vec<Option<Part>> = self.run_pieces(jobs, &pieces, |p| {
            if !(p.cx0..p.cx1).any(|cx| set_b[p.bz * ncx + cx]) {
                return None;
            }
            let mut slots = me.gather(&me.slots, p);
            let mut outs = me.gather(&me.out, p);
            let mut cars = me.gather(&me.carry, p);
            // Without a carrier type nothing is ever dissolved: no copies, empty slices.
            let (mut dis, mut drem) = if mixing {
                (me.gather(&me.dis, p), me.gather(&me.drem, p))
            } else {
                (Vec::new(), Vec::new())
            };
            let mut busy = vec![false; ncx];
            // Per chunk: whether an outflow changed without the cell staying busy (it came
            // to rest), which changes what is calm there.
            let mut eased = vec![false; ncx];
            me.each_cell(p, &set_b, |cell, x, z, local| {
                let r = local * me.layers..(local + 1) * me.layers;
                let d = if mixing { r.clone() } else { 0..0 };
                let mut old = [[0u64; 4]; MAX_LAYERS];
                if me.track {
                    old[..me.layers].copy_from_slice(&outs[r.clone()]);
                }
                let mut c = CellMut {
                    cs: &mut slots[r.clone()],
                    os: &mut outs[r.clone()],
                    rs: &mut cars[r.clone()],
                    ds: &mut dis[d.clone()],
                    qs: &mut drem[d],
                };
                if me.settle(cell, (x, z), consts, &mut c) {
                    busy[x / CHUNK] = true;
                } else if me.track && outs[r] != old[..me.layers] {
                    eased[x / CHUNK] = true;
                }
            });
            Some((slots, outs, cars, dis, drem, busy, eased))
        });
        // In bands, a chunk outside this band keeps waking until its own band steps it.
        let mut next_awake = match self.band {
            Some([a, b]) => {
                let (r0, r1) = (a / self.nx / CHUNK, (b / self.nx).div_ceil(CHUNK));
                awake
                    .iter()
                    .enumerate()
                    .map(|(k, on)| *on && !(r0..r1).contains(&(k / ncx)))
                    .collect()
            }
            None => vec![false; awake.len()],
        };
        let (nx, nz, layers) = (self.nx, self.nz, self.layers);
        for (p, part) in pieces.iter().zip(parts_b) {
            if let Some((slots, outs, cars, dis, drem, busy, eased)) = part {
                scatter(&mut self.slots, &slots, p, nx, nz, layers);
                scatter(&mut self.out, &outs, p, nx, nz, layers);
                scatter(&mut self.carry, &cars, p, nx, nz, layers);
                if mixing {
                    scatter(&mut self.dis, &dis, p, nx, nz, layers);
                    scatter(&mut self.drem, &drem, p, nx, nz, layers);
                }
                for (cx, e) in eased.iter().enumerate() {
                    if *e {
                        self.touched[p.bz * ncx + cx] = true;
                    }
                }
                for (cx, b) in busy.into_iter().enumerate() {
                    if b {
                        let k = p.bz * ncx + cx;
                        next_awake[k] = true;
                        self.touched[k] = true;
                        self.dirty[k] = true;
                        self.redraw[k] = true;
                    }
                }
            }
        }
        for (cell, slots, outs, cars, dis, drem, busy) in takers {
            let l = self.layers;
            let r = cell * l..(cell + 1) * l;
            self.slots[r.clone()].copy_from_slice(&slots);
            self.out[r.clone()].copy_from_slice(&outs);
            self.carry[r.clone()].copy_from_slice(&cars);
            if mixing {
                self.dis[r.clone()].copy_from_slice(&dis);
                self.drem[r].copy_from_slice(&drem);
            }
            if busy {
                let k = self.chunk_of(cell);
                next_awake[k] = true;
                self.dirty[k] = true;
                self.redraw[k] = true;
            }
        }
        self.awake = next_awake;
        report
    }

    /// In bands: every cell outside the band that a band cell of a chunk in `set` may send
    /// to, with its arrays after it has taken what comes (pass B for that cell alone, from
    /// the same old state as the band's). On a flat field these are the rows just above and
    /// below the band; on a round world also the cells across face edges.
    fn takers(&self, set: &[bool], consts: &[Consts]) -> Vec<Taker> {
        let Some([a, b]) = self.band else {
            return Vec::new();
        };
        if a >= b {
            return Vec::new();
        }
        let (z0, z1) = (a / self.nx, b / self.nx);
        let mut cells: Vec<usize> = Vec::new();
        for z in z0..z1 {
            for x in 0..self.nx {
                let cell = z * self.nx + x;
                // Only cells at the band's edge rows or, on a round world, at a face edge
                // have a neighbour outside the band.
                let edge = z == z0
                    || z + 1 == z1
                    || self
                        .round
                        .as_ref()
                        .is_some_and(|r| r.edge_col[x] || z == 0 || z + 1 == self.nz);
                if !edge || !set[self.chunk_of(cell)] {
                    continue;
                }
                for (n, _) in self.neighbours(cell, x, z).into_iter().flatten() {
                    if !self.sends(n) {
                        cells.push(n);
                    }
                }
            }
        }
        cells.sort_unstable();
        cells.dedup();
        let mixing = consts.iter().any(|c| c.carries());
        let l = self.layers;
        cells
            .into_iter()
            .map(|cell| {
                let r = cell * l..(cell + 1) * l;
                let mut slots = self.slots[r.clone()].to_vec();
                let mut outs = self.out[r.clone()].to_vec();
                let mut cars = self.carry[r.clone()].to_vec();
                let (mut dis, mut drem) = if mixing {
                    (self.dis[r.clone()].to_vec(), self.drem[r].to_vec())
                } else {
                    (Vec::new(), Vec::new())
                };
                let mut c = CellMut {
                    cs: &mut slots,
                    os: &mut outs,
                    rs: &mut cars,
                    ds: &mut dis,
                    qs: &mut drem,
                };
                let busy = self.settle(cell, (cell % self.nx, cell / self.nx), consts, &mut c);
                (cell, slots, outs, cars, dis, drem, busy)
            })
            .collect()
    }

    /// Head of type `kind` in `cell`, micrometres: the top of its layer (or where it would
    /// lie) plus the lighter layers above weighted by their density over its own.
    fn head(&self, cell: usize, kind: u8, consts: &[Consts]) -> i64 {
        let me = consts[kind as usize];
        if let Some(t) = self.table(cell) {
            return self.head_in(t, cell, me, consts);
        }
        let mut h = self.ground[cell] + self.disp[cell];
        for s in self.cell_slots(cell) {
            if s.kind == EMPTY {
                continue;
            }
            let d = self.depth_um(s.vol);
            let c = consts[s.kind as usize];
            if c.rank <= me.rank {
                h += d;
            } else {
                h += d.saturating_mul(c.rho) / me.rho;
            }
        }
        h
    }

    /// [`Grid::head`] in a cell with a table: layers stack from the bottom in density order,
    /// each layer's top is the level the volume up to it fills to, and the lighter layers
    /// above weigh by their density over `me`'s.
    fn head_in(&self, t: &[i64; HYPS], cell: usize, me: Consts, consts: &[Consts]) -> i64 {
        let mut order = [(0u8, 0u64, 0i64); MAX_LAYERS];
        let mut n = 0;
        for s in self.cell_slots(cell) {
            if s.kind != EMPTY {
                let c = consts[s.kind as usize];
                order[n] = (c.rank, s.vol, c.rho);
                n += 1;
            }
        }
        order[..n].sort_unstable_by_key(|o| o.0);
        let (mut cum, mut prev) = (0u64, t[0]);
        let mut own = t[0];
        let mut above = 0i64;
        for &(rank, vol, rho) in &order[..n] {
            cum += vol;
            let top = level_in(t, self.depth_um(cum));
            if rank <= me.rank {
                own = top;
            } else {
                above += (top - prev).saturating_mul(rho) / me.rho;
            }
            prev = top;
        }
        own.max(level_in(t, 0)) + above + self.disp[cell]
    }

    /// Whether `cell` can take `kind` this step: it holds it, or has a free slot (then `true`
    /// in the second place: a new type arrives).
    fn accepts(&self, cell: usize, kind: u8) -> (bool, bool) {
        // A wall takes nothing and is no new type's front: a tile's halo wall, or a coarse
        // cell whose ground is not there yet. Water already flowing into a cell that turns to
        // wall stops here, not by a pull of its depth times the wall's head (past an i64).
        if self.ground[cell] >= WALL_UM {
            return (false, false);
        }
        let s = self.cell_slots(cell);
        if s.iter().any(|x| x.kind == kind) {
            (true, false)
        } else if s.iter().any(|x| x.kind == EMPTY) {
            (true, true)
        } else {
            (false, false)
        }
    }

    /// Calls `f(cell, x, z, local)` for every cell of piece `p` whose chunk is in `set`, row by
    /// row (`local` is its index in the piece's copies); sleeping chunks are skipped a chunk
    /// at a time.
    fn each_cell(&self, p: &Piece, set: &[bool], mut f: impl FnMut(usize, usize, usize, usize)) {
        let ncx = self.chunks_x();
        let (z0, z1, x0, x1) = self.piece_cells(p);
        let w = x1 - x0;
        // A halo ring is read, never stepped.
        let ring = usize::from(self.halo);
        for z in z0.max(ring)..z1.min(self.nz - ring) {
            for cx in p.cx0..p.cx1 {
                if !set[p.bz * ncx + cx] {
                    continue;
                }
                for x in (cx * CHUNK).max(ring)..((cx + 1) * CHUNK).min(self.nx - ring) {
                    f(z * self.nx + x, x, z, (z - z0) * w + (x - x0));
                }
            }
        }
    }

    /// The pieces a step is split into for the job pool: a band of 32 cell rows each, and
    /// when the field has fewer than [`MIN_BANDS`] bands (a round world's strip is six faces
    /// wide and one face tall) each band cut along X at chunk edges, so the cores share the
    /// work evenly. A cell's result never depends on its piece.
    fn pieces(&self) -> Vec<Piece> {
        let ncx = self.chunks_x().max(1);
        let ncz = self.nz.div_ceil(CHUNK);
        // In bands (decision 0863) only the band's rows work, so only they are shared out
        // (the pool hands each worker a run of pieces: with every row listed, the band's few
        // pieces all went to one worker).
        let (r0, r1) = match self.band {
            Some([a, b]) => (a / self.nx / CHUNK, (b / self.nx).div_ceil(CHUNK)),
            None => (0, ncz),
        };
        let rows = r1 - r0;
        let per = if rows >= MIN_BANDS {
            1
        } else {
            SPLIT_PIECES.div_ceil(rows.max(1)).min(ncx)
        };
        let w = ncx.div_ceil(per);
        let mut out = Vec::with_capacity(rows * per);
        for bz in r0..r1 {
            let mut cx = 0;
            while cx < ncx {
                out.push(Piece {
                    bz,
                    cx0: cx,
                    cx1: (cx + w).min(ncx),
                });
                cx += w;
            }
        }
        out
    }

    /// The pieces with a chunk in `set`, each cut down to the chunks from its first in `set`
    /// to its last. The pool hands each worker a run of the pieces it is given, so pieces with
    /// nothing to do (dry land beside a sea, rows outside a band's set) left some workers a
    /// run of empty pieces while others had all the work. A piece is copied in and out whole
    /// ([`Grid::gather`], [`scatter`]): a 32-row strip across a wide field with one awake
    /// chunk copied every array of the whole strip, both passes, which cost more than the
    /// cells it stepped. A cell's result never depends on its piece.
    fn pieces_in(&self, set: &[bool]) -> Vec<Piece> {
        let ncx = self.chunks_x();
        let mut pieces = self.pieces();
        pieces.retain_mut(|p| {
            let row = &set[p.bz * ncx..(p.bz + 1) * ncx];
            let Some(first) = (p.cx0..p.cx1).find(|&cx| row[cx]) else {
                return false;
            };
            let last = (p.cx0..p.cx1).rev().find(|&cx| row[cx]).unwrap_or(first);
            p.cx0 = first;
            p.cx1 = last + 1;
            true
        });
        pieces
    }

    /// Rows `z0..z1` and columns `x0..x1` of a piece.
    fn piece_cells(&self, p: &Piece) -> (usize, usize, usize, usize) {
        (
            p.bz * CHUNK,
            ((p.bz + 1) * CHUNK).min(self.nz),
            p.cx0 * CHUNK,
            (p.cx1 * CHUNK).min(self.nx),
        )
    }

    /// A piece's copy of a per-slot array, row after row: the job writes its copy and the
    /// step puts it back, so no two jobs share a slice.
    fn gather<T: Copy>(&self, src: &[T], p: &Piece) -> Vec<T> {
        let (z0, z1, x0, x1) = self.piece_cells(p);
        let l = self.layers;
        let mut out = Vec::with_capacity((z1 - z0) * (x1 - x0) * l);
        for z in z0..z1 {
            out.extend_from_slice(&src[(z * self.nx + x0) * l..(z * self.nx + x1) * l]);
        }
        out
    }

    /// Runs `f` on every piece: on the pool for a field of [`engine_jobs::PARALLEL_MIN_LEN`]
    /// cells or more, else in order on this thread. Results come in piece order.
    fn run_pieces<R: Send>(
        &self,
        jobs: &Jobs,
        pieces: &[Piece],
        f: impl Fn(&Piece) -> R + Sync + Send,
    ) -> Vec<R> {
        if self.cells() >= engine_jobs::PARALLEL_MIN_LEN {
            jobs.map_chunks_heavy(pieces.len(), 1, |r| f(&pieces[r.start]))
        } else {
            pieces.iter().map(f).collect()
        }
    }

    /// Whether `cell` is in the halo ring of a fine tile.
    pub fn in_halo(&self, cell: usize) -> bool {
        let (x, z) = (cell % self.nx, cell / self.nx);
        self.halo && (x == 0 || z == 0 || x + 1 == self.nx || z + 1 == self.nz)
    }

    /// Copies every array of cell `from` of `src` into cell `to` (a halo cell): the state the
    /// neighbour steps from. Ground included, so heads agree on both sides.
    pub fn copy_cell(&mut self, to: usize, src: &Grid, from: usize) {
        let ch = self.chunk_of(to);
        self.touched[ch] = true;
        let (a, b, n) = (to * self.layers, from * src.layers, self.layers);
        self.ground[to] = src.ground[from];
        self.disp[to] = src.disp[from];
        self.slots[a..a + n].copy_from_slice(&src.slots[b..b + n]);
        self.out[a..a + n].copy_from_slice(&src.out[b..b + n]);
        self.carry[a..a + n].copy_from_slice(&src.carry[b..b + n]);
        self.dis[a..a + n].copy_from_slice(&src.dis[b..b + n]);
        self.drem[a..a + n].copy_from_slice(&src.drem[b..b + n]);
    }

    /// [`Grid::copy_cell`] from a cell across a round world's face edge, whose directions
    /// are turned: `turn[e]` is the direction here of the source's direction `e` (PHY-18).
    pub fn copy_cell_turned(&mut self, to: usize, src: &Grid, from: usize, turn: [usize; 4]) {
        let ch = self.chunk_of(to);
        self.touched[ch] = true;
        let (a, b, n) = (to * self.layers, from * src.layers, self.layers);
        self.ground[to] = src.ground[from];
        self.disp[to] = src.disp[from];
        self.slots[a..a + n].copy_from_slice(&src.slots[b..b + n]);
        for l in 0..n {
            self.out[a + l] = turned(src.out[b + l], turn);
            self.carry[a + l] = turned(src.carry[b + l], turn);
        }
        self.dis[a..a + n].copy_from_slice(&src.dis[b..b + n]);
        self.drem[a..a + n].copy_from_slice(&src.drem[b..b + n]);
    }

    /// Makes `cell` a wall: dry, flowless and far above any head, so nothing flows into it.
    pub fn wall(&mut self, cell: usize) {
        let (a, n) = (cell * self.layers, self.layers);
        let ch = self.chunk_of(cell);
        self.touched[ch] = true;
        self.ground[cell] = WALL_UM;
        self.disp[cell] = 0;
        self.slots[a..a + n].fill(Slot::NONE);
        self.out[a..a + n].fill([0; 4]);
        self.carry[a..a + n].fill([0; 4]);
        self.dis[a..a + n].fill([0; MAX_SOLUTES]);
        self.drem[a..a + n].fill([0; MAX_SOLUTES]);
    }

    /// The neighbour through face `d` of `cell` and the face of the neighbour that looks
    /// back (the opposite one, except across a round world's face edge).
    pub(crate) fn neighbour(&self, cell: usize, d: usize) -> Option<(usize, usize)> {
        self.nbk(cell, cell % self.nx, cell / self.nx, d)
    }

    /// [`Grid::nb`] with the face that looks back. A flat grid pays one test of `round`.
    #[inline]
    fn nbk(&self, cell: usize, x: usize, z: usize, d: usize) -> Option<(usize, usize)> {
        match &self.round {
            None => self.nb(cell, x, z, d).map(|n| (n, BACK[d])),
            // Inner cells (most of them) step as on a flat strip: no division, no table.
            Some(r) if !r.edge_col[x] && z != 0 && z + 1 != self.nz => {
                self.nb(cell, x, z, d).map(|n| (n, BACK[d]))
            }
            Some(r) => Some(r.step(x, z, d, self.nx)),
        }
    }

    /// The four neighbours of `cell` ([`Grid::nbk`] for each face), worked out once per cell:
    /// on a round world only a cell on a face's edge looks in the table.
    #[inline]
    fn neighbours(&self, cell: usize, x: usize, z: usize) -> [Option<(usize, usize)>; 4] {
        match &self.round {
            Some(r) if r.edge_col[x] || z == 0 || z + 1 == self.nz => {
                [0, 1, 2, 3].map(|d| Some(r.step(x, z, d, self.nx)))
            }
            // Written out: as an array `map` the compiler stopped inlining it here, 4.5 % of a
            // step (decision 0963).
            _ => {
                let nb = |d: usize| self.nb(cell, x, z, d).map(|n| (n, BACK[d]));
                [nb(0), nb(1), nb(2), nb(3)]
            }
        }
    }

    /// The chunks a step visits: set A (new outflows) and set B (water taken off and added).
    /// A is the awake chunks and their wet neighbours; B is A, its wet neighbours, and the dry
    /// neighbours water can reach this step (a chunk of A has a wet cell on their shared
    /// edge; across a round world's face edge, any wet cell). A dry chunk that is not awake
    /// has no outflows and, with nothing flowing in, its cells stay as they are, so leaving
    /// it out changes nothing; most chunks round a pond or a stream are dry land.
    fn step_sets(&self, awake: &[bool], ncx: usize, ncz: usize) -> (Vec<bool>, Vec<bool>) {
        // Per chunk, looked at once and only where needed: any wet cell, and a wet cell on
        // its +X, -X, +Z, -Z edge.
        let mut wet: Vec<Option<[bool; 5]>> = vec![None; awake.len()];
        let mut look = |c: usize| *wet[c].get_or_insert_with(|| self.chunk_wet(c, ncx));
        let near_a = self.spread(awake, ncx, ncz);
        let mut set_a: Vec<bool> = (0..awake.len())
            .map(|c| awake[c] || (near_a[c] && look(c)[0]))
            .collect();
        if let Some([a, b]) = self.band {
            // Only the band's chunk rows work out new outflows.
            let (r0, r1) = (a / self.nx / CHUNK, (b / self.nx).div_ceil(CHUNK));
            for (k, on) in set_a.iter_mut().enumerate() {
                if !(r0..r1).contains(&(k / ncx)) {
                    *on = false;
                }
            }
        }
        let near_b = self.spread(&set_a, ncx, ncz);
        let mut set_b = set_a.clone(); // B holds A; the copy is extended below
        for c in 0..awake.len() {
            if set_b[c] || !near_b[c] {
                continue;
            }
            if look(c)[0] {
                set_b[c] = true;
                continue;
            }
            let (cx, cz) = (c % ncx, c / ncx);
            // Chunk `a` beside `c`, and the edge of `a` that faces `c`.
            let beside = [
                (cx > 0).then(|| (c - 1, 1usize)),
                (cx + 1 < ncx).then(|| (c + 1, 2)),
                (cz > 0).then(|| (c - ncx, 3)),
                (cz + 1 < ncz).then(|| (c + ncx, 4)),
            ];
            set_b[c] = beside.into_iter().flatten().any(|(a, e)| set_a[a] && look(a)[e]);
        }
        if let Some(r) = &self.round {
            for a in 0..awake.len() {
                if set_a[a] && look(a)[0] {
                    for &l in &r.links[a] {
                        set_b[l] = true;
                    }
                }
            }
        }
        (set_a, set_b)
    }

    /// Whether chunk `c` holds fluid anywhere, and on its +X, -X, +Z and -Z edges.
    fn chunk_wet(&self, c: usize, ncx: usize) -> [bool; 5] {
        let (x0, z0) = ((c % ncx) * CHUNK, (c / ncx) * CHUNK);
        let (x1, z1) = ((x0 + CHUNK).min(self.nx), (z0 + CHUNK).min(self.nz));
        let mut w = [false; 5];
        for z in z0..z1 {
            for x in x0..x1 {
                if self
                    .cell_slots(z * self.nx + x)
                    .iter()
                    .any(|s| s.kind != EMPTY && s.vol > 0)
                {
                    w[0] = true;
                    w[1] |= x + 1 == x1;
                    w[2] |= x == x0;
                    w[3] |= z + 1 == z1;
                    w[4] |= z == z0;
                }
            }
        }
        w
    }

    /// Chunks `set` and their neighbours: around each in the strip and, on a round world,
    /// across the face edges it touches.
    fn spread(&self, set: &[bool], ncx: usize, ncz: usize) -> Vec<bool> {
        let mut out = dilate(set, ncx, ncz);
        if let Some(r) = &self.round {
            for (c, on) in set.iter().enumerate() {
                if *on {
                    for &l in &r.links[c] {
                        out[l] = true;
                    }
                }
            }
        }
        out
    }

    /// The neighbour through face `d` of `cell`, which is at column `x`, row `z`. The hot
    /// loops pass `x` and `z` in, so they pay no division per neighbour.
    #[inline]
    fn nb(&self, cell: usize, x: usize, z: usize, d: usize) -> Option<usize> {
        match d {
            0 => (x + 1 < self.nx).then(|| cell + 1),
            1 => (x > 0).then(|| cell - 1),
            2 => (z + 1 < self.nz).then(|| cell + self.nx),
            _ => (z > 0).then(|| cell - self.nx),
        }
    }

    /// Pass A for one cell: writes the new outflow of each of its slots into `outs`.
    /// Returns whether some flow goes to a cell that has no slot of its type yet.
    ///
    /// `EXTRA` is false in a grid that neither lies under fine tiles nor has `FluidSettle`:
    /// a fine tile, where most cells are. Two copies of the loop, as a C `static inline`
    /// called with a constant gives: asking on every face cost 4 % of a step (decision 0963).
    fn outflow<const EXTRA: bool>(
        &self,
        cell: usize,
        x: usize,
        z: usize,
        consts: &[Consts],
        outs: &mut [[u64; 4]],
    ) -> bool {
        let mut new_kind = false;
        // A dry cell sends nothing (the slot loop below would only zero its outflows). Nor does
        // a wall: water whose ground went from under it stays until the ground is back, where
        // the wall's height as a head would throw it all at its neighbours (decision 0962).
        if self.ground[cell] >= WALL_UM
            || self
                .cell_slots(cell)
                .iter()
                .all(|s| s.kind == EMPTY || s.vol == 0)
        {
            outs.fill([0; 4]);
            return false;
        }
        let nbs = self.neighbours(cell, x, z);
        // The wind pushes the top layer only (the lightest type present).
        let wind = self.wind.get(cell).copied().unwrap_or([0; 2]);
        let top = if wind == [0; 2] {
            None
        } else {
            self.cell_slots(cell)
                .iter()
                .filter(|s| s.kind != EMPTY && s.vol > 0)
                .max_by_key(|s| consts[s.kind as usize].rank)
                .map(|s| s.kind)
        };
        for (si, s) in self.cell_slots(cell).iter().enumerate() {
            if s.kind == EMPTY || s.vol == 0 {
                outs[si] = [0; 4];
                continue;
            }
            let c = consts[s.kind as usize];
            if self.depth_um(s.vol) <= c.rest_um {
                outs[si] = [0; 4];
                continue;
            }
            let here = self.head(cell, s.kind, consts);
            let depth = self.depth_um(s.vol);
            // The wind's lean across the cell: its push over the layer's depth (not under
            // 1 cm), scaled by the type's density and viscosity, at most a quarter of the depth.
            let lean = if top == Some(s.kind) {
                // `wind_k` < 2^26 and a push < 2^36 (`water_push`): the product fits.
                let d = depth.max(10_000);
                let w = |v: i64| ((v * c.wind_k) >> 16) / d;
                let (lx, lz) = (w(wind[0]), w(wind[1]));
                let (lx, lz) = (lx.clamp(-depth / 4, depth / 4), lz.clamp(-depth / 4, depth / 4));
                [lx, -lx, lz, -lz]
            } else {
                [0; 4]
            };
            let mut o = outs[si];
            let (tiled, settles) = (EXTRA && !self.owned.is_empty(), EXTRA && self.settle.head_um > 0);
            let mine = tiled && self.owned[cell];
            // Only films lie in the tile here (`Grid::held`).
            if mine && settles && self.held.get(cell) == Some(&true) {
                outs[si] = [0; 4];
                continue;
            }
            for d in 0..4 {
                let there = match nbs[d].map(|(n, _)| n) {
                    Some(n) if mine && self.owned[n] => {
                        o[d] = 0;
                        continue;
                    }
                    Some(n) => {
                        let (ok, new) = self.accepts(n, s.kind);
                        if !ok {
                            o[d] = 0;
                            continue;
                        }
                        new_kind |= new;
                        self.head(n, s.kind, consts)
                    }
                    // An open edge drops to the ground of this cell: everything above it
                    // spills out. A closed edge is a wall.
                    None if self.open => self.ground[cell],
                    None => {
                        o[d] = 0;
                        continue;
                    }
                };
                // The pipe's water is that of the side it comes from (upwind): this cell's while
                // the pipe flows, else the higher side's. So a front running onto a dry bed is
                // pushed by its whole depth, and water carried uphill by its momentum is held
                // back by its own weight rather than by the dry cell above it (PHY-13).
                let old = o[d];
                let seam = tiled && (mine || nbs[d].is_some_and(|(n, _)| self.owned[n]));
                let still = if seam {
                    self.still_um.max(self.seam_still_um)
                } else {
                    self.still_um
                };
                // Under `FluidSettle` water this slow over a head this small only fades.
                let dh = here + lean[d] - there;
                if settles && self.settle.fades(old, depth, dh, seam) {
                    o[d] = if old < SETTLED { 0 } else { old / 2 };
                    continue;
                }
                let face = match nbs[d].map(|(n, _)| n) {
                    Some(_) if here >= there || old > 0 => depth,
                    Some(n) => self.depth_um(self.vol_in(n, s.kind)),
                    None => depth,
                };
                o[d] = flow(
                    old,
                    face.min(self.deep_um),
                    dh,
                    c.keep_q16,
                    self.k_q40,
                    still,
                    if lean[d] == 0 { 0 } else { self.wind_min_pull },
                );
                // A trickle below one cubic centimetre a step that is not growing would never
                // move anything: it fades instead of hanging there and keeping its chunk awake.
                if old < 1 << OUT_SHIFT && o[d] < 1 << OUT_SHIFT && o[d] <= old {
                    o[d] /= 2;
                }
            }
            // Never send more than the slot holds: scale every face down alike (floor), so
            // that flow plus carry stays within the volume.
            let rs = self.carry[cell * self.layers + si];
            let sent: u64 = (0..4).map(|d| moved(o[d], rs[d])).sum();
            if sent > s.vol {
                let total: u128 = o.iter().map(|f| u128::from(*f)).sum();
                let owed: u128 = rs.iter().map(|r| u128::from(*r)).sum();
                let cap = (u128::from(s.vol) << OUT_SHIFT).saturating_sub(owed);
                for f in &mut o {
                    *f = (u128::from(*f) * cap / total) as u64;
                }
            }
            outs[si] = o;
        }
        new_kind
    }

    /// `refuse_new_kinds` over every cell (a fine tile, once its halo holds the neighbours'
    /// new outflows).
    pub fn refuse_all(&mut self) {
        let all = vec![true; self.awake.len()];
        self.refuse_new_kinds(&all);
    }

    /// Zeroes flows of types into cells that have no room for them (see `step`).
    fn refuse_new_kinds(&mut self, set_b: &[bool]) {
        for cell in 0..self.cells() {
            if !set_b[self.chunk_of(cell)] || self.in_halo(cell) {
                continue;
            }
            let free = self.cell_slots(cell).iter().filter(|s| s.kind == EMPTY).count();
            // Incoming types this cell does not hold, lowest id first.
            let mut incoming: Vec<u8> = Vec::new();
            for d in 0..4 {
                let Some((n, bk)) = self.neighbour(cell, d) else {
                    continue;
                };
                for (si, s) in self.cell_slots(n).iter().enumerate() {
                    let k = n * self.layers + si;
                    if s.kind != EMPTY
                        && self.sends(n)
                        && moved(self.out[k][bk], self.carry[k][bk]) > 0
                        && !self.cell_slots(cell).iter().any(|x| x.kind == s.kind)
                        && !incoming.contains(&s.kind)
                    {
                        incoming.push(s.kind);
                    }
                }
            }
            if incoming.len() <= free {
                continue;
            }
            incoming.sort_unstable();
            let refused = incoming.split_off(free);
            for d in 0..4 {
                let Some((n, bk)) = self.neighbour(cell, d) else {
                    continue;
                };
                for si in 0..self.layers {
                    let k = self.slots[n * self.layers + si].kind;
                    if refused.contains(&k) && self.sends(n) {
                        self.out[n * self.layers + si][bk] = 0;
                    }
                }
            }
        }
    }

    /// What leaves through open edges this step, by type.
    fn edge_losses(&self, set_a: &[bool], consts: &[Consts]) -> Vec<(u8, u64)> {
        let mut left: Vec<(u8, u64)> = Vec::new();
        for cell in 0..self.cells() {
            let (x, z) = (cell % self.nx, cell / self.nx);
            if (x != 0 && x + 1 != self.nx && z != 0 && z + 1 != self.nz)
                || !set_a[self.chunk_of(cell)]
                || !self.sends(cell)
            {
                continue;
            }
            for (si, s) in self.cell_slots(cell).iter().enumerate() {
                if s.kind == EMPTY {
                    continue;
                }
                let (o, rs) = (
                    self.out[cell * self.layers + si],
                    self.carry[cell * self.layers + si],
                );
                let m: [u64; 4] = std::array::from_fn(|d| moved(o[d], rs[d]));
                let edge: Vec<usize> = (0..4).filter(|d| self.neighbour(cell, *d).is_none()).collect();
                let gone: u64 = edge.iter().map(|d| m[*d]).sum();
                if gone == 0 {
                    continue;
                }
                let mut lose = |k: u8, v: u64| match left.iter_mut().find(|(x, _)| *x == k) {
                    Some(e) => e.1 += v,
                    None => left.push((k, v)),
                };
                lose(s.kind, gone);
                let k = cell * self.layers + si;
                let ds = self.dis[k];
                if ds.iter().any(|d| *d > 0) {
                    let sh = shares(s.vol, m, ds, self.drem[k]).0;
                    for (p, &k) in consts[s.kind as usize].solutes.iter().enumerate() {
                        let v: u64 = edge.iter().map(|d| sh[*d][p]).sum();
                        if k != EMPTY && v > 0 {
                            lose(k, v);
                        }
                    }
                }
            }
        }
        left.sort_unstable();
        left
    }

    /// Pass B for one cell: its slots after sending and receiving. Returns whether anything
    /// in it changed or still flows (it stays awake).
    fn settle(&self, cell: usize, (x, z): (usize, usize), consts: &[Consts], c: &mut CellMut) -> bool {
        let nbs = self.neighbours(cell, x, z);
        // A dry cell nothing flows into stays as it is: the full pass below would change
        // nothing in it. Most cells of the chunks round a pond or a stream are dry, and the
        // stack copies and slot walks of that pass were most of a step's time.
        if c.cs.iter().all(|s| s.kind == EMPTY)
            && !nbs.iter().flatten().any(|&(n, bk)| {
                self.cell_slots(n)
                    .iter()
                    .enumerate()
                    .any(|(si, s)| s.kind != EMPTY && self.out[n * self.layers + si][bk] != 0)
                    && self.sends(n)
            })
        {
            return c.os.iter().any(|o| o.iter().any(|f| *f != 0));
        }
        // Copies on the stack (at most four slots): this runs for every awake cell.
        let mut before = [Slot::NONE; MAX_LAYERS];
        before[..c.cs.len()].copy_from_slice(c.cs);
        // Empty when no type of the field carries another (see `step`).
        let mixing = !c.ds.is_empty();
        let mut dis_before = [[0u64; MAX_SOLUTES]; MAX_LAYERS];
        dis_before[..c.ds.len()].copy_from_slice(c.ds);
        let mut rem_before = [[0u32; MAX_SOLUTES]; MAX_LAYERS];
        rem_before[..c.qs.len()].copy_from_slice(c.qs);
        // Outside the band a cell only takes what band cells send it: its own outflows were
        // sent when its band last stepped and go again only when it next does.
        let sends = self.sends(cell);
        for i in 0..c.cs.len() {
            let s = c.cs[i];
            if s.kind == EMPTY || !sends {
                continue;
            }
            let (o, r) = (c.os[i], &mut c.rs[i]);
            let m: [u64; 4] = std::array::from_fn(|d| moved(o[d], r[d]));
            for d in 0..4 {
                // What is left of this cm3 waits for the next step; a stopped face owes none.
                r[d] = if o[d] == 0 {
                    0
                } else {
                    ((o[d] + u64::from(r[d])) & ((1 << OUT_SHIFT) - 1)) as u32
                };
            }
            let sent: u64 = m.iter().sum();
            // Momentum leaves with the water: each face keeps what its flow does not carry on.
            for d in 0..4 {
                c.os[i][d] -= passed_on(o[d], s.vol);
            }
            if mixing && sent > 0 && c.ds[i].iter().any(|v| *v > 0) {
                let (sh, rem) = shares(s.vol, m, c.ds[i], c.qs[i]);
                for p in 0..MAX_SOLUTES {
                    c.ds[i][p] -= sh.iter().map(|f| f[p]).sum::<u64>();
                    // Nothing owed on nothing: an emptied place is all zero, as saved.
                    c.qs[i][p] = if c.ds[i][p] == 0 { 0 } else { rem[p] };
                }
            }
            c.cs[i].vol -= sent.min(s.vol);
        }
        for d in 0..4 {
            // `bk`: the neighbour's face toward this cell (its own frame across a face edge).
            let Some((n, bk)) = nbs[d] else {
                continue;
            };
            // In bands (decision 0863) a neighbour outside the band sends nothing now; its
            // pipe still meets this cell's below, as in a whole step, so momentum across a
            // band edge cancels as it does elsewhere.
            let from = self.sends(n);
            for (si, s) in self.cell_slots(n).iter().enumerate() {
                if s.kind == EMPTY {
                    continue;
                }
                let k = n * self.layers + si;
                let (o, r) = (self.out[k], self.carry[k]);
                let back = o[bk];
                if back == 0 {
                    continue;
                }
                // Two pipes of one face flowing against each other are one net flow: only that
                // much momentum goes on to the next step. Counting both streams at full speed
                // made water run metres up a slope above where it started (PHY-13). The
                // neighbour takes the same amount off its own pipe.
                if let Some(j) = before[..c.cs.len()].iter().position(|x| x.kind == s.kind) {
                    let own = self.out[cell * self.layers + j][d];
                    c.os[j][d] -= own.min(back).min(c.os[j][d]);
                }
                if !from {
                    continue;
                }
                let got = moved(back, r[bk]);
                if got == 0 {
                    continue;
                }
                let i = match c.cs.iter().position(|x| x.kind == s.kind) {
                    Some(i) => i,
                    // Room was checked in pass A and `refuse_new_kinds`.
                    None => match c.cs.iter().position(|x| x.kind == EMPTY) {
                        Some(i) => {
                            c.clear(i);
                            c.cs[i].kind = s.kind;
                            i
                        }
                        None => continue,
                    },
                };
                c.cs[i].vol += got;
                // ...and arrives with it, going on the same way (upwind, along the flow).
                c.os[i][BACK[d]] = c.os[i][BACK[d]].saturating_add(passed_on(back, s.vol));
                let nd = if mixing { self.dis[k] } else { [0; MAX_SOLUTES] };
                if nd.iter().any(|v| *v > 0) {
                    let m: [u64; 4] = std::array::from_fn(|f| moved(o[f], r[f]));
                    let sh = shares(s.vol, m, nd, self.drem[k]).0;
                    for p in 0..MAX_SOLUTES {
                        c.ds[i][p] += sh[bk][p];
                    }
                }
            }
        }
        for i in 0..c.cs.len() {
            if c.cs[i].kind != EMPTY && c.cs[i].vol == 0 {
                c.clear(i);
            }
        }
        if mixing {
            c.dissolve(consts);
        }
        c.sort(consts);
        c.cs != &before[..c.cs.len()]
            || c.ds != &dis_before[..c.ds.len()]
            || c.qs != &rem_before[..c.qs.len()]
            || c.os.iter().any(|o| o.iter().any(|f| *f != 0))
    }
}

/// The arrays of one cell: its slots and, per slot, flows, carries and dissolved volumes.
pub struct CellMut<'a> {
    pub cs: &'a mut [Slot],
    pub os: &'a mut [[u64; 4]],
    pub rs: &'a mut [[u32; 4]],
    pub ds: &'a mut [[u64; MAX_SOLUTES]],
    pub qs: &'a mut [[u32; MAX_SOLUTES]],
}

impl CellMut<'_> {
    fn clear(&mut self, i: usize) {
        self.cs[i] = Slot::NONE;
        self.os[i] = [0; 4];
        self.rs[i] = [0; 4];
        if !self.ds.is_empty() {
            self.ds[i] = [0; MAX_SOLUTES];
            self.qs[i] = [0; MAX_SOLUTES];
        }
    }

    /// Keeps the slots densest first, empty slots last (insertion sort of at most four).
    fn sort(&mut self, consts: &[Consts]) {
        let key = |s: &Slot| {
            if s.kind == EMPTY {
                u16::MAX
            } else {
                u16::from(consts[s.kind as usize].rank)
            }
        };
        for i in 1..self.cs.len() {
            let mut j = i;
            while j > 0 && key(&self.cs[j - 1]) > key(&self.cs[j]) {
                self.cs.swap(j - 1, j);
                self.os.swap(j - 1, j);
                self.rs.swap(j - 1, j);
                if !self.ds.is_empty() {
                    self.ds.swap(j - 1, j);
                    self.qs.swap(j - 1, j);
                }
                j -= 1;
            }
        }
    }

    /// Moves every dissolving type's own layer into the first of its carriers that is here.
    fn dissolve(&mut self, consts: &[Consts]) {
        for i in 0..self.cs.len() {
            let k = self.cs[i].kind;
            if k == EMPTY || !consts[k as usize].dissolves() {
                continue;
            }
            let carrier = consts[k as usize]
                .carriers
                .iter()
                .filter(|c| **c != EMPTY)
                .find_map(|c| self.cs.iter().position(|s| s.kind == *c));
            let Some(j) = carrier else {
                continue;
            };
            let Some(p) = consts[self.cs[j].kind as usize].place(k) else {
                continue;
            };
            self.ds[j][p] = self.ds[j][p].saturating_add(self.cs[i].vol);
            self.clear(i);
        }
    }
}

/// Dissolved volume one slot sends through each face, and what it then still owes. Of
/// each dissolved volume the slot sends the share `sent / vol` of the whole cubic centimetres
/// `m` it moves, plus what it owed (`rem`, 1/2^32 cm3); whole cubic centimetres go, split over
/// the faces in proportion (floor, the rest to the last face that moves), and the fraction
/// is owed next step. A slot that sends all it holds sends all that is dissolved in it.
pub fn shares(
    vol: u64,
    m: [u64; 4],
    dis: [u64; MAX_SOLUTES],
    rem: [u32; MAX_SOLUTES],
) -> ([[u64; MAX_SOLUTES]; 4], [u32; MAX_SOLUTES]) {
    let mut out = [[0u64; MAX_SOLUTES]; 4];
    let mut owed = rem;
    let total: u64 = m.iter().sum();
    if total == 0 || vol == 0 {
        return (out, owed);
    }
    let last = (0..4).rev().find(|d| m[*d] > 0).unwrap_or(0);
    for p in 0..MAX_SOLUTES {
        if dis[p] == 0 {
            owed[p] = 0;
            continue;
        }
        let go = if total >= vol {
            owed[p] = 0;
            dis[p]
        } else {
            // dis * total / vol in 1/2^32 cm3, without overflow: the whole part and the
            // fraction apart (each below 2^96 since total < vol).
            let prod = u128::from(dis[p]) * u128::from(total);
            let v = u128::from(vol);
            let q = ((prod / v) << 32) + (((prod % v) << 32) / v) + u128::from(rem[p]);
            owed[p] = (q & 0xffff_ffff) as u32;
            ((q >> 32) as u64).min(dis[p])
        };
        let mut given = 0;
        for d in 0..4 {
            out[d][p] = (u128::from(go) * u128::from(m[d]) / u128::from(total)) as u64;
            given += out[d][p];
        }
        out[last][p] += go - given;
    }
    (out, owed)
}

/// What [`Grid::take`] took: of the type asked for, and of the types dissolved in it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Taken {
    pub got: u64,
    pub with: [(u8, u64); MAX_SOLUTES],
}

/// The part of a pipe's flow `out` (1/16777216 cm3 a step) that its momentum carries on to
/// the next pipe in one step, out of a slot of `vol` cm3: `out * C` with the Courant number
/// `C = out / vol` (the flow's speed times the step over the cell), at most all of it. An
/// upwind step with `C <= 1` never grows a flow, which is what keeps it stable.
/// The part of a pipe's flow `out` (1/16777216 cm3 a step) whose momentum goes on with the
/// water it moves out of a slot of `vol` cm3: `out * C`, with the Courant number
/// `C = out / vol` (the flow's speed times the step over the cell), at most all of it.
fn passed_on(out: u64, vol: u64) -> u64 {
    if out == 0 {
        return 0;
    }
    // C in 1/16777216, one division in 64 bits (a flow never exceeds its slot's volume
    // shifted, so C fits); the product needs 128 bits for deep cells.
    let c = (out / vol.max(1)).min(1 << OUT_SHIFT);
    ((u128::from(out) * u128::from(c)) >> OUT_SHIFT) as u64
}

/// Whole cubic centimetres a face moves this step: its flow plus what it still owes.
pub fn moved(out: u64, carry: u32) -> u64 {
    out.saturating_add(u64::from(carry)) >> OUT_SHIFT
}

/// New outflow of one face: last step's flow damped by viscosity, plus the pull of the head
/// difference `dh` on a layer `depth` deep (both micrometres). Level water (within
/// `still_um`) and pulls too weak to count only fade, so still water comes to rest. A flow
/// below one whole cubic centimetre per step is not damped, so a weak steady pull builds up
/// until it moves something instead of hanging just below that forever.
///
/// A trickle whose pull is under `min_pull` fades too (see [`Grid::wind_min_pull`]).
///
/// This is the rule that makes sleep exact: a face whose result was 0 with the same depths
/// gives 0 again, since a zero flow only grows by a positive pull, which would have made the
/// earlier result positive too.
fn flow(old: u64, depth: i64, dh: i64, keep_q16: u64, k_q40: i64, still_um: i64, min_pull: i64) -> u64 {
    let pull = (i128::from(k_q40) * i128::from(depth) * i128::from(dh)) >> 40;
    let pull = pull.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
    let damped = ((u128::from(old) * u128::from(keep_q16)) >> 16) as i64;
    // `unsigned_abs`: the pull may sit at `i64::MIN`, whose `abs` overflows.
    if dh.unsigned_abs() <= still_um.unsigned_abs()
        || pull == 0
        || (old < 1 << OUT_SHIFT && pull.unsigned_abs() < min_pull.unsigned_abs())
    {
        return (damped / 2) as u64;
    }
    let kept = if old < 1 << OUT_SHIFT { old as i64 } else { damped };
    kept.saturating_add(pull).max(0) as u64
}

/// A fading flow under `FluidSettle` below this (1/16 cm3 a step) stops.
const SETTLED: u64 = 1 << (OUT_SHIFT - 4);

/// The coarse grid's settling rule under `FluidSettle` (decision 0960): a flow no faster than
/// a set speed, over a head no larger than a set one, fades by half a step and takes no pull.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Settle {
    /// Heads up to this, micrometres; 0 turns the rule off.
    pub head_um: i64,
    /// The same on a face of a cell that a fine tile owns.
    pub seam_um: i64,
    /// The speed, as outflow (1/16777216 cm3 a step) per micrometre of depth.
    pub speed_q24: u64,
}

impl Settle {
    /// Heads up to `head_mm` and speeds up to `speed_mm_s`, for cells `cell_mm` wide stepped
    /// every `dt` seconds, beside tiles whose resting water may stand `slack_um` off level
    /// over one coarse cell (0 without tiles).
    pub fn new(head_mm: f32, speed_mm_s: f32, cell_mm: u32, dt: f32, slack_um: i64) -> Settle {
        let whole = |v: f64| libm::round(v.clamp(0.0, 1e12)) as i64;
        let head_um = whole(f64::from(head_mm) * 1e3);
        // Metres a step, times the cell's width: the cm3 that pass per micrometre of depth.
        let swept = f64::from(speed_mm_s) * 1e-3 * f64::from(dt) * f64::from(cell_mm) * 1e-3;
        Settle {
            head_um,
            seam_um: if head_um > 0 { head_um.max(slack_um) } else { 0 },
            speed_q24: whole(swept * (1u64 << OUT_SHIFT) as f64) as u64,
        }
    }

    /// Asked only when the rule is on (`head_um` over 0).
    fn fades(&self, old: u64, depth: i64, dh: i64, seam: bool) -> bool {
        let head = if seam { self.seam_um } else { self.head_um };
        dh.unsigned_abs() <= head.unsigned_abs() && old <= depth.unsigned_abs().saturating_mul(self.speed_q24)
    }
}

/// [`Grid::still_um`] for cells `cell_mm` wide: [`STILL_UM`], or two depth steps of one cubic
/// centimetre and a little more where those are larger.
pub fn still_um(cell_mm: u32) -> i64 {
    let area = u128::from(cell_mm) * u128::from(cell_mm);
    let um_q32 = ((1_000_000u128 << 32) / area.max(1)) as u64;
    STILL_UM.max(2 * (um_q32 >> 32) as i64 + 2)
}

/// The deepest face depth (micrometres) a step of `dt` seconds over cells `cell_mm` wide
/// pulls by. A wave runs at sqrt(g h), and the step goes unstable once it crosses about half a
/// cell a step (Courant number 0.5, measured: a bump on a deep sea grows without end above
/// it, and is unchanged below it). Water deeper than this is pulled as if it were this deep:
/// its waves run at half a cell a step, volume and every result below it stay as they were.
/// 0.25 m cells at 1/60 s: 5.7 m; 0.5 m: 22.9 m; 4 m every 4 ticks: 91.7 m.
pub fn deep_um(cell_mm: u32, dt: f32) -> i64 {
    let speed = 0.5 * f64::from(cell_mm) / 1000.0 / f64::from(dt).max(1e-6);
    let h = speed * speed / G * 1e6;
    libm::floor(h.min(i64::MAX as f64 / 4.0)) as i64
}

/// Chunks in `set` and their eight neighbours.
fn dilate(set: &[bool], ncx: usize, ncz: usize) -> Vec<bool> {
    let mut out = vec![false; set.len()];
    for cz in 0..ncz {
        for cx in 0..ncx {
            if !set[cz * ncx + cx] {
                continue;
            }
            for z in cz.saturating_sub(1)..=(cz + 1).min(ncz - 1) {
                for x in cx.saturating_sub(1)..=(cx + 1).min(ncx - 1) {
                    out[z * ncx + x] = true;
                }
            }
        }
    }
    out
}

/// The level (micrometres) that `depth` micrometres of fluid spread over the whole cell
/// fills to in a cell whose ground is `t` (lowest first, each an equal share of the area):
/// the lowest shares fill first. Integers only, so every machine gets the same level.
pub fn level_in(t: &[i64; HYPS], depth: i64) -> i64 {
    let k = HYPS as i64;
    // `filled` is the depth over the whole cell that fills up to `t[i]`.
    let mut filled = 0i64;
    for i in 0..HYPS - 1 {
        let wet = i as i64 + 1;
        let next = filled + wet * (t[i + 1] - t[i]) / k;
        if depth <= next {
            return t[i] + (depth - filled) * k / wet;
        }
        filled = next;
    }
    t[HYPS - 1] + (depth - filled)
}

/// The depth (micrometres over the whole cell) that fills a cell whose ground is `t` up to
/// `level`: the inverse of [`level_in`].
pub fn depth_in(t: &[i64; HYPS], level: i64) -> i64 {
    let k = HYPS as i64;
    if level <= t[0] {
        return 0;
    }
    let mut filled = 0i64;
    for i in 0..HYPS - 1 {
        let wet = i as i64 + 1;
        if level <= t[i + 1] {
            return filled + wet * (level - t[i]) / k;
        }
        filled += wet * (t[i + 1] - t[i]) / k;
    }
    filled + (level - t[HYPS - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_fill_the_lowest_share_first_and_invert() {
        // A quarter of the cell 2 m down, the rest flat at 0.
        let t = [-2_000_000, -2_000_000, 0, 0, 0, 0, 0, 0];
        assert_eq!(level_in(&t, 0), -2_000_000);
        // Half a metre over the whole cell fills the quarter 2 m deep.
        assert_eq!(level_in(&t, 500_000), 0);
        assert_eq!(level_in(&t, 250_000), -1_000_000);
        assert_eq!(level_in(&t, 600_000), 100_000);
        for level in [-2_000_000, -1_234_567, 0, 42, 3_000_000] {
            // Within the micrometres the integer divisions drop.
            let back = level_in(&t, depth_in(&t, level));
            assert!((back - level).abs() <= HYPS as i64, "{level} -> {back}");
        }
        let mut g = Grid::new(2, 2, 1, 2000, 1.0 / 60.0, false);
        let mut flat = [5i64; 16];
        g.set_ground_samples(0, &mut flat, 20_000);
        assert!(g.table(0).is_none());
        assert_eq!(g.ground[0], 5);
        let mut pit: Vec<i64> = (0..16).map(|k| if k < 4 { -2_000_000 } else { 0 }).collect();
        g.set_ground_samples(1, &mut pit, 20_000);
        assert_eq!(g.table(1), Some(&t));
        assert_eq!(g.vol_to_reach(1, 0), g.vol_of_um(500_000));
    }
    use crate::types::Types;

    fn water() -> Vec<Consts> {
        Types::builtin().consts(1.0 / 60.0)
    }

    fn total(g: &Grid) -> u64 {
        g.slots.iter().filter(|s| s.kind != EMPTY).map(|s| s.vol).sum()
    }

    #[test]
    fn a_column_spreads_and_keeps_its_volume() {
        let c = water();
        let mut g = Grid::new(40, 40, 1, 500, 1.0 / 60.0, false);
        let v = g.vol_of_um(2_000_000);
        assert_eq!(g.add(20 * 40 + 20, 0, v, &c), v);
        let jobs = Jobs::inline();
        for _ in 0..600 {
            g.step(&c, &jobs);
            assert_eq!(total(&g), v);
        }
        assert!(g.vol_in(20 * 40 + 25, 0) > 0, "spread five cells");
    }

    /// A 2D column collapse with momentum carried (PHY-13): the momentum that runs out from
    /// all sides meets again at the walls and in the middle, and must never pile water up
    /// above where it started (the advection tried in PHY-5 did). Inviscid, so nothing but
    /// the scheme holds it down.
    #[test]
    fn a_column_collapse_never_piles_up() {
        let mut c = water();
        c[0].keep_q16 = 65535;
        let n = 48;
        let mut g = Grid::new(n, n, 1, 100, 1.0 / 60.0, false);
        let start = 1_000_000;
        let v = g.vol_of_um(start);
        let mut put = 0;
        for z in 20..28 {
            for x in 23..31 {
                put += g.add(z * n + x, 0, v, &c);
            }
        }
        let jobs = Jobs::inline();
        for _ in 0..20_000 {
            g.step(&c, &jobs);
            let top = (0..g.cells())
                .map(|i| g.depth_um(g.vol_in(i, 0)))
                .max()
                .unwrap_or(0);
            assert!(top <= start, "piled up to {top} um");
            assert_eq!(total(&g), put);
        }
    }

    /// A pour into small cells over deep water (0.25 m cells, 1/60 s, 240 litres into one
    /// cell): waves faster than half a cell a step grew without end, to tens of metres. With
    /// the deep limit they stay under the pour's own height and die away; volume exact. At
    /// 2.5 m, under the limit, nothing changes.
    #[test]
    fn a_pour_on_deep_water_in_small_cells_stays_bounded() {
        let c = water();
        let (n, cell_mm, dt) = (32, 250, 1.0 / 60.0);
        // (0.5 x cell / dt)^2 / g, within the f32 step's rounding.
        assert!((deep_um(cell_mm, dt) - 5_733_945).abs() < 2_000);
        assert!((deep_um(4000, 4.0 / 60.0) - 91_743_119).abs() < 20_000);
        for depth in [2_500_000i64, 8_000_000, 14_000_000] {
            let mut g = Grid::new(n, n, 1, cell_mm, dt, false);
            let v = g.vol_of_um(depth);
            for i in 0..n * n {
                g.add(i, 0, v, &c);
            }
            g.add(16 * n + 16, 0, 240_000, &c);
            let put = total(&g);
            let jobs = Jobs::inline();
            let mut worst = 0;
            for _ in 0..300 {
                g.step(&c, &jobs);
                let dev = (0..g.cells())
                    .map(|i| (g.depth_um(g.vol_in(i, 0)) - depth).abs())
                    .max()
                    .unwrap_or(0);
                worst = worst.max(dev);
            }
            assert_eq!(total(&g), put);
            // The pour stands 3.84 m in its cell before the first step.
            assert!(worst < 3_000_000, "{depth} um deep: waves of {worst} um");
        }
    }

    /// A coarse cell whose ground is not there yet is a wall (`WALL_UM`). Water already
    /// flowing into a cell that then turns into one was pulled back by its depth times a
    /// thousand kilometres of head, past what an i64 holds, and taking that pull's size
    /// panicked in a debug build. Here 8 m cells step every 4 ticks: 20 m of water runs onto
    /// a dry row, the row turns into a wall, and the next steps must take nothing into it.
    #[test]
    fn water_flowing_into_a_cell_that_turns_to_wall_stops() {
        let c = water();
        let n = 32;
        let mut g = Grid::new(n, n, 1, 8_000, 4.0 / 60.0, false);
        let v = g.vol_of_um(20_000_000);
        for i in 6 * n..n * n {
            g.add(i, 0, v, &c);
        }
        let jobs = Jobs::inline();
        for _ in 0..2 {
            g.step(&c, &jobs);
        }
        for x in 0..n {
            g.wall(5 * n + x);
        }
        let put = total(&g);
        let held: u64 = (0..5 * n).map(|i| g.vol_in(i, 0)).sum();
        for _ in 0..50 {
            g.step(&c, &jobs);
        }
        assert_eq!(total(&g), put);
        assert!(
            (5 * n..6 * n).all(|i| g.vol_in(i, 0) == 0),
            "water entered the wall"
        );
        let beyond: u64 = (0..5 * n).map(|i| g.vol_in(i, 0)).sum();
        assert!(beyond <= held, "water crossed the wall");
    }

    /// A pull clamped to the i64 range: taking its size must not overflow there.
    #[test]
    fn a_pull_at_the_i64_limit_is_safe() {
        // 8 m cells every 4 ticks pull 0.73 cm3/2^24 per um^2; 20 m against a wall's head.
        let k = 803_000_000_000;
        let old = 1 << 40;
        assert_eq!(flow(old, 20_000_000, -WALL_UM, 1 << 16, k, 10, 0), 0);
        assert_eq!(flow(old, 20_000_000, -WALL_UM, 1 << 16, k, 10, 5), 0);
        assert_eq!(flow(0, 20_000_000, -WALL_UM, 1 << 16, k, 10, 5), 0);
        assert_eq!(flow(0, 20_000_000, WALL_UM, 1 << 16, k, 10, 5), i64::MAX as u64);
    }

    #[test]
    fn open_edges_lose_exactly_what_is_reported() {
        let c = water();
        let mut g = Grid::new(8, 8, 1, 500, 1.0 / 60.0, true);
        let v = g.vol_of_um(1_000_000);
        for cell in 0..64 {
            g.add(cell, 0, v, &c);
        }
        let jobs = Jobs::inline();
        let mut left = 0;
        for _ in 0..200 {
            left += g.step(&c, &jobs).left.iter().map(|x| x.1).sum::<u64>();
            assert_eq!(total(&g) + left, 64 * v);
        }
        assert!(left > 0);
    }

    #[test]
    fn sleep_gives_the_same_bytes_as_stepping_everything() {
        let c = water();
        let make = || {
            // A V-shaped valley across three chunks; a column dropped on one side.
            let mut g = Grid::new(70, 40, 1, 500, 1.0 / 60.0, false);
            for x in 0..70 {
                for z in 0..40 {
                    g.ground[z * 70 + x] = (x as i64 - 35).abs() * 20_000;
                }
            }
            let v = g.vol_of_um(40_000_000);
            g.add(10 * 70 + 30, 0, v, &c);
            g
        };
        let (mut a, mut b) = (make(), make());
        b.always_awake = true;
        let jobs = Jobs::inline();
        for t in 0..2500 {
            a.step(&c, &jobs);
            b.step(&c, &jobs);
            assert!(
                a.slots == b.slots && a.out == b.out && a.carry == b.carry,
                "differs at step {t}"
            );
        }
    }

    #[test]
    fn a_settled_pool_falls_asleep() {
        let c = water();
        let mut g = Grid::new(16, 16, 1, 500, 1.0 / 60.0, false);
        let v = g.vol_of_um(10_000_000);
        g.add(8 * 16 + 8, 0, v, &c);
        let jobs = Jobs::inline();
        let mut t = 0;
        while g.awake.iter().any(|w| *w) {
            g.step(&c, &jobs);
            t += 1;
            assert!(t < 20_000, "still awake after {t} steps");
        }
        assert_eq!(total(&g), v);
        let hs: Vec<i64> = (0..g.cells()).map(|i| g.surface_um(i)).collect();
        let spread = hs.iter().max().copied().unwrap_or(0) - hs.iter().min().copied().unwrap_or(0);
        println!("asleep after {t} steps, surface spread {spread} um");
        // Each face may stop within `still_um`, so the bound grows with the pool's width.
        let bound = 2 * 16 * g.still_um;
        assert!(spread <= bound, "level to {bound} um, got {spread} um");
    }

    #[test]
    fn shares_hand_out_every_dissolved_cm3() {
        let mut r: u64 = 99;
        let mut next = |m: u64| {
            r = r
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (r >> 33) % m
        };
        for _ in 0..10_000 {
            let vol = 1 + next(100_000);
            let m: [u64; 4] = std::array::from_fn(|_| next(vol / 3 + 1));
            let dis = [next(1 << 40), next(50)];
            let rem = [next(1 << 32) as u32, next(1 << 32) as u32];
            let (sh, owed) = shares(vol, m, dis, rem);
            for p in 0..MAX_SOLUTES {
                let sent: u64 = sh.iter().map(|f| f[p]).sum();
                assert!(sent <= dis[p]);
                for d in 0..4 {
                    assert!(m[d] > 0 || sh[d][p] == 0, "a still face sends nothing");
                }
                if m.iter().sum::<u64>() >= vol {
                    assert_eq!((sent, owed[p]), (dis[p], 0), "a slot that empties sends it all");
                }
            }
        }
        // A trace of 1 cm3 in 10,000 moving 10 cm3 a step leaves after about 1,000 steps (the
        // owed part rounds down), not never.
        let (mut dis, mut rem, mut steps) = ([1u64, 0], [0u32; 2], 0);
        while dis[0] > 0 {
            let (sh, owed) = shares(10_000, [10, 0, 0, 0], dis, rem);
            dis[0] -= sh[0][0];
            rem = owed;
            steps += 1;
        }
        assert!((1000..=1001).contains(&steps), "{steps}");
    }

    #[test]
    fn dye_joins_water_that_reaches_it_and_goes_with_it() {
        let t = Types::parse(
            r#"{"format":1,"types":[{"name":"water","density":1000},
            {"name":"dye","density":1100,"dissolves_in":["water"]}]}"#,
        )
        .unwrap();
        let c = t.consts(1.0 / 60.0);
        let mut g = Grid::new(24, 1, 2, 250, 1.0 / 60.0, false);
        let jobs = Jobs::with_threads(1);
        g.add(20, 1, 5_000, &c);
        assert_eq!(g.slots[40].kind, 1, "dye on a dry cell is its own layer");
        g.add(0, 0, g.vol_of_um(400_000), &c);
        let amounts = |g: &Grid| -> (u64, u64) {
            (0..24)
                .map(|i| (g.amount(i, 0, &c), g.amount(i, 1, &c)))
                .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
        };
        let start = amounts(&g);
        for _ in 0..3000 {
            g.step(&c, &jobs);
            assert_eq!(amounts(&g), start);
        }
        assert!(g.slots.iter().all(|s| s.kind != 1), "the water took the dye in");
        // Twelve cells back towards where the water came from. (Before PHY-13 the two pipes
        // of a face sloshing against each other spread it to the far end; one net flow mixes
        // less.)
        let far = g.amount(8, 1, &c);
        assert!(far > 0, "and carried some back upstream");
        // Taking water takes its dye in proportion; taking dye takes it out of the water.
        let cell = 10;
        let (w, d) = (g.amount(cell, 0, &c), g.amount(cell, 1, &c));
        let half = g.take(cell, 0, w / 2, &c);
        assert_eq!(half.with[0].0, 1);
        assert!(half.with[0].1 * 2 <= d + 1 && half.with[0].1 * 2 + 2 >= d - 1);
        let rest = g.take(cell, 1, u64::MAX, &c);
        assert_eq!(rest.got, d - half.with[0].1);
        assert_eq!(g.amount(cell, 1, &c), 0);
    }
}
