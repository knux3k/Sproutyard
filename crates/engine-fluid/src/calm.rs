//! Calm bodies (package WLD-23, decision 0802): water at rest that a bulk trade may raise or
//! lower evenly without waking it.
//!
//! A calm body is a connected set of coarse cells (four neighbours, across face edges on a
//! round world) that hold the type in their own layer, send nothing through any face (as
//! every cell of a sleeping chunk does) and are not under a fine tile. Rain onto it and evaporation from it are pooled over the whole body and
//! laid down as one even volume per cell, so no cell rises above its neighbours and nothing
//! starts to flow: a small bump on a sleeping sea otherwise rings round it for thousands of
//! steps. Separate lakes are separate bodies.
//!
//! Ownership in C terms: [`Bodies`] is plain arrays (a label per cell, the bodies' cells in
//! one flat list with start offsets) owned by the field's runtime struct; a trade borrows it
//! read-only while it changes the grid. It is found again whenever the field's stamp moves,
//! so it never decides anything a fresh search would decide otherwise.
//!
//! A body's shore (its cells beside a cell outside it that is not a wall) is kept apart: a
//! change that lifts the body above dry ground beside it, or drops it below water beside it,
//! wakes both there, so the shore floods or drains as it would have. A sea with no shore
//! never wakes. Cells with uneven ground (a level table) are left out of bodies, because the
//! same volume would raise them by a different height.

use crate::grid::{CHUNK, EMPTY, Grid, WALL_UM};
use engine_jobs::Jobs;

/// Label of a cell in no calm body.
pub const NONE: u32 = u32::MAX;

/// The calm bodies of one type, as found under one stamp.
pub struct Bodies {
    pub stamp: u64,
    pub kind: u8,
    /// Per coarse cell, its body or [`NONE`].
    pub label: Vec<u32>,
    /// Body `b`'s cells are `cells[start[b]..start[b + 1]]`, in index order.
    pub cells: Vec<usize>,
    pub start: Vec<usize>,
    /// Body `b`'s chunks (each once, ascending) are `chunks[chunk_start[b]..chunk_start[b + 1]]`.
    pub chunks: Vec<usize>,
    pub chunk_start: Vec<usize>,
    /// Body `b`'s shore cells are `shore[shore_start[b]..shore_start[b + 1]]`.
    pub shore: Vec<usize>,
    pub shore_start: Vec<usize>,
}

/// Whether coarse `cell` can be part of a calm body of `kind`: it sends nothing through any
/// face. That is read from the saved state, never from the chunk's awake flag, which a load
/// does not keep (it wakes every wet chunk): a run and the same run loaded mid-way must find
/// the same bodies. A sleeping chunk sends nothing, so a sea at rest is one body; water that
/// was just raised and has not begun to flow is in it too, and flows as before, since a
/// deposit leaves the awake flags as they were.
fn calm(grid: &Grid, cell: usize, kind: u8) -> bool {
    if grid.ground[cell] >= WALL_UM {
        return false;
    }
    let base = cell * grid.layers;
    if grid.out[base..base + grid.layers]
        .iter()
        .any(|o| o.iter().any(|f| *f != 0))
    {
        return false;
    }
    if (!grid.owned.is_empty() && grid.owned[cell]) || grid.table(cell).is_some() {
        return false;
    }
    // Only the type itself: its layer is the cell's only one, so a deposit is a plain change
    // of that slot's volume (see [`give`]).
    if grid
        .cell_slots(cell)
        .iter()
        .any(|s| s.kind != EMPTY && s.kind != kind)
    {
        return false;
    }
    own(grid, cell, kind) > 0
}

/// Marks every chunk of body `b` changed (saved again, drawn again) without touching its
/// awake flags.
fn changed(grid: &mut Grid, bodies: &Bodies, b: usize) {
    for &ch in bodies.chunks_of(b) {
        grid.dirty[ch] = true;
        grid.redraw[ch] = true;
    }
}

/// Splits body `b`'s cells into about four pieces a thread, as `(first, end)` positions in
/// its list, and the matching ends in `grid.slots` (each piece's cells lie wholly inside its
/// slot segment, because the list is in cell order).
fn pieces(grid: &Grid, cells: &[usize], jobs: &Jobs) -> (Vec<(usize, usize)>, Vec<usize>) {
    let per = cells.len().div_ceil(4 * jobs.threads().max(1)).max(1);
    let mut parts = Vec::new();
    let mut ends = Vec::new();
    let mut first = 0;
    while first < cells.len() {
        let end = (first + per).min(cells.len());
        parts.push((first, end));
        ends.push(if end < cells.len() {
            cells[end] * grid.layers
        } else {
            grid.slots.len()
        });
        first = end;
    }
    (parts, ends)
}

/// Adds `vol` cm3 to body `b` (each cell holding only `kind`, nothing dissolved), the same
/// to each and the remainder one each to the first. That is what `Grid::add` does to such a
/// cell, without its carrier search, layer sort and wake: a plain change of one slot's
/// volume, in parallel over pieces of the body (each piece owns a disjoint run of slots, so
/// the result cannot depend on the threads). Returns what fitted (all of it unless a slot
/// would pass `u64::MAX`).
pub fn give(grid: &mut Grid, bodies: &Bodies, b: usize, kind: u8, vol: u64, jobs: &Jobs) -> u64 {
    let cells = bodies.of(b);
    let n = cells.len() as u64;
    if n == 0 || vol == 0 {
        return 0;
    }
    let (q, r) = (vol / n, vol % n);
    let (parts, ends) = pieces(grid, cells, jobs);
    let layers = grid.layers;
    let mut put = vec![0u64; parts.len()];
    // The segments start where the previous piece's ended; the first starts at slot 0.
    let starts: Vec<usize> = std::iter::once(0).chain(ends.iter().copied()).collect();
    let mut segs = Vec::with_capacity(parts.len());
    let mut rest: &mut [crate::grid::Slot] = &mut grid.slots;
    for (j, &end) in ends.iter().enumerate() {
        let (head, tail) = rest.split_at_mut(end - starts[j]);
        segs.push((j, head, 0u64));
        rest = tail;
    }
    jobs.for_each_mut_heavy(&mut segs, |_, (j, seg, got)| {
        let (first, end) = parts[*j];
        for (p, &c) in cells[first..end].iter().enumerate() {
            let v = q + u64::from(((first + p) as u64) < r);
            let at = c * layers - starts[*j];
            if let Some(s) = seg[at..at + layers].iter_mut().find(|s| s.kind == kind) {
                let add = v.min(u64::MAX - s.vol);
                s.vol += add;
                *got += add;
            }
        }
    });
    for (j, _, got) in &segs {
        put[*j] = *got;
    }
    drop(segs);
    changed(grid, bodies, b);
    put.iter().sum()
}

/// Takes `vol` cm3 from body `b` as evenly as its water allows: the same from each cell,
/// then what the shallow ones lacked from the rest, a few rounds and then in order. The first
/// round runs in parallel like [`give`], except at cells that hold no more than their share:
/// those run dry through `Grid::take` (which empties the slot) afterwards, in order, with
/// their chunks' awake flags kept. Returns what was taken and whether a cell ran dry.
pub fn take(
    grid: &mut Grid,
    bodies: &Bodies,
    b: usize,
    kind: u8,
    vol: u64,
    consts: &[crate::types::Consts],
    jobs: &Jobs,
) -> (u64, bool) {
    let cells = bodies.of(b);
    let n = cells.len() as u64;
    if n == 0 || vol == 0 {
        return (0, false);
    }
    let (q, r) = (vol / n, vol % n);
    let share = |p: usize| q + u64::from((p as u64) < r);
    // Round 1: every cell of a body holds water when it is found (a cell running dry wakes
    // its chunk, so the bodies are checked again there), and the shares add up to `vol`.
    let (parts, ends) = pieces(grid, cells, jobs);
    let layers = grid.layers;
    let starts: Vec<usize> = std::iter::once(0).chain(ends.iter().copied()).collect();
    let mut segs = Vec::with_capacity(parts.len());
    let mut rest: &mut [crate::grid::Slot] = &mut grid.slots;
    for (j, &end) in ends.iter().enumerate() {
        let (head, tail) = rest.split_at_mut(end - starts[j]);
        segs.push((j, head, 0u64, Vec::<usize>::new()));
        rest = tail;
    }
    jobs.for_each_mut_heavy(&mut segs, |_, (j, seg, got, dry)| {
        let (first, end) = parts[*j];
        for (p, &c) in cells[first..end].iter().enumerate() {
            let w = share(first + p);
            let at = c * layers - starts[*j];
            match seg[at..at + layers].iter_mut().find(|s| s.kind == kind) {
                Some(s) if s.vol > w => {
                    s.vol -= w;
                    *got += w;
                }
                Some(s) if s.vol > 0 => dry.push(first + p),
                _ => {}
            }
        }
    });
    let mut left = vol;
    let mut drying = Vec::new();
    for (_, _, got, dry) in &mut segs {
        left -= *got;
        drying.append(dry);
    }
    drop(segs);
    let mut dried = false;
    for p in drying {
        let c = cells[p];
        let ch = grid.chunk_of(c);
        let was = grid.awake[ch];
        let got = grid.take(c, kind, share(p), consts).got;
        grid.awake[ch] = was;
        left -= got;
        dried = true;
    }
    // Later rounds (only after a cell ran dry): what is left, from the cells still wet.
    for round in 1..9 {
        let live = cells.iter().filter(|&&c| own(grid, c, kind) > 0).count() as u64;
        if left == 0 || live == 0 {
            break;
        }
        let (q, r) = (left / live, left % live);
        let mut j = 0u64;
        for &c in cells {
            if left == 0 {
                break;
            }
            let have = own(grid, c, kind);
            if have == 0 {
                continue;
            }
            // The last round takes whatever is left in order.
            let want = if round == 8 { left } else { q + u64::from(j < r) };
            j += 1;
            let w = want.min(have).min(left);
            if w == 0 {
                continue;
            }
            let ch = grid.chunk_of(c);
            let was = grid.awake[ch];
            let got = grid.take(c, kind, w, consts).got;
            grid.awake[ch] = was;
            left -= got;
            dried |= got == have;
        }
    }
    changed(grid, bodies, b);
    (vol - left, dried)
}

/// The volume of `kind` in its own layer of `cell`, when nothing is dissolved in that layer
/// (a layer carrying another type is left to the ordinary trade); else 0.
pub fn own(grid: &Grid, cell: usize, kind: u8) -> u64 {
    let base = cell * grid.layers;
    grid.cell_slots(cell)
        .iter()
        .enumerate()
        .find(|(_, s)| s.kind == kind && s.kind != EMPTY)
        .filter(|(i, _)| grid.dis.is_empty() || grid.dis[base + i].iter().all(|d| *d == 0))
        .map_or(0, |(_, s)| s.vol)
}

/// Every calm body of `kind`. Each cell is judged once, the bodies are joined by union-find
/// over the cells in index order (each set's root is its lowest cell), numbered by that
/// lowest cell, and each body lists its cells in index order: pinned, and walked in memory
/// order by the deposits.
pub fn find(grid: &Grid, kind: u8, stamp: u64) -> Bodies {
    let n = grid.cells();
    let ok: Vec<bool> = (0..n).map(|c| calm(grid, c, kind)).collect();
    // Union-find over u32 cell numbers; a link always points to the lower root.
    let mut parent: Vec<u32> = (0..n as u32).collect();
    fn root(p: &mut [u32], mut a: u32) -> u32 {
        while p[a as usize] != a {
            let up = p[p[a as usize] as usize];
            p[a as usize] = up;
            a = up;
        }
        a
    }
    let nx = grid.nx;
    let union = |p: &mut [u32], a: usize, b: usize| {
        let (ra, rb) = (root(p, a as u32), root(p, b as u32));
        if ra != rb {
            p[ra.max(rb) as usize] = ra.min(rb);
        }
    };
    for c in 0..n {
        if !ok[c] {
            continue;
        }
        let (x, z) = (c % nx, c / nx);
        if grid.plain_at(x, z) {
            // Only the lower neighbours: the higher ones join when their turn comes.
            if x > 0 && ok[c - 1] {
                union(&mut parent, c, c - 1);
            }
            if z > 0 && ok[c - nx] {
                union(&mut parent, c, c - nx);
            }
        } else {
            for nb in grid.cells_beside(c).into_iter().flatten() {
                if nb < c && ok[nb] {
                    union(&mut parent, c, nb);
                }
            }
        }
    }
    let mut label = vec![NONE; n];
    let mut sizes: Vec<usize> = Vec::new();
    for c in 0..n {
        if !ok[c] {
            continue;
        }
        let r = root(&mut parent, c as u32) as usize;
        // The root is the set's lowest cell, so it was numbered first.
        let b = if r == c {
            sizes.push(0);
            (sizes.len() - 1) as u32
        } else {
            label[r]
        };
        label[c] = b;
        sizes[b as usize] += 1;
    }
    let mut start = Vec::with_capacity(sizes.len() + 1);
    start.push(0);
    for s in &sizes {
        start.push(start[start.len() - 1] + s);
    }
    let mut cells = vec![0usize; start[sizes.len()]];
    let mut fill = start.clone(); // write cursors, one per body (the offsets stay in `start`)
    for (c, &b) in label.iter().enumerate() {
        if b != NONE {
            cells[fill[b as usize]] = c;
            fill[b as usize] += 1;
        }
    }
    let mut chunks = Vec::new();
    let mut chunk_start = vec![0];
    let mut seen = vec![u32::MAX; grid.awake.len()];
    for b in 0..start.len() - 1 {
        let from = chunks.len();
        for &c in &cells[start[b]..start[b + 1]] {
            let ch = grid.chunk_of(c);
            if seen[ch] != b as u32 {
                seen[ch] = b as u32;
                chunks.push(ch);
            }
        }
        chunks[from..].sort_unstable();
        chunk_start.push(chunks.len());
    }
    let mut shore = Vec::new();
    let mut shore_start = vec![0];
    for b in 0..start.len() - 1 {
        for &c in &cells[start[b]..start[b + 1]] {
            let open = |nb: &usize| label[*nb] != b as u32 && grid.ground[*nb] < WALL_UM;
            if grid.cells_beside(c).iter().flatten().any(open) {
                shore.push(c);
            }
        }
        shore_start.push(shore.len());
    }
    Bodies {
        stamp,
        kind,
        label,
        cells,
        start,
        chunks,
        chunk_start,
        shore,
        shore_start,
    }
}

/// Whether `bodies` (found for `kind`) are still what [`find`] would find now: every cell of
/// each chunk marked `touched` since is judged again and must be in a body exactly when it
/// was. A cell's judgement reads only its own state, which changes only in a touched chunk
/// (a field with fine tiles or an edit moves the stamp instead, and the bodies are found
/// again). In a debug build the answer is checked against a fresh search.
pub fn still_hold(grid: &Grid, bodies: &Bodies, kind: u8) -> bool {
    let ncx = grid.chunks_x();
    let holds = grid
        .touched
        .iter()
        .enumerate()
        .filter(|(_, t)| **t)
        .all(|(ch, _)| {
            let (x0, z0) = ((ch % ncx) * CHUNK, (ch / ncx) * CHUNK);
            let (x1, z1) = ((x0 + CHUNK).min(grid.nx), (z0 + CHUNK).min(grid.nz));
            (z0..z1).all(|z| {
                (x0..x1).all(|x| {
                    let c = z * grid.nx + x;
                    calm(grid, c, kind) == (bodies.label[c] != NONE)
                })
            })
        });
    if cfg!(debug_assertions) && holds {
        let fresh = find(grid, kind, bodies.stamp);
        debug_assert!(
            fresh.label == bodies.label && fresh.cells == bodies.cells,
            "calm bodies went stale"
        );
    }
    holds
}

impl Bodies {
    pub fn count(&self) -> usize {
        self.start.len() - 1
    }

    pub fn of(&self, b: usize) -> &[usize] {
        &self.cells[self.start[b]..self.start[b + 1]]
    }

    pub fn chunks_of(&self, b: usize) -> &[usize] {
        &self.chunks[self.chunk_start[b]..self.chunk_start[b + 1]]
    }

    pub fn shore_of(&self, b: usize) -> &[usize] {
        &self.shore[self.shore_start[b]..self.shore_start[b + 1]]
    }
}

/// Wakes the shore of body `b` where water could now flow across it: from a body cell whose
/// surface stands above the cell beside it, or into one from a wet cell standing above it.
/// Returns whether anything woke.
pub fn wake_shore(grid: &mut Grid, bodies: &Bodies, b: usize) -> bool {
    let mut woke = false;
    for &c in bodies.shore_of(b) {
        for nb in grid.cells_beside(c).into_iter().flatten() {
            if bodies.label[nb] == b as u32 || grid.ground[nb] >= WALL_UM {
                continue;
            }
            let (hc, hn) = (grid.surface_um(c), grid.surface_um(nb));
            let wet_nb = grid.cell_slots(nb).iter().any(|s| s.kind != EMPTY && s.vol > 0);
            if hc > hn + grid.still_um || (wet_nb && hn > hc + grid.still_um) {
                grid.wake_cell(c);
                grid.wake_cell(nb);
                woke = true;
            }
        }
    }
    woke
}
