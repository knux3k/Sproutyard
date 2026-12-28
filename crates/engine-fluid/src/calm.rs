//! Calm bodies (package WLD-23, decision 0802): water at rest that a bulk trade may raise or
//! lower evenly without waking it.
//!
//! A calm body is a connected set of coarse cells (four neighbours, across face edges on a
//! round world) that hold only the type, nothing dissolved, have no level table, are not
//! under a fine tile and send nothing through any face (as every cell of a sleeping chunk
//! does). Rain onto it and evaporation from it are pooled over the whole body and laid down
//! as one even volume per cell, so no cell rises above its neighbours and nothing starts to
//! flow: a small bump on a sleeping sea otherwise rings round it for thousands of steps.
//! Separate lakes are separate bodies.
//!
//! Every test reads the saved state, never the awake flags, which a load does not keep (it
//! wakes every wet chunk): a run and the same run loaded at any tick find the same bodies.
//!
//! The search is kept per chunk. Each chunk holds its calm pieces (cells joined inside the
//! chunk); the grid marks a chunk touched when anything in it may have changed, and a trade
//! builds the pieces of touched chunks again, in parallel, then joins pieces across chunk
//! borders (a list of the border faces made once) and numbers the bodies. A sea at rest
//! costs one pass over the border faces a trade; moving water costs its own chunks. The
//! result is what a whole search would give, and a debug build checks that at every trade.
//!
//! Ownership in C terms: [`Bodies`] is plain arrays owned by the field's runtime struct (a
//! piece number per cell, per chunk its pieces' cells as one flat list with start offsets,
//! per piece its body); a trade borrows it while it changes the grid.
//!
//! A body's shore (its cells beside a cell outside it that is not a wall) is checked after
//! each change: where the body now stands above dry ground beside it, or below water beside
//! it, both cells wake, so the shore floods or drains as it would have.

use crate::grid::{CHUNK, EMPTY, Grid, Slot, WALL_UM};
use crate::types::Consts;
use engine_jobs::Jobs;

/// Body of a cell in no calm body.
pub const NONE: u32 = u32::MAX;
const NO_PIECE: u16 = u16::MAX;

/// One chunk's calm pieces: piece `p`'s cells are `cells[start[p]..start[p + 1]]`, in index
/// order; `shore` lists its cells beside a non-wall cell of the same chunk outside any piece.
#[derive(Default, Clone, PartialEq, Debug)]
struct Pieces {
    cells: Vec<u32>,
    start: Vec<u32>,
    shore: Vec<u32>,
}

impl Pieces {
    fn count(&self) -> usize {
        self.start.len().saturating_sub(1)
    }
}

/// A deposit's band of chunk rows: its slots, its cells that ran dry `(body, place in body,
/// cell)` and the chunks it changed.
type Segment<'a> = (&'a mut [Slot], Vec<(u32, u64, u32)>, Vec<usize>);

/// A band of chunk rows of `Bodies::local` and the pieces of its chunks to write there.
type LocalBand<'a> = (&'a mut [u16], Vec<(usize, Vec<u16>)>);

/// Which chunks a refresh searched again.
pub enum Searched {
    /// Every chunk (no bodies were kept): numbers of earlier pieces mean nothing.
    All,
    /// These chunks (touched since the last refresh); every other chunk's pieces are as
    /// they were.
    Chunks(Vec<usize>),
}

/// The calm bodies of one type.
pub struct Bodies {
    pub kind: u8,
    /// Per cell, its piece within its chunk or `NO_PIECE`.
    local: Vec<u16>,
    /// Per cell, its chunk (fixed by the grid's shape).
    chunk_at: Vec<u32>,
    /// Neighbouring cells in different chunks, each pair once (fixed by the grid's shape).
    border: Vec<[u32; 2]>,
    chunks: Vec<Pieces>,
    /// Per chunk, the number of its first piece among all pieces (one more entry at the end).
    first: Vec<u32>,
    /// Per piece, its body.
    body_of: Vec<u32>,
    /// Per piece, where its first cell stands in its body's order.
    at_in_body: Vec<u64>,
    /// Body `b`'s pieces, in piece order, are `members[member_start[b]..member_start[b + 1]]`.
    members: Vec<u32>,
    member_start: Vec<usize>,
    /// Cells per body.
    size: Vec<u64>,
    /// `(body, cell)`: shore cells beside a cell of another chunk, in border order.
    cross: Vec<[u32; 2]>,
    /// `border` is grouped by the two chunks of each pair: group `k` joins chunks
    /// `pair_chunks[k]` and is `border[pair_start[k]..pair_start[k + 1]]` (fixed shape).
    pair_start: Vec<usize>,
    pair_chunks: Vec<[u32; 2]>,
    /// Per chunk, the groups it is in (fixed shape).
    pairs_of: Vec<Vec<u32>>,
    /// Per group, the pieces it joins (`[piece in the first chunk, piece in the second]`,
    /// each pair once) and the cells of a piece beside a cell of the other chunk that is in
    /// no piece and no wall. Worked out again only when one of its chunks is searched again.
    links: Vec<Vec<[u16; 2]>>,
    pair_cross: Vec<Vec<u32>>,
}

/// Whether coarse `cell` can be part of a calm body of `kind` (see the module notes).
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
    // of that slot's volume.
    if grid
        .cell_slots(cell)
        .iter()
        .any(|s| s.kind != EMPTY && s.kind != kind)
    {
        return false;
    }
    own(grid, cell, kind) > 0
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

/// Cells `x0..x1` by `z0..z1` of chunk `ch`.
fn bounds(grid: &Grid, ch: usize) -> (usize, usize, usize, usize) {
    let ncx = grid.chunks_x();
    let (x0, z0) = ((ch % ncx) * CHUNK, (ch / ncx) * CHUNK);
    (x0, (x0 + CHUNK).min(grid.nx), z0, (z0 + CHUNK).min(grid.nz))
}

/// Root of `a` in a union-find over small indices, halving the path as it goes.
fn root<T: Copy + Into<usize> + PartialEq>(p: &mut [T], mut a: T) -> T {
    while p[a.into()] != a {
        let up = p[p[a.into()].into()];
        p[a.into()] = up;
        a = up;
    }
    a
}

/// Chunk `ch`'s pieces of `kind`, and each of its cells' piece in row order of the chunk.
/// Pieces are numbered by their first cell in index order; a link always points to the
/// lower root, so a set's root is its first cell.
fn build_chunk(grid: &Grid, ch: usize, kind: u8) -> (Pieces, Vec<u16>) {
    let (x0, x1, z0, z1) = bounds(grid, ch);
    let (w, nx) = (x1 - x0, grid.nx);
    let m = w * (z1 - z0);
    let cell = |p: usize| (z0 + p / w) * nx + x0 + p % w;
    let inside = |c: usize| {
        let (x, z) = (c % nx, c / nx);
        (x >= x0 && x < x1 && z >= z0 && z < z1).then(|| (z - z0) * w + (x - x0))
    };
    let h = z1 - z0;
    let mut ok = vec![false; m];
    for lz in 0..h {
        let row = (z0 + lz) * nx + x0;
        for lx in 0..w {
            ok[lz * w + lx] = calm(grid, row + lx, kind);
        }
    }
    // Most chunks are all calm (a sea at rest) or have no calm cell (moving water, land): both
    // give the same pieces as the search below without it. All calm is one piece only where
    // every cell has its plain neighbours, as a chunk across a round world's face edge may
    // hold cells that do not touch.
    if !ok.contains(&true) {
        return (
            Pieces {
                cells: Vec::new(),
                start: vec![0],
                shore: Vec::new(),
            },
            vec![NO_PIECE; m],
        );
    }
    if !ok.contains(&false) && (z0..z1).all(|z| (x0..x1).all(|x| grid.plain_at(x, z))) {
        let mut cells = Vec::with_capacity(m);
        for z in z0..z1 {
            cells.extend((z * nx + x0..z * nx + x1).map(|c| c as u32));
        }
        let start = vec![0, m as u32];
        return (
            Pieces {
                cells,
                start,
                shore: Vec::new(),
            },
            vec![0; m],
        );
    }
    let mut parent: Vec<u16> = (0..m as u16).collect();
    let join = |p: &mut Vec<u16>, a: usize, b: usize| {
        let (ra, rb) = (root(p, a as u16), root(p, b as u16));
        if ra != rb {
            p[ra.max(rb) as usize] = ra.min(rb);
        }
    };
    // A neighbour inside the chunk that is not calm and not a wall makes a shore.
    let open = |q: usize| !ok[q] && grid.ground[cell(q)] < WALL_UM;
    let mut shore = Vec::new();
    for lz in 0..h {
        for lx in 0..w {
            let p = lz * w + lx;
            if !ok[p] {
                continue;
            }
            let c = (z0 + lz) * nx + x0 + lx;
            if grid.plain_at(x0 + lx, z0 + lz) {
                // Plain neighbours are c +- 1 and c +- nx: inside the chunk exactly when the
                // local column or row is, so no division per neighbour.
                if lx > 0 && ok[p - 1] {
                    join(&mut parent, p, p - 1);
                }
                if lz > 0 && ok[p - w] {
                    join(&mut parent, p, p - w);
                }
                let beside_open = (lx > 0 && open(p - 1))
                    || (lx + 1 < w && open(p + 1))
                    || (lz > 0 && open(p - w))
                    || (lz + 1 < h && open(p + w));
                if beside_open {
                    shore.push(c as u32);
                }
            } else {
                for nb in grid.cells_beside(c).into_iter().flatten() {
                    if let Some(q) = inside(nb)
                        && q < p
                        && ok[q]
                    {
                        join(&mut parent, p, q);
                    }
                }
                let beside_open = grid
                    .cells_beside(c)
                    .into_iter()
                    .flatten()
                    .any(|nb| inside(nb).is_some_and(open));
                if beside_open {
                    shore.push(c as u32);
                }
            }
        }
    }
    let mut local = vec![NO_PIECE; m];
    let mut sizes: Vec<u32> = Vec::new();
    for p in 0..m {
        if !ok[p] {
            continue;
        }
        let r = root(&mut parent, p as u16) as usize;
        let id = if r == p {
            sizes.push(0);
            (sizes.len() - 1) as u16
        } else {
            local[r]
        };
        local[p] = id;
        sizes[id as usize] += 1;
    }
    let mut start = Vec::with_capacity(sizes.len() + 1);
    start.push(0u32);
    for s in &sizes {
        start.push(start[start.len() - 1] + s);
    }
    let mut cells = vec![0u32; start[sizes.len()] as usize];
    let mut fill = start.clone(); // write cursors, one per piece
    for (p, &id) in local.iter().enumerate() {
        if id != NO_PIECE {
            cells[fill[id as usize] as usize] = cell(p) as u32;
            fill[id as usize] += 1;
        }
    }
    (Pieces { cells, start, shore }, local)
}

/// The pieces of `chunks`, built in parallel and written into `b`.
fn rebuild(grid: &Grid, b: &mut Bodies, list: &[usize], jobs: &Jobs) {
    let kind = b.kind;
    let built = jobs.map_chunks_heavy(list.len(), 1, |r| {
        r.map(|i| build_chunk(grid, list[i], kind)).collect::<Vec<_>>()
    });
    // Each cell's piece goes back by bands of chunk rows, in parallel: a band's rows hold
    // only its own chunks' cells, so the bands are disjoint slices of `local`.
    let (nx, ncx) = (grid.nx, grid.chunks_x());
    let mut bands: Vec<LocalBand> = b.local.chunks_mut(CHUNK * nx).map(|s| (s, Vec::new())).collect();
    for (&ch, (pieces, local)) in list.iter().zip(built.into_iter().flatten()) {
        if let Some(band) = bands.get_mut(ch / ncx) {
            band.1.push((ch, local));
        }
        b.chunks[ch] = pieces;
    }
    jobs.for_each_mut_heavy(&mut bands, |bz, (rows, got)| {
        let base = bz * CHUNK * nx;
        for (ch, local) in got.iter() {
            let (x0, x1, z0, _) = bounds(grid, *ch);
            let w = x1 - x0;
            for (r, line) in local.chunks(w).enumerate() {
                let at = (z0 + r) * nx + x0 - base;
                rows[at..at + w].copy_from_slice(line);
            }
        }
    });
}

/// The grid's fixed shape: each cell's chunk, and every pair of neighbours in different
/// chunks (found from the cells at chunk edges and a round world's face edges only).
fn shape(grid: &Grid) -> (Vec<u32>, Vec<[u32; 2]>) {
    let n = grid.cells();
    let nx = grid.nx;
    let mut chunk_at = vec![0u32; n];
    let mut border = Vec::new();
    for (c, at) in chunk_at.iter_mut().enumerate() {
        *at = grid.chunk_of(c) as u32;
    }
    for c in 0..n {
        let (x, z) = (c % nx, c / nx);
        let edge = x % CHUNK == 0 || x % CHUNK == CHUNK - 1 || x + 1 == nx;
        let edge = edge || z % CHUNK == 0 || z % CHUNK == CHUNK - 1 || z + 1 == grid.nz;
        if !edge && grid.plain_at(x, z) {
            continue;
        }
        for nb in grid.cells_beside(c).into_iter().flatten() {
            if nb > c && chunk_at[nb] != chunk_at[c] {
                border.push([c as u32, nb as u32]);
            }
        }
    }
    // Grouped by chunk pair, in order of the pair (a stable sort keeps each group's cells in
    // index order).
    border.sort_by_key(|&[a, c]| (chunk_at[a as usize], chunk_at[c as usize]));
    (chunk_at, border)
}

/// The groups of a grouped border: start of each, its two chunks, and per chunk its groups.
fn groups(
    border: &[[u32; 2]],
    chunk_at: &[u32],
    chunks: usize,
) -> (Vec<usize>, Vec<[u32; 2]>, Vec<Vec<u32>>) {
    let mut start = Vec::new();
    let mut pair = Vec::new();
    let mut of = vec![Vec::new(); chunks];
    for (i, &[a, c]) in border.iter().enumerate() {
        let k = [chunk_at[a as usize], chunk_at[c as usize]];
        if pair.last() != Some(&k) {
            of[k[0] as usize].push(pair.len() as u32);
            of[k[1] as usize].push(pair.len() as u32);
            start.push(i);
            pair.push(k);
        }
    }
    start.push(border.len());
    (start, pair, of)
}

impl Bodies {
    /// The bodies of `kind` now: `kept` brought up to date where the grid marks chunks
    /// touched, or a whole search when there is none (or it was for another type), and which
    /// chunks were searched. Clears the touched marks.
    pub fn refresh(kept: Option<Bodies>, grid: &mut Grid, kind: u8, jobs: &Jobs) -> (Bodies, Searched) {
        let (mut b, searched) = match kept {
            Some(mut b) if grid.track && b.kind == kind && b.local.len() == grid.cells() => {
                let list: Vec<usize> = (0..grid.touched.len()).filter(|&c| grid.touched[c]).collect();
                rebuild(grid, &mut b, &list, jobs);
                (b, Searched::Chunks(list))
            }
            _ => {
                let (chunk_at, border) = shape(grid);
                let (pair_start, pair_chunks, pairs_of) = groups(&border, &chunk_at, grid.awake.len());
                let np = pair_chunks.len();
                let mut b = Bodies {
                    kind,
                    local: vec![NO_PIECE; grid.cells()],
                    chunk_at,
                    border,
                    pair_start,
                    pair_chunks,
                    pairs_of,
                    links: vec![Vec::new(); np],
                    pair_cross: vec![Vec::new(); np],
                    chunks: vec![Pieces::default(); grid.awake.len()],
                    first: Vec::new(),
                    body_of: Vec::new(),
                    at_in_body: Vec::new(),
                    members: Vec::new(),
                    member_start: Vec::new(),
                    size: Vec::new(),
                    cross: Vec::new(),
                };
                let all: Vec<usize> = (0..grid.awake.len()).collect();
                rebuild(grid, &mut b, &all, jobs);
                (b, Searched::All)
            }
        };
        grid.touched.fill(false);
        grid.track = true;
        // Untouched chunks hold the same pieces, and their borders the same ground (a change
        // of ground touches its chunk), so the bodies are those of the last join.
        match &searched {
            Searched::Chunks(l) if l.is_empty() => {}
            Searched::Chunks(l) => b.join(grid, Some(l)),
            Searched::All => b.join(grid, None),
        }
        if cfg!(debug_assertions) {
            let all: Vec<usize> = (0..grid.awake.len()).collect();
            let mut fresh = b.empty_like();
            rebuild(grid, &mut fresh, &all, jobs);
            fresh.join(grid, None);
            debug_assert!(
                fresh.chunks == b.chunks
                    && fresh.body_of == b.body_of
                    && fresh.local == b.local
                    && fresh.cross == b.cross,
                "calm bodies went stale"
            );
        }
        (b, searched)
    }

    /// A copy of the fixed shape with no pieces (for the debug check).
    fn empty_like(&self) -> Bodies {
        Bodies {
            kind: self.kind,
            local: vec![NO_PIECE; self.local.len()],
            chunk_at: self.chunk_at.clone(), // the check's own copy; debug builds only
            border: self.border.clone(),
            // The check's own copies of the fixed shape; debug builds only.
            pair_start: self.pair_start.clone(),
            pair_chunks: self.pair_chunks.clone(),
            pairs_of: self.pairs_of.clone(),
            links: vec![Vec::new(); self.links.len()],
            pair_cross: vec![Vec::new(); self.pair_cross.len()],
            chunks: vec![Pieces::default(); self.chunks.len()],
            first: Vec::new(),
            body_of: Vec::new(),
            at_in_body: Vec::new(),
            members: Vec::new(),
            member_start: Vec::new(),
            size: Vec::new(),
            cross: Vec::new(),
        }
    }

    /// Joins pieces across chunk borders and numbers the bodies by their first piece. The
    /// links of each pair of chunks are kept: only the groups of chunks in `again` (every
    /// group with `None`) are read from the border again.
    fn join(&mut self, grid: &Grid, again: Option<&[usize]>) {
        self.first.clear();
        self.first.push(0);
        for p in &self.chunks {
            let next = self.first[self.first.len() - 1] + p.count() as u32;
            self.first.push(next);
        }
        let total = self.first[self.first.len() - 1] as usize;
        let mut stale = vec![again.is_none(); self.pair_chunks.len()];
        for &ch in again.unwrap_or(&[]) {
            for &k in &self.pairs_of[ch] {
                stale[k as usize] = true;
            }
        }
        for (k, _) in stale.iter().enumerate().filter(|(_, s)| **s) {
            let (links, cross) = (&mut self.links[k], &mut self.pair_cross[k]);
            links.clear();
            cross.clear();
            for &[a, c] in &self.border[self.pair_start[k]..self.pair_start[k + 1]] {
                match (self.local[a as usize], self.local[c as usize]) {
                    (NO_PIECE, NO_PIECE) => {}
                    (la, NO_PIECE) if la != NO_PIECE && grid.ground[c as usize] < WALL_UM => cross.push(a),
                    (NO_PIECE, lc) if lc != NO_PIECE && grid.ground[a as usize] < WALL_UM => cross.push(c),
                    (la, lc) if la != NO_PIECE && lc != NO_PIECE => links.push([la, lc]),
                    _ => {}
                }
            }
            links.sort_unstable();
            links.dedup();
        }
        let mut parent: Vec<u32> = (0..total as u32).collect();
        for (k, links) in self.links.iter().enumerate() {
            let [ca, cc] = self.pair_chunks[k];
            let (fa, fc) = (self.first[ca as usize], self.first[cc as usize]);
            for &[la, lc] in links {
                let (ga, gc) = (fa + u32::from(la), fc + u32::from(lc));
                let (ra, rc) = (root32(&mut parent, ga), root32(&mut parent, gc));
                if ra != rc {
                    parent[ra.max(rc) as usize] = ra.min(rc);
                }
            }
        }
        self.body_of.clear();
        self.body_of.resize(total, NONE);
        self.size.clear();
        let mut count: Vec<usize> = Vec::new();
        for g in 0..total {
            let r = root32(&mut parent, g as u32) as usize;
            let b = if r == g {
                self.size.push(0);
                count.push(0);
                (self.size.len() - 1) as u32
            } else {
                self.body_of[r]
            };
            self.body_of[g] = b;
            count[b as usize] += 1;
        }
        self.member_start.clear();
        self.member_start.push(0);
        for c in &count {
            let next = self.member_start[self.member_start.len() - 1] + c;
            self.member_start.push(next);
        }
        self.members.clear();
        self.members.resize(total, 0);
        self.at_in_body.clear();
        self.at_in_body.resize(total, 0);
        let mut fill = self.member_start.clone(); // write cursors, one per body
        for (ch, pieces) in self.chunks.iter().enumerate() {
            for p in 0..pieces.count() {
                let g = self.first[ch] as usize + p;
                let b = self.body_of[g] as usize;
                self.members[fill[b]] = g as u32;
                fill[b] += 1;
                self.at_in_body[g] = self.size[b];
                self.size[b] += u64::from(pieces.start[p + 1] - pieces.start[p]);
            }
        }
        self.cross.clear();
        for &c in self.pair_cross.iter().flatten() {
            let l = self.local[c as usize];
            if l != NO_PIECE {
                let g = self.first[self.chunk_at[c as usize] as usize] + u32::from(l);
                self.cross.push([self.body_of[g as usize], c]);
            }
        }
    }

    pub fn count(&self) -> usize {
        self.size.len()
    }

    /// The piece `cell` is in, as its chunk and its number there; `None` outside any body.
    /// A piece keeps its number until its chunk is searched again.
    pub fn piece_at(&self, cell: usize) -> Option<(u32, u16)> {
        let l = self.local[cell];
        (l != NO_PIECE).then(|| (self.chunk_at[cell], l))
    }

    /// The chunk `cell` is in (fixed by the grid's shape).
    pub fn chunk_at(&self, cell: usize) -> u32 {
        self.chunk_at[cell]
    }

    /// The body of a piece given as [`Self::piece_at`] gives it.
    pub fn body_of_piece(&self, (chunk, l): (u32, u16)) -> u32 {
        self.body_of[(self.first[chunk as usize] + u32::from(l)) as usize]
    }

    /// The body of `cell`, or [`NONE`].
    pub fn body_at(&self, cell: usize) -> u32 {
        match self.local[cell] {
            NO_PIECE => NONE,
            l => self.body_of[(self.first[self.chunk_at[cell] as usize] + u32::from(l)) as usize],
        }
    }

    /// The cells of piece `g` (a number among all pieces).
    fn piece(&self, g: u32) -> &[u32] {
        let ch = self.first.partition_point(|f| *f <= g) - 1;
        let p = &self.chunks[ch];
        let i = (g - self.first[ch]) as usize;
        &p.cells[p.start[i] as usize..p.start[i + 1] as usize]
    }
}

fn root32(p: &mut [u32], a: u32) -> u32 {
    let mut a = a as usize;
    while p[a] as usize != a {
        let up = p[p[a] as usize];
        p[a] = up;
        a = up as usize;
    }
    a as u32
}

/// Lays each body's net change evenly: `nets[b]` is `[take, give]` in cm3. Each body's
/// cells, in its order (pieces in number order, cells in index order inside each), get the
/// same, the remainder one each to the first. A give is a plain change of each cell's one
/// slot; a take is too where the cell holds more than its share, and a cell that holds no
/// more runs dry through `Grid::take` afterwards (in body order), what it lacked then
/// taken from the cells still wet, a few rounds and then in order. The first round runs in
/// parallel over bands of 32 rows (disjoint runs of slots: the threads cannot change a
/// bit). Leaves awake flags as they were. Returns what each body took and gave.
pub fn deposit(
    grid: &mut Grid,
    bodies: &Bodies,
    nets: &[[u64; 2]],
    consts: &[Consts],
    jobs: &Jobs,
) -> Vec<[u64; 2]> {
    let nb = bodies.count();
    // Per body: share and remainder, and whether it gives (else takes).
    let plan: Vec<(u64, u64, bool)> = (0..nb)
        .map(|b| {
            let [t, g] = nets[b];
            let n = bodies.size[b].max(1);
            let v = t.abs_diff(g);
            (v / n, v % n, g > t)
        })
        .collect();
    let layers = grid.layers;
    let band = CHUNK * grid.nx * layers;
    let ncx = grid.chunks_x();
    let mut segs: Vec<Segment> = grid
        .slots
        .chunks_mut(band)
        .map(|s| (s, Vec::new(), Vec::new()))
        .collect();
    let nets_on = |b: usize| plan[b].0 > 0 || plan[b].1 > 0;
    jobs.for_each_mut_heavy(&mut segs, |bz, (seg, dry, touched)| {
        let base = bz * band;
        for cx in 0..ncx {
            let ch = bz * ncx + cx;
            let Some(pieces) = bodies.chunks.get(ch) else {
                continue;
            };
            let mut any = false;
            for p in 0..pieces.count() {
                let g = bodies.first[ch] as usize + p;
                let b = bodies.body_of[g] as usize;
                if !nets_on(b) {
                    continue;
                }
                any = true;
                let (q, r, gives) = plan[b];
                let cells = &pieces.cells[pieces.start[p] as usize..pieces.start[p + 1] as usize];
                for (j, &c) in cells.iter().enumerate() {
                    let at = bodies.at_in_body[g] + j as u64;
                    let v = q + u64::from(at < r);
                    if v == 0 {
                        continue;
                    }
                    let i = c as usize * layers - base;
                    let Some(s) = seg[i..i + layers].iter_mut().find(|s| s.kind != EMPTY) else {
                        continue;
                    };
                    if gives {
                        // A slot past u64::MAX cm3 is beyond any field's volume limit.
                        s.vol = s.vol.saturating_add(v);
                    } else if s.vol > v {
                        s.vol -= v;
                    } else {
                        dry.push((b as u32, at, c));
                    }
                }
            }
            if any {
                touched.push(ch);
            }
        }
    });
    let mut moved = vec![[0u64; 2]; nb];
    let mut dry: Vec<(u32, u64, u32)> = Vec::new();
    let mut changed = Vec::new();
    for (_, d, t) in segs.iter_mut() {
        dry.append(d);
        changed.append(t);
    }
    // Every share went, except at the cells that ran dry (counted below).
    for b in 0..nb {
        let (q, r, gives) = plan[b];
        let all = q * bodies.size[b] + r;
        if gives {
            moved[b][1] = all;
        } else {
            moved[b][0] = all;
        }
    }
    drop(segs);
    for &ch in &changed {
        grid.dirty[ch] = true;
        grid.redraw[ch] = true;
    }
    // Cells that held no more than their share: they run dry, in body order.
    dry.sort_unstable();
    let mut left = vec![0u64; nb];
    for &(b, at, c) in &dry {
        let (q, r, _) = plan[b as usize];
        let want = q + u64::from(at < r);
        let c = c as usize;
        let ch = grid.chunk_of(c);
        let was = grid.awake[ch];
        let got = grid.take(c, bodies.kind, want, consts).got;
        grid.awake[ch] = was;
        left[b as usize] += want - got;
    }
    // What they lacked, from the cells of the body still wet.
    for b in 0..nb {
        if left[b] == 0 {
            continue;
        }
        let taken = take_rest(grid, bodies, b, left[b], consts);
        moved[b][0] -= left[b] - taken;
    }
    moved
}

/// Takes `vol` from body `b`'s cells still wet: the same from each, a few rounds, the last
/// in order. Returns what it took.
fn take_rest(grid: &mut Grid, bodies: &Bodies, b: usize, vol: u64, consts: &[Consts]) -> u64 {
    let kind = bodies.kind;
    let mut left = vol;
    let members = &bodies.members[bodies.member_start[b]..bodies.member_start[b + 1]];
    for round in 1..9 {
        let live: u64 = members
            .iter()
            .flat_map(|&g| bodies.piece(g))
            .filter(|&&c| own(grid, c as usize, kind) > 0)
            .count() as u64;
        if left == 0 || live == 0 {
            break;
        }
        let (q, r) = (left / live, left % live);
        let mut j = 0u64;
        for &g in members {
            for &c in bodies.piece(g) {
                if left == 0 {
                    break;
                }
                let c = c as usize;
                let have = own(grid, c, kind);
                if have == 0 {
                    continue;
                }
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
            }
        }
    }
    vol - left
}

/// Wakes the shores of the bodies marked in `changed` where water could now flow across
/// them: from a body cell whose surface stands above the cell beside it, or into one from a
/// wet cell standing above it.
pub fn wake_shores(grid: &mut Grid, bodies: &Bodies, changed: &[bool]) {
    let check = |grid: &mut Grid, c: usize, b: u32| {
        for nb in grid.cells_beside(c).into_iter().flatten() {
            if bodies.body_at(nb) == b || grid.ground[nb] >= WALL_UM {
                continue;
            }
            let (hc, hn) = (grid.surface_um(c), grid.surface_um(nb));
            let wet_nb = grid.cell_slots(nb).iter().any(|s| s.kind != EMPTY && s.vol > 0);
            if hc > hn + grid.still_um || (wet_nb && hn > hc + grid.still_um) {
                grid.wake_cell(c);
                grid.wake_cell(nb);
            }
        }
    };
    for pieces in &bodies.chunks {
        for &c in &pieces.shore {
            let b = bodies.body_at(c as usize);
            if b != NONE && changed[b as usize] {
                check(grid, c as usize, b);
            }
        }
    }
    for &[b, c] in &bodies.cross {
        if changed[b as usize] {
            check(grid, c as usize, b);
        }
    }
}
