//! Who stands near whom (package NAV-9, decision 0823): one shared lookup per crowd, rows
//! bucketed by a fixed cell of [`CELL`] metres in world space, so many questions a second
//! cost one sort and a few short scans instead of one pass over every row per question.
//!
//! The lookup is built only when asked, at most once between two changes of the rows (the
//! crowd's edit stamp), and is runtime: never saved, never in the state hash. Distances are
//! straight lines through space, so round ground needs nothing of its own.
//!
//! Ownership in C terms: [`NearIndex`] is a struct of two flat arrays owned by the crowd's
//! runtime (`CrowdRt`): `keys`, one `u64` per row (cell in the high bits, row in the low
//! ones, sorted), and `pos`, every row's world point. Questions borrow it read-only.

use super::{Row, RowStatus};
use crate::Surface;

/// Edge of a lookup cell in metres.
pub(super) const CELL: f32 = 2.0;
/// Bits of a key that hold the row (crowds hold at most 100,000 rows).
const ROW_BITS: u32 = 17;
/// Bits per cell axis in a key.
const AXIS_BITS: u32 = 15;
/// Questions answered at most per call.
pub(super) const MAX_ASKED: usize = 4_096;
/// Questions per job on the pool.
pub(super) const CHUNK: usize = 64;
/// Rows given back at most per question.
pub(super) const MAX_NEAR: u32 = 256;

/// The lookup of one crowd.
#[derive(Default)]
pub(super) struct NearIndex {
    /// The crowd's edit stamp it was built at; `None` before the first build.
    built: Option<u64>,
    /// Lowest and highest cell on each axis.
    lo: [i32; 3],
    hi: [i32; 3],
    /// (cell, row) packed and sorted: z, then y, then x, then row.
    keys: Vec<u64>,
    /// Every row's world point (unused for free and taken-out rows).
    pos: Vec<[f32; 3]>,
    /// Every row's cell (scratch of a build).
    cells: Vec<[i32; 3]>,
    /// The points again in the order of `keys`, so a scan reads memory in a line.
    sorted: Vec<[f32; 3]>,
    /// Rows in the lookup.
    member: Vec<bool>,
    /// The rows in the order of the last build's keys, the next build's starting order.
    order: Vec<u32>,
    /// Scratch of a build: rows already keyed.
    used: Vec<bool>,
}

fn cell_of(p: [f32; 3]) -> [i32; 3] {
    // `f32::floor` is a library call on the baseline x86-64 target (no SSE4.1) and showed up
    // as half of a build: a cast and one compare floor the same way (the cast saturates).
    let floor = |v: f32| {
        let x = v / CELL;
        let i = x as i32;
        if (i as f32) > x { i - 1 } else { i }
    };
    [floor(p[0]), floor(p[1]), floor(p[2])]
}

/// Sorts `keys` in place. Between two builds few rows change cell, so the keys come nearly in
/// order: an insertion sort then costs one pass and a few moves. Its moves are capped at eight
/// per key, past which (rows far from where they were) a full sort finishes the job. Either way
/// the result is the one sorted order; no buffer is allocated.
fn nearly_sorted(keys: &mut [u64]) {
    let mut budget = 8 * keys.len();
    for i in 1..keys.len() {
        let k = keys[i];
        let mut j = i;
        while j > 0 && keys[j - 1] > k {
            keys[j] = keys[j - 1];
            j -= 1;
            budget = budget.saturating_sub(1);
        }
        keys[j] = k;
        if budget == 0 {
            keys.sort_unstable();
            return;
        }
    }
}

impl NearIndex {
    /// Builds again unless it was built at `stamp`.
    pub fn refresh(&mut self, rows: &[Row], s: &Surface, stamp: u64) {
        if self.built == Some(stamp) {
            return;
        }
        self.built = Some(stamp);
        self.keys.clear();
        self.sorted.clear();
        self.pos.clear();
        self.cells.clear();
        self.member.clear();
        self.pos.reserve(rows.len());
        self.member.reserve(rows.len());
        let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
        let mut any = false;
        for r in rows {
            let inside = !matches!(r.status, RowStatus::Free | RowStatus::Out);
            let p = s.to_world(r.pos);
            let c = cell_of(p);
            self.pos.push(p);
            self.cells.push(c);
            self.member.push(inside);
            if inside {
                any = true;
                for k in 0..3 {
                    lo[k] = lo[k].min(c[k]);
                    hi[k] = hi[k].max(c[k]);
                }
            }
        }
        if !any {
            self.lo = [0; 3];
            self.hi = [-1; 3];
            self.order.clear();
            return;
        }
        // A crowd wider than 2^15 cells (131 km) on an axis shares cells at its far edge:
        // still correct, as every candidate's distance is tested.
        let span = (1i32 << AXIS_BITS) - 1;
        for k in 0..3 {
            hi[k] = hi[k].min(lo[k] + span);
        }
        self.lo = lo;
        self.hi = hi;
        // Rows walk a little between two builds, so the last build's order is nearly sorted,
        // and a sorted run costs the sort one pass. Keys are unique (the row is in them), so
        // the result is the same whatever order they went in.
        self.used.clear();
        self.used.resize(rows.len(), false);
        for &r in &self.order {
            let r = r as usize;
            if self.member.get(r).copied().unwrap_or(false) && !self.used[r] {
                self.used[r] = true;
                self.keys.push(self.key(self.cells[r], r as u32));
            }
        }
        for r in 0..rows.len() {
            if self.member[r] && !self.used[r] {
                self.keys.push(self.key(self.cells[r], r as u32));
            }
        }
        nearly_sorted(&mut self.keys);
        self.order.clear();
        self.order
            .extend(self.keys.iter().map(|&k| (k & ((1 << ROW_BITS) - 1)) as u32));
        let pos = &self.pos;
        self.sorted.clear();
        self.sorted.extend(
            self.keys
                .iter()
                .map(|&k| pos[(k & ((1 << ROW_BITS) - 1)) as usize]),
        );
    }

    fn key(&self, c: [i32; 3], row: u32) -> u64 {
        let axis = |k: usize| (c[k].clamp(self.lo[k], self.hi[k]) - self.lo[k]) as u64;
        (axis(2) << (2 * AXIS_BITS + ROW_BITS))
            | (axis(1) << (AXIS_BITS + ROW_BITS))
            | (axis(0) << ROW_BITS)
            | row as u64
    }

    /// Up to `max` rows within `radius` metres of row `i` (itself left out), nearest first,
    /// the lower row first at equal distance. Empty for a row not in the lookup. `scratch` is
    /// the caller's buffer, kept between questions so a question allocates only its answer.
    ///
    /// Rows of cells along z are visited from the row's own outward. Once `max` rows are found,
    /// the farthest of them bounds the search: the x and y ranges narrow, and the walk stops
    /// at the first row of cells farther than it. A dense crowd then reads a few cells.
    pub fn near(&self, i: u32, radius: f32, max: u32, scratch: &mut Vec<(f32, u32)>) -> Vec<u32> {
        let i = i as usize;
        if !self.member.get(i).copied().unwrap_or(false) || radius.is_nan() || radius < 0.0 || max == 0 {
            return Vec::new();
        }
        let p = self.pos[i];
        let max = max as usize;
        let order = |a: &(f32, u32), b: &(f32, u32)| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1));
        // Widened a little so float rounding of the square root never shrinks the search.
        let reach = |b2: f32| b2.sqrt() * (1.0 + 1e-5) + 1e-6;
        let found = scratch;
        found.clear();
        let mut b2 = radius * radius;
        let cz = cell_of(p)[2];
        let z0 = cell_of([0.0, 0.0, p[2] - radius])[2].max(self.lo[2]);
        let z1 = cell_of([0.0, 0.0, p[2] + radius])[2].min(self.hi[2]);
        // Rows of cells cz, cz - 1, cz + 1, cz - 2, ...: step k is offset (k + 1) / 2 with
        // alternating sign.
        let span = (z1 - z0).max(cz - z0).max(z1 - cz).max(0) as u32;
        for k in 0..=2 * span {
            let off = k.div_ceil(2) as i32;
            let z = if k % 2 == 1 { cz - off } else { cz + off };
            if z < z0 || z > z1 {
                if cz - off < z0 && cz + off > z1 {
                    break;
                }
                continue;
            }
            let b = reach(b2);
            // The nearest a row in this row of cells can be along z.
            let dz = if z < cz {
                p[2] - (z + 1) as f32 * CELL
            } else if z > cz {
                z as f32 * CELL - p[2]
            } else {
                0.0
            };
            if dz > b {
                // Rows of cells further out on this side are farther still; the other side
                // is visited by its own steps.
                continue;
            }
            let lo = cell_of([p[0] - b, p[1] - b, 0.0]);
            let hi = cell_of([p[0] + b, p[1] + b, 0.0]);
            let (x0, x1) = (lo[0].max(self.lo[0]), hi[0].min(self.hi[0]));
            let (y0, y1) = (lo[1].max(self.lo[1]), hi[1].min(self.hi[1]));
            if x0 > x1 {
                continue;
            }
            for y in y0..=y1 {
                let from = self.key([x0, y, z], 0);
                let to = self.key([x1, y, z], (1 << ROW_BITS) - 1);
                let start = self.keys.partition_point(|&k| k < from);
                for (&k, &q) in self.keys[start..].iter().zip(&self.sorted[start..]) {
                    if k > to {
                        break;
                    }
                    let j = (k & ((1 << ROW_BITS) - 1)) as u32;
                    if j as usize == i {
                        continue;
                    }
                    let d = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
                    let d2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
                    if d2 <= b2 {
                        found.push((d2, j));
                    }
                }
            }
            if found.len() >= max {
                // Keep the nearest `max` (linear); the farthest of them is the new bound. Rows
                // at that same distance with a higher index can never make the answer.
                found.select_nth_unstable_by(max - 1, order);
                found.truncate(max);
                b2 = found[max - 1].0;
            }
        }
        found.sort_unstable_by(order);
        found.iter().map(|&(_, j)| j).collect()
    }
}
