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
//! `Jobs` by bands of 32 cell rows in any order and give the same bytes on any thread
//! count:
//! - A: each slot's outflow per face grows with the head difference, is damped by the type's
//!   viscosity and cut so the slot never sends more than it holds;
//! - B: each cell takes off what it sends and adds what its neighbours send it.
//!
//! What a face moves leaves one cell and enters another in the same integer, so the total
//! never changes except through open edges (counted by the caller) and explicit edits.
//!
//! Sleep: chunks of 32 x 32 cells whose outflows are all zero and whose cells and neighbours
//! did not change are skipped. Stepping them would give the same result (see `rest` below),
//! so sleep never changes a hash; `always_awake` lets tests prove it.

// A face number `d` indexes several parallel tables at once (`DIRS`, `BACK`, a slot's four
// flows and carries), as a C loop would; iterators over one of them would hide the others.
#![allow(clippy::needless_range_loop)]

use crate::types::Consts;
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
    /// Per chunk: step it next time.
    pub awake: Vec<bool>,
    /// Per chunk: changed since it was last encoded.
    pub dirty: Vec<bool>,
    /// Tests only: step every chunk.
    pub always_awake: bool,
    /// Micrometres of depth per cm3, as a 32-bit fraction (cell area dependent).
    um_q32: u64,
    /// Flow gained per step per (micrometre of depth x micrometre of head difference), in
    /// 1/16777216 cm3 with a 40-bit fraction.
    k_q40: i64,
    /// Head differences up to this count as level (see [`STILL_UM`]).
    pub still_um: i64,
}

/// What a step did, for the ledger and for budgets.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct StepReport {
    /// Cubic centimetres that left through open edges, by type id.
    pub left: Vec<(u8, u64)>,
    /// Chunks stepped.
    pub chunks: usize,
}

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
            awake: vec![false; chunks],
            dirty: vec![false; chunks],
            always_awake: false,
            um_q32,
            k_q40: (libm::round(k) as i64).max(1),
            still_um: STILL_UM.max(2 * (um_q32 >> 32) as i64 + 2),
        }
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

    /// Ground plus every layer, micrometres.
    pub fn surface_um(&self, cell: usize) -> i64 {
        self.ground[cell]
            + self
                .cell_slots(cell)
                .iter()
                .filter(|s| s.kind != EMPTY)
                .map(|s| self.depth_um(s.vol))
                .sum::<i64>()
    }

    pub fn wake_cell(&mut self, cell: usize) {
        let c = self.chunk_of(cell);
        self.awake[c] = true;
        self.dirty[c] = true;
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
        let base = cell * self.layers;
        let layers = self.layers;
        let cs = &mut self.slots[base..base + layers];
        let os = &mut self.out[base..base + layers];
        let rs = &mut self.carry[base..base + layers];
        let at = match cs.iter().position(|s| s.kind == kind) {
            Some(i) => i,
            None => match cs.iter().position(|s| s.kind == EMPTY) {
                Some(i) => {
                    cs[i] = Slot { kind, vol: 0 };
                    os[i] = [0; 4];
                    rs[i] = [0; 4];
                    i
                }
                None => return 0,
            },
        };
        let room = u64::MAX - cs[at].vol;
        let put = vol.min(room);
        cs[at].vol += put;
        sort_cell(cs, os, rs, consts);
        self.wake_cell(cell);
        put
    }

    /// Takes up to `vol` cm3 of `kind` from a cell; returns what was taken.
    pub fn take(&mut self, cell: usize, kind: u8, vol: u64, consts: &[Consts]) -> u64 {
        let base = cell * self.layers;
        let layers = self.layers;
        let cs = &mut self.slots[base..base + layers];
        let os = &mut self.out[base..base + layers];
        let rs = &mut self.carry[base..base + layers];
        let Some(i) = cs.iter().position(|s| s.kind == kind) else {
            return 0;
        };
        let got = vol.min(cs[i].vol);
        cs[i].vol -= got;
        if cs[i].vol == 0 {
            cs[i] = Slot::NONE;
            os[i] = [0; 4];
            rs[i] = [0; 4];
        }
        sort_cell(cs, os, rs, consts);
        if got > 0 {
            self.wake_cell(cell);
        }
        got
    }

    /// One step. `consts` are the field's type constants.
    pub fn step(&mut self, consts: &[Consts], jobs: &Jobs) -> StepReport {
        let ncx = self.chunks_x();
        let ncz = self.nz.div_ceil(CHUNK);
        let awake: Vec<bool> = if self.always_awake {
            vec![true; self.awake.len()]
        } else {
            self.awake.clone()
        };
        let set_a = dilate(&awake, ncx, ncz);
        let set_b = dilate(&set_a, ncx, ncz);
        let band = CHUNK * self.nx;
        let cells = self.cells();
        let mut report = StepReport {
            chunks: set_a.iter().filter(|a| **a).count(),
            ..StepReport::default()
        };
        if report.chunks == 0 {
            return report;
        }
        // Pass A: outflows of the cells of chunks in set A, band by band, from the old state.
        let me = &*self;
        let bands_a: Vec<Option<(Vec<[u64; 4]>, bool)>> = jobs.map_chunks(cells, band, |range| {
            let bz = range.start / band;
            if !(0..ncx).any(|cx| set_a[bz * ncx + cx]) {
                return None;
            }
            let mut outs = me.out[range.start * me.layers..range.end * me.layers].to_vec();
            let mut new_kind = false;
            me.each_cell(&range, bz, &set_a, |cell, x, z| {
                let local = (cell - range.start) * me.layers;
                new_kind |= me.outflow(cell, x, z, consts, &mut outs[local..local + me.layers]);
            });
            Some((outs, new_kind))
        });
        let mut new_kind = false;
        for (bz, b) in bands_a.into_iter().enumerate() {
            if let Some((outs, nk)) = b {
                let start = bz * band * self.layers;
                self.out[start..start + outs.len()].copy_from_slice(&outs);
                new_kind |= nk;
            }
        }
        // A type that would enter a cell with no slot for it: the first free slots go to the
        // lowest type ids, the rest is refused (in cell order, so the result is the same on
        // any thread count). Only at the fronts of a type entering new cells.
        if new_kind {
            self.refuse_new_kinds(&set_b);
        }
        // Open edges: what leaves the field.
        if self.open {
            report.left = self.edge_losses(&set_a);
        }
        // Pass B: every cell of set B takes off what it sends and adds what it receives.
        let me = &*self;
        type Band = (Vec<Slot>, Vec<[u64; 4]>, Vec<[u32; 4]>, Vec<bool>);
        let bands_b: Vec<Option<Band>> = jobs.map_chunks(cells, band, |range| {
            let bz = range.start / band;
            if !(0..ncx).any(|cx| set_b[bz * ncx + cx]) {
                return None;
            }
            let n = range.len() * me.layers;
            let start = range.start * me.layers;
            let mut slots = me.slots[start..start + n].to_vec();
            let mut outs = me.out[start..start + n].to_vec();
            let mut cars = me.carry[start..start + n].to_vec();
            let mut busy = vec![false; ncx];
            me.each_cell(&range, bz, &set_b, |cell, x, z| {
                let local = (cell - range.start) * me.layers;
                let cs = &mut slots[local..local + me.layers];
                let os = &mut outs[local..local + me.layers];
                let rs = &mut cars[local..local + me.layers];
                if me.settle(cell, (x, z), consts, cs, os, rs) {
                    busy[x / CHUNK] = true;
                }
            });
            Some((slots, outs, cars, busy))
        });
        let mut next_awake = vec![false; awake.len()];
        for (bz, b) in bands_b.into_iter().enumerate() {
            if let Some((slots, outs, cars, busy)) = b {
                let start = bz * band * self.layers;
                self.slots[start..start + slots.len()].copy_from_slice(&slots);
                self.out[start..start + outs.len()].copy_from_slice(&outs);
                self.carry[start..start + cars.len()].copy_from_slice(&cars);
                for (cx, b) in busy.into_iter().enumerate() {
                    if b {
                        next_awake[bz * ncx + cx] = true;
                        self.dirty[bz * ncx + cx] = true;
                    }
                }
            }
        }
        self.awake = next_awake;
        report
    }

    /// Head of type `kind` in `cell`, micrometres: the top of its layer (or where it would
    /// lie) plus the lighter layers above weighted by their density over its own.
    fn head(&self, cell: usize, kind: u8, consts: &[Consts]) -> i64 {
        let me = consts[kind as usize];
        let mut h = self.ground[cell];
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

    /// Whether `cell` can take `kind` this step: it holds it, or has a free slot (then `true`
    /// in the second place: a new type arrives).
    fn accepts(&self, cell: usize, kind: u8) -> (bool, bool) {
        let s = self.cell_slots(cell);
        if s.iter().any(|x| x.kind == kind) {
            (true, false)
        } else if s.iter().any(|x| x.kind == EMPTY) {
            (true, true)
        } else {
            (false, false)
        }
    }

    /// Calls `f(cell, x, z)` for every cell of the band of rows `range` (band `bz`) whose
    /// chunk is in `set`, row by row; sleeping chunks are skipped a chunk at a time.
    fn each_cell(
        &self,
        range: &std::ops::Range<usize>,
        bz: usize,
        set: &[bool],
        mut f: impl FnMut(usize, usize, usize),
    ) {
        let ncx = self.chunks_x();
        let (z0, z1) = (range.start / self.nx, range.end / self.nx);
        for z in z0..z1 {
            for cx in 0..ncx {
                if !set[bz * ncx + cx] {
                    continue;
                }
                for x in cx * CHUNK..((cx + 1) * CHUNK).min(self.nx) {
                    f(z * self.nx + x, x, z);
                }
            }
        }
    }

    fn neighbour(&self, cell: usize, d: usize) -> Option<usize> {
        self.nb(cell, cell % self.nx, cell / self.nx, d)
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
    fn outflow(&self, cell: usize, x: usize, z: usize, consts: &[Consts], outs: &mut [[u64; 4]]) -> bool {
        let mut new_kind = false;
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
            let mut o = outs[si];
            for d in 0..4 {
                let there = match self.nb(cell, x, z, d) {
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
                // The pipe's water is that of the higher side (upwind), so a front running onto
                // a dry bed is pushed by its whole depth rather than half of it.
                let face = match self.nb(cell, x, z, d) {
                    Some(_) if here >= there => depth,
                    Some(n) => self.depth_um(self.vol_in(n, s.kind)),
                    None => depth,
                };
                let old = o[d];
                o[d] = flow(old, face, here - there, c.keep_q16, self.k_q40, self.still_um);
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

    /// Zeroes flows of types into cells that have no room for them (see `step`).
    fn refuse_new_kinds(&mut self, set_b: &[bool]) {
        for cell in 0..self.cells() {
            if !set_b[self.chunk_of(cell)] {
                continue;
            }
            let free = self.cell_slots(cell).iter().filter(|s| s.kind == EMPTY).count();
            // Incoming types this cell does not hold, lowest id first.
            let mut incoming: Vec<u8> = Vec::new();
            for d in 0..4 {
                let Some(n) = self.neighbour(cell, d) else {
                    continue;
                };
                for (si, s) in self.cell_slots(n).iter().enumerate() {
                    let k = n * self.layers + si;
                    if s.kind != EMPTY
                        && moved(self.out[k][BACK[d]], self.carry[k][BACK[d]]) > 0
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
                let Some(n) = self.neighbour(cell, d) else {
                    continue;
                };
                for si in 0..self.layers {
                    let k = self.slots[n * self.layers + si].kind;
                    if refused.contains(&k) {
                        self.out[n * self.layers + si][BACK[d]] = 0;
                    }
                }
            }
        }
    }

    /// What leaves through open edges this step, by type.
    fn edge_losses(&self, set_a: &[bool]) -> Vec<(u8, u64)> {
        let mut left: Vec<(u8, u64)> = Vec::new();
        for cell in 0..self.cells() {
            let (x, z) = (cell % self.nx, cell / self.nx);
            if (x != 0 && x + 1 != self.nx && z != 0 && z + 1 != self.nz) || !set_a[self.chunk_of(cell)] {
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
                let gone: u64 = (0..4)
                    .filter(|d| self.neighbour(cell, *d).is_none())
                    .map(|d| moved(o[d], rs[d]))
                    .sum();
                if gone == 0 {
                    continue;
                }
                match left.iter_mut().find(|(k, _)| *k == s.kind) {
                    Some(e) => e.1 += gone,
                    None => left.push((s.kind, gone)),
                }
            }
        }
        left.sort_unstable();
        left
    }

    /// Pass B for one cell: its slots after sending and receiving. Returns whether anything
    /// in it changed or still flows (it stays awake).
    fn settle(
        &self,
        cell: usize,
        (x, z): (usize, usize),
        consts: &[Consts],
        cs: &mut [Slot],
        os: &mut [[u64; 4]],
        rs: &mut [[u32; 4]],
    ) -> bool {
        // A copy on the stack (at most four slots): this runs for every awake cell.
        let mut before = [Slot::NONE; MAX_LAYERS];
        before[..cs.len()].copy_from_slice(cs);
        for ((s, o), r) in cs.iter_mut().zip(os.iter()).zip(rs.iter_mut()) {
            if s.kind == EMPTY {
                continue;
            }
            let mut sent = 0;
            for d in 0..4 {
                sent += moved(o[d], r[d]);
                // What is left of this cm3 waits for the next step; a stopped face owes none.
                r[d] = if o[d] == 0 {
                    0
                } else {
                    ((o[d] + u64::from(r[d])) & ((1 << OUT_SHIFT) - 1)) as u32
                };
            }
            s.vol -= sent.min(s.vol);
        }
        for d in 0..4 {
            let Some(n) = self.nb(cell, x, z, d) else {
                continue;
            };
            for (si, s) in self.cell_slots(n).iter().enumerate() {
                if s.kind == EMPTY {
                    continue;
                }
                let k = n * self.layers + si;
                let got = moved(self.out[k][BACK[d]], self.carry[k][BACK[d]]);
                if got == 0 {
                    continue;
                }
                match cs.iter().position(|x| x.kind == s.kind) {
                    Some(i) => cs[i].vol += got,
                    None => {
                        // Room was checked in pass A and `refuse_new_kinds`.
                        if let Some(i) = cs.iter().position(|x| x.kind == EMPTY) {
                            cs[i] = Slot {
                                kind: s.kind,
                                vol: got,
                            };
                            os[i] = [0; 4];
                            rs[i] = [0; 4];
                        }
                    }
                }
            }
        }
        for ((s, o), r) in cs.iter_mut().zip(os.iter_mut()).zip(rs.iter_mut()) {
            if s.kind != EMPTY && s.vol == 0 {
                *s = Slot::NONE;
                *o = [0; 4];
                *r = [0; 4];
            }
        }
        sort_cell(cs, os, rs, consts);
        cs != &before[..cs.len()] || os.iter().any(|o| o.iter().any(|f| *f != 0))
    }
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
/// This is the rule that makes sleep exact: a face whose result was 0 with the same depths
/// gives 0 again, since a zero flow only grows by a positive pull, which would have made the
/// earlier result positive too.
fn flow(old: u64, depth: i64, dh: i64, keep_q16: u64, k_q40: i64, still_um: i64) -> u64 {
    let pull = (i128::from(k_q40) * i128::from(depth) * i128::from(dh)) >> 40;
    let pull = pull.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
    let damped = ((u128::from(old) * u128::from(keep_q16)) >> 16) as i64;
    if dh.abs() <= still_um || pull == 0 {
        return (damped / 2) as u64;
    }
    let kept = if old < 1 << OUT_SHIFT { old as i64 } else { damped };
    kept.saturating_add(pull).max(0) as u64
}

/// Keeps a cell's slots densest first, empty slots last (insertion sort of at most four).
fn sort_cell(cs: &mut [Slot], os: &mut [[u64; 4]], rs: &mut [[u32; 4]], consts: &[Consts]) {
    let key = |s: &Slot| {
        if s.kind == EMPTY {
            u16::MAX
        } else {
            u16::from(consts[s.kind as usize].rank)
        }
    };
    for i in 1..cs.len() {
        let mut j = i;
        while j > 0 && key(&cs[j - 1]) > key(&cs[j]) {
            cs.swap(j - 1, j);
            os.swap(j - 1, j);
            rs.swap(j - 1, j);
            j -= 1;
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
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
}
