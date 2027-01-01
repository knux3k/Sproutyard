//! Airborne quantities (package PHY-12, decision 0484): smoke, spores, a heavy gas, a
//! greenhouse gas. A field with `FluidAir` keeps, per coarse cell, the column total of up to
//! four gas types (`phase: "gas"` in its types file), in cubic centimetres like its liquids.
//! Each step moves them with the wind (the weather's per-cell wind when the weather module
//! is in, else the global `Wind`), spreads them by diffusion and lets a heavy gas drift down
//! slopes of the ground (or of the liquid on it). Not an atmosphere: no pressure, no
//! temperature, no layers.
//!
//! The step is integer and upwind: each cell sends a fixed-point share of what it holds
//! through each face, the shares together never more than all of it, and each cell then
//! takes what its neighbours sent it. Every amount sent is received once, so the total is
//! exact; at an open edge what leaves is counted removed.
//!
//! Ownership: `Air` owns its amounts (one `Vec<u64>` per gas, cell order, like a C array of
//! `uint64_t[cells]`) and its scratch; the step borrows the winds and heights the caller
//! read, so the step itself never touches the world.

use crate::codec;
use crate::grid::{CHUNK, WALL_UM};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::shared_text::SharedText;

/// Fixed-point one for shares (16 fraction bits).
const ONE: u64 = 1 << 16;

/// Gases carried by a field: on the field's entity, beside its `FluidField`.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct FluidAir {
    /// Gas types it carries, by name, up to four (empty: every gas of the types file).
    pub gases: Vec<String>,
    /// Saved state: one string per chunk of 32 x 32 cells that holds any gas,
    /// `"<chunk>:<base64>"` (per cell of the chunk the amount of each gas, LEB128).
    pub chunks: Vec<SharedText>,
}

/// One gas's constants for a step.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GasConsts {
    /// Diffusion share per face, fixed point.
    pub diffuse: u64,
    /// Settling speed times the step over the cell side, fixed point (per unit slope).
    pub settle: u64,
}

/// The working state of a field's gases.
pub(crate) struct Air {
    pub nx: usize,
    pub nz: usize,
    pub cell_mm: u32,
    /// Type ids (into `Types::gases`) of the gases held, column order.
    pub kinds: Vec<usize>,
    /// Per gas, per cell: cubic centimetres in the column.
    pub amt: Vec<Vec<u64>>,
    /// Per chunk: changed since its string was last written.
    pub dirty: Vec<bool>,
    /// Chunk strings as last written.
    pub encoded: Vec<Option<SharedText>>,
    /// Scratch: per cell what goes through each face (+x, -x, +z, -z).
    out: Vec<[u64; 4]>,
}

/// Face directions: +x, -x, +z, -z.
const DIRS: [(i64, i64); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

impl Air {
    pub fn new(nx: usize, nz: usize, cell_mm: u32, kinds: Vec<usize>) -> Air {
        let cells = nx * nz;
        let chunks = nx.div_ceil(CHUNK) * nz.div_ceil(CHUNK);
        Air {
            nx,
            nz,
            cell_mm,
            amt: vec![vec![0; cells]; kinds.len()],
            kinds,
            dirty: vec![false; chunks],
            encoded: vec![None; chunks],
            out: vec![[0; 4]; cells],
        }
    }

    pub fn cells(&self) -> usize {
        self.nx * self.nz
    }

    /// The column index of gas type `kind`, when this air holds it.
    pub fn slot(&self, kind: usize) -> Option<usize> {
        self.kinds.iter().position(|k| *k == kind)
    }

    fn chunk_of(&self, cell: usize) -> usize {
        (cell / self.nx / CHUNK) * self.nx.div_ceil(CHUNK) + (cell % self.nx) / CHUNK
    }

    pub fn mark(&mut self, cell: usize) {
        let c = self.chunk_of(cell);
        self.dirty[c] = true;
    }

    /// Total of gas `g` (column index).
    pub fn stored(&self, g: usize) -> u64 {
        self.amt[g].iter().sum()
    }

    /// Whether any cell holds any gas.
    pub fn any(&self) -> bool {
        self.amt.iter().any(|a| a.iter().any(|v| *v > 0))
    }

    /// Adds `vol` of gas `g` spread evenly over `cells` (the remainder to the first ones).
    pub fn add(&mut self, g: usize, cells: &[usize], vol: u64) -> u64 {
        if cells.is_empty() {
            return 0;
        }
        let n = cells.len() as u64;
        for (i, &c) in cells.iter().enumerate() {
            let v = vol / n + u64::from((i as u64) < vol % n);
            self.amt[g][c] += v;
            self.mark(c);
        }
        vol
    }

    /// Takes up to `vol` (`None`: all) of gas `g` from `cells`, in proportion to what each
    /// holds; returns what was taken.
    pub fn take(&mut self, g: usize, cells: &[usize], vol: Option<u64>) -> u64 {
        let have: u64 = cells.iter().map(|c| self.amt[g][*c]).sum();
        let want = vol.map_or(have, |v| v.min(have));
        if want == 0 {
            return 0;
        }
        let mut got = 0;
        for &c in cells {
            let a = self.amt[g][c];
            let t = (u128::from(a) * u128::from(want) / u128::from(have)) as u64;
            self.amt[g][c] -= t;
            got += t;
            self.mark(c);
        }
        // What the floors left, from the first cells that still hold some.
        for &c in cells {
            if got == want {
                break;
            }
            let t = (want - got).min(self.amt[g][c]);
            self.amt[g][c] -= t;
            got += t;
        }
        got
    }

    /// One step: `wind` per cell in m/s (X, Z) and `height` per cell in micrometres (ground
    /// or liquid surface; [`WALL_UM`] or above is a wall gas does not enter), `dt` seconds.
    /// `open`: gas leaves at the field's edges; what left is added to `left` per gas. Bands
    /// of rows run on `jobs`: the first pass only reads the amounts and writes each cell's
    /// own sends, the second only reads the sends and writes each cell's own amount, so
    /// the result is the same on any number of threads.
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        wind: &[[f32; 2]],
        height: &[i64],
        consts: &[GasConsts],
        dt: f32,
        open: bool,
        left: &mut [u64],
        jobs: &engine_jobs::Jobs,
    ) {
        let (nx, nz) = (self.nx, self.nz);
        let l = self.cell_mm as f32 / 1000.0;
        let band = nx * CHUNK;
        let cell_um = u64::from(self.cell_mm) * 1000;
        for (g, gc) in consts.iter().enumerate() {
            let amt = &self.amt[g];
            jobs.for_each_chunk_mut(&mut self.out, band, |bi, outs| {
                for (i, out) in outs.iter_mut().enumerate() {
                    let c = bi * band + i;
                    *out = sends(c, amt[c], nx, nz, wind[c], height, gc, dt, l, open, cell_um);
                }
            });
            let out = &self.out;
            jobs.for_each_chunk_mut(&mut self.amt[g], band, |bi, amts| {
                for (i, a) in amts.iter_mut().enumerate() {
                    let c = bi * band + i;
                    let (x, z) = (c % nx, c / nx);
                    let sent: u64 = out[c].iter().sum();
                    let mut got = 0;
                    if x + 1 < nx {
                        got += out[c + 1][1];
                    }
                    if x > 0 {
                        got += out[c - 1][0];
                    }
                    if z + 1 < nz {
                        got += out[c + nx][3];
                    }
                    if z > 0 {
                        got += out[c - nx][2];
                    }
                    *a = *a - sent + got;
                }
            });
            // What crossed the edge left.
            for x in 0..nx {
                left[g] += out[x][3] + out[(nz - 1) * nx + x][2];
            }
            for z in 0..nz {
                left[g] += out[z * nx][1] + out[z * nx + nx - 1][0];
            }
            // A chunk any of whose cells sent anything changed, and so did the chunks beside it
            // (they took it): marked per chunk, stopping at its first sending cell.
            let (ncx, ncz) = (nx.div_ceil(CHUNK), nz.div_ceil(CHUNK));
            for cz in 0..ncz {
                for cx in 0..ncx {
                    let rows = cz * CHUNK..((cz + 1) * CHUNK).min(nz);
                    let sent = rows
                        .flat_map(|z| (cx * CHUNK..((cx + 1) * CHUNK).min(nx)).map(move |x| z * nx + x))
                        .any(|c| out[c] != [0; 4]);
                    if sent {
                        for (dx, dz) in [(0i64, 0i64), (1, 0), (-1, 0), (0, 1), (0, -1)] {
                            let (x, z) = (cx as i64 + dx, cz as i64 + dz);
                            if x >= 0 && z >= 0 && (x as usize) < ncx && (z as usize) < ncz {
                                self.dirty[z as usize * ncx + x as usize] = true;
                            }
                        }
                    }
                }
            }
        }
    }

    /// The text of chunk `c`, or `None` when it holds no gas.
    fn encode(&self, c: usize) -> Option<String> {
        let ncx = self.nx.div_ceil(CHUNK);
        let (x0, z0) = ((c % ncx) * CHUNK, (c / ncx) * CHUNK);
        let (x1, z1) = ((x0 + CHUNK).min(self.nx), (z0 + CHUNK).min(self.nz));
        let mut bytes = Vec::new();
        let mut any = false;
        for z in z0..z1 {
            for x in x0..x1 {
                for a in &self.amt {
                    let v = a[z * self.nx + x];
                    any |= v > 0;
                    codec::put(&mut bytes, v);
                }
            }
        }
        any.then(|| format!("{c}:{}", codec::base64(&bytes)))
    }

    /// Writes the strings of changed chunks; returns whether any string changed.
    pub fn encode_dirty(&mut self) -> bool {
        let mut changed = false;
        for c in 0..self.dirty.len() {
            if !std::mem::take(&mut self.dirty[c]) {
                continue;
            }
            let text = self.encode(c);
            if text.as_deref() != self.encoded[c].as_deref() {
                self.encoded[c] = text.map(SharedText::from);
                changed = true;
            }
        }
        changed
    }

    /// The saved strings, chunk order.
    pub fn strings(&self) -> Vec<SharedText> {
        self.encoded.iter().flatten().cloned().collect()
    }

    /// Reads chunk strings written by [`Air::encode`].
    pub fn decode(&mut self, texts: &[SharedText]) -> Result<(), String> {
        let ncx = self.nx.div_ceil(CHUNK);
        for text in texts {
            let (head, body) = text.split_once(':').ok_or("a gas chunk string has no `:`")?;
            let c: usize = head
                .parse()
                .map_err(|_| format!("gas chunk `{head}` is not a number"))?;
            if c >= self.dirty.len() {
                return Err(format!("gas chunk {c} is outside the field"));
            }
            let bytes = codec::unbase64(body).ok_or_else(|| format!("gas chunk {c} is not base64"))?;
            let (x0, z0) = ((c % ncx) * CHUNK, (c / ncx) * CHUNK);
            let (x1, z1) = ((x0 + CHUNK).min(self.nx), (z0 + CHUNK).min(self.nz));
            let mut at = 0;
            for z in z0..z1 {
                for x in x0..x1 {
                    for a in self.amt.iter_mut() {
                        a[z * self.nx + x] =
                            codec::get(&bytes, &mut at).ok_or_else(|| format!("gas chunk {c} ends early"))?;
                    }
                }
            }
            if at != bytes.len() {
                return Err(format!("gas chunk {c} has bytes left over"));
            }
            self.dirty[c] = true;
        }
        Ok(())
    }
}

/// What cell `c` holding `a` sends through each face (+x, -x, +z, -z) in one step.
#[allow(clippy::too_many_arguments)]
#[inline]
fn sends(
    c: usize,
    a: u64,
    nx: usize,
    nz: usize,
    w: [f32; 2],
    height: &[i64],
    gc: &GasConsts,
    dt: f32,
    l: f32,
    open: bool,
    cell_um: u64,
) -> [u64; 4] {
    if a == 0 || height[c] >= WALL_UM {
        return [0; 4];
    }
    let (x, z) = ((c % nx) as i64, (c / nx) as i64);
    // Upwind advection: the wind's component along a face carries that share.
    let adv = |v: f32| -> u64 { ((v * dt / l).clamp(0.0, 1.0) * ONE as f32) as u64 };
    let mut share = [adv(w[0]), adv(-w[0]), adv(w[1]), adv(-w[1])];
    for (d, s) in share.iter_mut().enumerate() {
        let (ox, oz) = (x + DIRS[d].0, z + DIRS[d].1);
        if ox < 0 || oz < 0 || ox as usize >= nx || oz as usize >= nz {
            // A closed edge holds it; at an open one what drifts and spreads out leaves.
            *s = if open { *s + gc.diffuse } else { 0 };
            continue;
        }
        let n = oz as usize * nx + ox as usize;
        if height[n] >= WALL_UM {
            *s = 0;
            continue;
        }
        *s += gc.diffuse;
        // A heavy gas slides toward lower ground at its settling speed on any slope of
        // 1 in 20 or more, slower on gentler ones.
        if gc.settle > 0 && height[n] < height[c] {
            let full = cell_um / 20;
            let drop = ((height[c] - height[n]) as u64).min(full);
            *s += gc.settle * drop / full.max(1);
        }
    }
    let total: u64 = share.iter().sum();
    if total > ONE {
        // Never more than all of it: scale every share down alike.
        for s in share.iter_mut() {
            *s = *s * ONE / total;
        }
    }
    share.map(|s| ((u128::from(a) * u128::from(s)) >> 16) as u64)
}

/// Constants of the gases `kinds` for a step of `dt` seconds over cells `cell_mm` wide.
pub(crate) fn consts(types: &crate::types::Types, kinds: &[usize], dt: f32, cell_mm: u32) -> Vec<GasConsts> {
    let l = f64::from(cell_mm) / 1000.0;
    let fx = |v: f64| (v.clamp(0.0, 1.0) * ONE as f64) as u64;
    kinds
        .iter()
        .map(|&k| {
            let t = &types.gases[k];
            GasConsts {
                // At most a fifth through each face, so diffusion alone never empties a cell.
                diffuse: fx((f64::from(t.diffusion) * f64::from(dt) / (l * l)).min(0.2)),
                settle: fx(f64::from(t.settle) * f64::from(dt) / l),
            }
        })
        .collect()
}
