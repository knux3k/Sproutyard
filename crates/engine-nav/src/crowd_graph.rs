//! A graph of the area's tiles for rows with places of their own (package NAV-8, decision
//! 0821): the engine's own districts.
//!
//! A plain A* across a walled area expands most of its cells when the straight line leads
//! into a wall (measured: 40,000 cells and about 10 ms for one 250-cell route through four
//! walls on a 200 m area). So the crowd cuts the area into the grid's tiles of 16 by 16 cells
//! and finds routes in two steps, the way hierarchical path finders do:
//!
//! 1. A graph built once per area (and again when its cells change): for every pair of
//!    neighbouring tiles, each run of cells where a row can step from one into the other is
//!    one doorway, a node on each side; nodes of one tile are joined by what a search inside
//!    the tile costs between them.
//! 2. A route: a search inside the start's tile and the target's tile to their doorways, an A*
//!    over the graph (hundreds of nodes, not tens of thousands of cells), then a short A*
//!    from each doorway to the next, and smoothing to corners.
//!
//! The graph is a pure function of the grid. It is built in slices of tiles over ticks on
//! the job pool; searches wait until it is complete (rows keep walking the routes they have),
//! and the tick it becomes complete is fixed when the build starts. A restored world builds
//! it whole on its first tick and waits for the same tick, so routes are the same after a
//! snapshot.
//!
//! Ownership in C terms: [`TileGraph`] is a struct of flat arrays (node cells, per-node edge
//! lists, per-tile node lists) owned by the crowd world, one per area; searches borrow it
//! read-only from the job threads.

use crate::grid::{Grid, NONE};
use crate::search;
use engine_jobs::Jobs;
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

/// A route found through the graph: cells from start to goal, each seeing the next in a
/// straight line (neighbours, or farther apart), and whether it reaches the goal.
pub(super) struct Found {
    pub cells: Vec<u32>,
    pub complete: bool,
}

/// One area's tile graph. Runtime: rebuilt from the grid, never saved but for when it is
/// complete.
#[derive(Default)]
pub(super) struct TileGraph {
    /// Node -> its cell.
    node_cell: Vec<u32>,
    /// Node -> its tile.
    node_tile: Vec<u32>,
    /// Node -> (other node, cost in the grid's millimetres).
    edges: Vec<Vec<(u32, u64)>>,
    /// Tile -> its nodes, in node order.
    tile_nodes: Vec<Vec<u32>>,
    /// Tiles whose inner edges are built.
    done: usize,
    /// Cells scanned for crossings so far, and the crossings found, one list per tile.
    scanned: usize,
    crossings: Vec<Vec<Crossing>>,
    /// The doorways' nodes are made (after the scan, before the tiles).
    joined: bool,
    /// The tick from which searches use the graph.
    pub ready_at: u64,
}

impl TileGraph {
    /// Starts a build at `tick`. Nothing is done on that tick; from the next one each step
    /// does one share: [`SCAN_PER_STEP`] cells scanned for crossings, then the doorways'
    /// nodes made, then `per_tick` tiles' inner edges. The graph is used from `ready_at`, the
    /// tick after the last share, fixed now from the grid's size.
    pub fn start(g: &Grid, tick: u64, per_tick: u32) -> Self {
        let scans = g.cells().div_ceil(SCAN_PER_STEP).max(1) as u64;
        let slices = g.tiles().div_ceil(per_tick.max(1) as usize).max(1) as u64;
        Self {
            crossings: vec![Vec::new(); g.tiles()],
            ready_at: tick + scans + 1 + slices + 1,
            ..Self::default()
        }
    }

    pub fn complete(&self) -> bool {
        self.joined && self.done >= self.tile_nodes.len()
    }

    /// Does the next share of the build on the job pool: a slice of the scan, the doorways'
    /// nodes, or up to `tiles` tiles' inner edges. `usize::MAX` builds everything that is left.
    pub fn step(&mut self, g: &Grid, jobs: &Jobs, tiles: usize) {
        let all = tiles == usize::MAX;
        while self.scanned < g.cells() {
            let to = if all {
                g.cells()
            } else {
                (self.scanned + SCAN_PER_STEP).min(g.cells())
            };
            self.scan(g, jobs, self.scanned..to);
            self.scanned = to;
            if !all {
                return;
            }
        }
        if !self.joined {
            self.join(g);
            if !all {
                return;
            }
        }
        let from = self.done;
        let to = from.saturating_add(tiles).min(self.tile_nodes.len());
        if from >= to {
            return;
        }
        let found: Vec<Vec<(u32, u32, u64)>> = {
            let (tile_nodes, node_cell) = (&self.tile_nodes, &self.node_cell);
            jobs.map_chunks_heavy(to - from, 4, |r| {
                r.map(|k| inner_edges(g, &tile_nodes[from + k], node_cell))
                    .collect::<Vec<_>>()
            })
            .into_iter()
            .flatten()
            .collect()
        };
        // In tile order, so the edge lists are the same on every thread count.
        for list in found {
            for (a, b, cost) in list {
                self.edges[a as usize].push((b, cost));
            }
        }
        self.done = to;
    }

    /// Every doorway between neighbouring tiles: a run of crossings (a cell, and a neighbour
    /// in another tile it can step into) whose cells on each side join each other, with one
    /// node pair at the run's middle crossing. Links that cross tiles are doorways of their own.
    ///
    /// The scan of `cells` adds their crossings to the per-tile lists, in cell order.
    fn scan(&mut self, g: &Grid, jobs: &Jobs, cells: std::ops::Range<usize>) {
        // On a sphere or one floor, a cell off its tile's edge steps only inside its tile.
        let one_floor = !g.is_flat() || g.layers() == 1;
        let (w, h) = g.face_size();
        let inner = |a: u32, n: u32| !a.is_multiple_of(SIDE) && a % SIDE != SIDE - 1 && a + 1 < n;
        let scan = |r: std::ops::Range<usize>| {
            let mut out: Vec<Crossing> = Vec::new();
            for c in r.start as u32..r.end as u32 {
                if g.weight(c) == 0 {
                    continue;
                }
                let t = g.tile_of(c);
                let (_, i, j) = g.coords(c);
                if !(one_floor && inner(i, w) && inner(j, h)) {
                    for k in 0..8 {
                        let o = g.nbr[c as usize][k];
                        if o == NONE {
                            continue;
                        }
                        let u = g.tile_of(o);
                        if u != t && g.can_step(c, k) {
                            out.push((t, u, c, o, g.step_cost(c, k)));
                        }
                    }
                }
                for &(_, o, cost) in g.links_from(c) {
                    let u = g.tile_of(o);
                    if u != t && g.weight(o) != 0 {
                        // A link is a run of one: marked in the cost's top bit.
                        out.push((t, u, c, o, cost | LINK));
                    }
                }
            }
            out
        };
        // Into one list per tile in scan (cell) order: slices go in cell order too, so the
        // lists are the same on every thread count and however the scan is sliced.
        let base = cells.start;
        let lists = jobs.map_chunks_heavy(cells.len(), SCAN_CELLS, |r| scan(base + r.start..base + r.end));
        for list in lists {
            for e in list {
                if let Some(b) = self.crossings.get_mut(e.0 as usize) {
                    b.push(e);
                }
            }
        }
    }

    /// The doorways' nodes from the scanned crossings: per tile a stable sort by the other
    /// tile (without sorting all crossings at once), then one node pair per run.
    fn join(&mut self, g: &Grid) {
        let mut by_tile = std::mem::take(&mut self.crossings);
        for b in &mut by_tile {
            b.sort_by_key(|e| e.1);
        }
        let out: &mut Self = self;
        out.tile_nodes = vec![Vec::new(); g.tiles()];
        let mut node_of: Vec<u32> = vec![NONE; g.cells()];
        let mut node = |out: &mut Self, cell: u32| -> u32 {
            let slot = &mut node_of[cell as usize];
            if *slot == NONE {
                let n = out.node_cell.len() as u32;
                out.node_cell.push(cell);
                let t = g.tile_of(cell);
                out.node_tile.push(t);
                out.edges.push(Vec::new());
                if let Some(list) = out.tile_nodes.get_mut(t as usize) {
                    list.push(n);
                }
                *slot = n;
            }
            *slot
        };
        for list in by_tile.iter().flat_map(|b| b.chunk_by(|p, q| p.1 == q.1)) {
            for run in runs(g, list) {
                let (_, _, c, o, cost) = run[run.len() / 2];
                let a = node(out, c);
                let b = node(out, o);
                out.edges[a as usize].push((b, cost & !LINK));
            }
        }
        for list in &mut out.tile_nodes {
            list.sort_unstable();
        }
        out.joined = true;
    }

    /// A route from `start` to `goal` through the graph, or `None` when the graph has no
    /// tile for them (the caller runs a plain A* then). Inside one tile a way that stays in
    /// it is taken; when walls cut the tile, the way leaves it through the graph (a plain A*
    /// there would flood the cells round the wall).
    pub fn route(&self, g: &Grid, start: u32, goal: u32) -> Option<Found> {
        let (ts, tg) = (g.tile_of(start), g.tile_of(goal));
        if ts == tg {
            let mut cells = vec![start];
            if start == goal || piece(g, start, goal, &mut cells) {
                return Some(Found {
                    cells,
                    complete: true,
                });
            }
        }
        // Inside the start's and the goal's tiles: what each of their nodes costs.
        let from = in_tile(g, start, self.tile_nodes.get(ts as usize)?, &self.node_cell);
        let to = in_tile(g, goal, self.tile_nodes.get(tg as usize)?, &self.node_cell);
        if from.is_empty() || to.is_empty() {
            return Some(Found {
                cells: vec![start],
                complete: false,
            });
        }
        let Some(nodes) = self.astar(g, &from, &to, goal) else {
            return Some(Found {
                cells: vec![start],
                complete: false,
            });
        };
        // Doorway to doorway: short searches, then the pieces joined.
        let mut points = Vec::with_capacity(nodes.len() + 2);
        points.push(start);
        points.extend(nodes.iter().map(|&n| self.node_cell[n as usize]));
        points.push(goal);
        points.dedup();
        // Where two points see each other the straight line is kept as it is (smoothing
        // keeps or shortens it), so a search runs only round what stands between them.
        let mut cells = vec![start];
        for w in points.windows(2) {
            if g.line_open(w[0], w[1]) {
                cells.push(w[1]);
            } else if !piece(g, w[0], w[1], &mut cells) {
                // The grid changed under the graph: no route until it is rebuilt.
                return Some(Found {
                    cells,
                    complete: false,
                });
            }
        }
        Some(Found {
            cells,
            complete: true,
        })
    }

    /// A* over the nodes from the start's (node, cost) list to the goal's; ties by node.
    fn astar(&self, g: &Grid, from: &[(u32, u64)], to: &[(u32, u64)], goal: u32) -> Option<Vec<u32>> {
        let n = self.node_cell.len();
        GRAPH_SCRATCH.with(|s| {
            let s = &mut *s.borrow_mut();
            if s.cost.len() != n {
                s.cost = vec![u64::MAX; n];
                s.parent = vec![NONE; n];
                s.stamp = vec![0; n];
                s.gen_ = 0;
            }
            s.gen_ = s.gen_.wrapping_add(1);
            if s.gen_ == 0 {
                s.stamp.fill(0);
                s.gen_ = 1;
            }
            let gen_ = s.gen_;
            let mut finish: BTreeMap<u32, u64> = BTreeMap::new();
            for &(node, c) in to {
                finish.insert(node, c);
            }
            let h = |node: u32| g.estimate(self.node_cell[node as usize], goal);
            let mut heap: BinaryHeap<Reverse<(u64, u32)>> = BinaryHeap::new();
            for &(node, c) in from {
                let i = node as usize;
                if s.stamp[i] != gen_ || c < s.cost[i] {
                    s.stamp[i] = gen_;
                    s.cost[i] = c;
                    s.parent[i] = NONE;
                    heap.push(Reverse((c + h(node), node)));
                }
            }
            // The best total so far through a goal-tile node: (cost, node).
            let mut best: Option<(u64, u32)> = None;
            while let Some(Reverse((f, node))) = heap.pop() {
                if best.is_some_and(|(b, _)| f >= b) {
                    break;
                }
                let i = node as usize;
                let here = s.cost[i];
                if f > here + h(node) {
                    continue;
                }
                if let Some(&last) = finish.get(&node) {
                    let total = here + last;
                    if best.is_none_or(|b| (total, node) < b) {
                        best = Some((total, node));
                    }
                }
                for &(o, step) in &self.edges[i] {
                    let j = o as usize;
                    let nc = here + step;
                    if s.stamp[j] != gen_ || nc < s.cost[j] {
                        s.stamp[j] = gen_;
                        s.cost[j] = nc;
                        s.parent[j] = node;
                        heap.push(Reverse((nc + h(o), o)));
                    }
                }
            }
            let (_, end) = best?;
            let mut path = vec![end];
            let mut c = end;
            while s.parent[c as usize] != NONE {
                c = s.parent[c as usize];
                path.push(c);
            }
            path.reverse();
            Some(path)
        })
    }

    /// Nodes and edges, for the tests.
    #[cfg(test)]
    pub fn size(&self) -> (usize, usize) {
        (self.node_cell.len(), self.edges.iter().map(Vec::len).sum())
    }
}

/// A step from one tile into another: (tile, other tile, cell, neighbour, cost).
type Crossing = (u32, u32, u32, u32, u64);

/// Cells one job scans for doorways.
const SCAN_CELLS: usize = 4_096;
/// Cells a build step scans for crossings (a 200 m area at 1 m cells takes three steps).
const SCAN_PER_STEP: usize = 16_384;

/// Marks a link's crossing among a tile pair's crossings (costs stay far below it).
const LINK: u64 = 1 << 62;
/// Cells one doorway-to-doorway search expands at most.
const PIECE: u32 = 4_096;

/// Per-thread memory of the graph A*, reset by generation stamps.
#[derive(Default)]
struct GraphScratch {
    cost: Vec<u64>,
    parent: Vec<u32>,
    stamp: Vec<u32>,
    gen_: u32,
}

thread_local! {
    static GRAPH_SCRATCH: RefCell<GraphScratch> = RefCell::new(GraphScratch::default());
}

/// Splits one tile pair's crossings into runs: consecutive crossings whose cells on both
/// sides can step into each other. A link is a run of its own.
fn runs<'a>(g: &Grid, list: &'a [Crossing]) -> Vec<&'a [Crossing]> {
    let joined = |a: u32, b: u32| {
        a == b
            || g.nbr[a as usize]
                .iter()
                .position(|x| *x == b)
                .is_some_and(|k| g.can_step(a, k))
    };
    let mut out = Vec::new();
    let mut from = 0;
    for k in 1..=list.len() {
        let split = k == list.len() || {
            let (p, q) = (list[k - 1], list[k]);
            p.4 & LINK != 0 || q.4 & LINK != 0 || !(joined(p.2, q.2) && joined(p.3, q.3))
        };
        if split {
            out.push(&list[from..k]);
            from = k;
        }
    }
    out
}

/// A Dijkstra from `from` over the cells of its own tile: the cost to each of `nodes` it
/// reaches, as (node, cost). The start may stand in a closed cell.
fn in_tile(g: &Grid, from: u32, nodes: &[u32], node_cell: &[u32]) -> Vec<(u32, u64)> {
    let (t, l) = tile_local(g, from);
    let dist = TileAdj::new(g, t).dijkstra(l);
    nodes
        .iter()
        .filter_map(|&n| {
            let d = dist[local(g, node_cell[n as usize])];
            (d != u64::MAX).then_some((n, d))
        })
        .collect()
}

/// Cells along a tile's side.
const SIDE: u32 = crate::grid::TILE;

/// A cell's place inside its tile (0 to 255).
#[inline]
fn local(g: &Grid, c: u32) -> usize {
    let (_, i, j) = g.coords(c);
    ((j % SIDE) * SIDE + i % SIDE) as usize
}

/// A cell's tile and its place inside it, from one look at its coordinates.
#[inline]
fn tile_local(g: &Grid, c: u32) -> (u32, usize) {
    let (f, i, j) = g.coords(c);
    let (pw, ph) = g.tiles_across();
    (
        f * pw * ph + (j / SIDE) * pw + i / SIDE,
        ((j % SIDE) * SIDE + i % SIDE) as usize,
    )
}

/// One tile's cells and steps as local arrays, read from the grid once, so the searches
/// inside a tile (one per doorway node) run over plain arrays. Heap-owned by the caller for
/// the time of one tile's searches.
struct TileAdj {
    /// Local place -> slot k -> (local place of the step's target, cost); `EMPTY` where the
    /// step leaves the tile or is not allowed.
    to: Vec<[u16; 8]>,
    cost: Vec<[u64; 8]>,
    /// Links inside the tile: (from place, to place, cost).
    links: Vec<(u16, u16, u64)>,
}

const EMPTY: u16 = u16::MAX;

impl TileAdj {
    fn new(g: &Grid, t: u32) -> Self {
        let n = (SIDE * SIDE) as usize;
        let mut out = Self {
            to: vec![[EMPTY; 8]; n],
            cost: vec![[0; 8]; n],
            links: Vec::new(),
        };
        let (pw, ph) = g.tiles_across();
        let (f, rest) = (t / (pw * ph), t % (pw * ph));
        let (ti, tj) = (rest % pw, rest / pw);
        let (w, h) = g.face_size();
        for lj in 0..SIDE {
            for li in 0..SIDE {
                let (i, j) = (ti * SIDE + li, tj * SIDE + lj);
                if i >= w || j >= h {
                    continue;
                }
                let c = g.index(f, i, j);
                let l = (lj * SIDE + li) as usize;
                for k in 0..8 {
                    let o = g.nbr[c as usize][k];
                    if o == NONE || !g.can_step(c, k) {
                        continue;
                    }
                    let (u, lo) = tile_local(g, o);
                    if u == t {
                        out.to[l][k] = lo as u16;
                        out.cost[l][k] = g.step_cost(c, k);
                    }
                }
                for &(_, o, cost) in g.links_from(c) {
                    let (u, lo) = tile_local(g, o);
                    if u == t && g.weight(o) != 0 {
                        out.links.push((l as u16, lo as u16, cost));
                    }
                }
            }
        }
        out
    }

    /// Costs from local place `from` to every place of the tile it reaches inside the tile
    /// (`u64::MAX`: not reached). The start may stand in a closed cell.
    fn dijkstra(&self, from: usize) -> [u64; (SIDE * SIDE) as usize] {
        let mut dist = [u64::MAX; (SIDE * SIDE) as usize];
        let mut heap = BinaryHeap::with_capacity(64);
        dist[from] = 0;
        heap.push(Reverse((0u64, from as u16)));
        while let Some(Reverse((d, l))) = heap.pop() {
            let l = l as usize;
            if d > dist[l] {
                continue;
            }
            for k in 0..8 {
                let o = self.to[l][k];
                if o == EMPTY {
                    continue;
                }
                let nd = d + self.cost[l][k];
                if nd < dist[o as usize] {
                    dist[o as usize] = nd;
                    heap.push(Reverse((nd, o)));
                }
            }
            if !self.links.is_empty() {
                for &(a, o, cost) in &self.links {
                    let nd = d + cost;
                    if a as usize == l && nd < dist[o as usize] {
                        dist[o as usize] = nd;
                        heap.push(Reverse((nd, o)));
                    }
                }
            }
        }
        dist
    }
}

/// Appends the cells after `a` up to `b` (a doorway step, or a way inside one tile) to `out`;
/// false when there is none.
fn piece(g: &Grid, a: u32, b: u32, out: &mut Vec<u32>) -> bool {
    if g.nbr[a as usize].contains(&b) || g.links_from(a).iter().any(|l| l.1 == b) {
        out.push(b);
        return true;
    }
    let t = g.tile_of(a);
    if g.tile_of(b) != t {
        let r = search::astar(g, a, b, PIECE);
        if r.complete {
            out.extend_from_slice(&r.cells[1..]);
        }
        return r.complete;
    }
    // An A* inside the tile from `b` toward `a`, so the way from `a` reads forwards along
    // parents.
    let n = (SIDE * SIDE) as usize;
    let mut dist = [u64::MAX; (SIDE * SIDE) as usize];
    let mut parent = [NONE; (SIDE * SIDE) as usize];
    let mut heap = BinaryHeap::with_capacity(64);
    let la = local(g, a);
    let h = |c: u32| g.estimate(c, a);
    dist[local(g, b)] = 0;
    heap.push(Reverse((h(b), b)));
    while let Some(Reverse((f, c))) = heap.pop() {
        let lc = local(g, c);
        let d = dist[lc];
        if f > d.saturating_add(h(c)) {
            continue;
        }
        if lc == la {
            break;
        }
        // Steps walked o -> c: o open and allowed to step into c (as the flow fields read).
        for k in 0..8 {
            let o = g.nbr[c as usize][k];
            if o == NONE || g.tile_of(o) != t {
                continue;
            }
            let Some(back) = g.nbr[o as usize].iter().position(|x| *x == c) else {
                continue;
            };
            if !g.can_step(o, back) && o != a {
                continue;
            }
            let nd = d + g.step_cost(o, back);
            let lo = local(g, o);
            if nd < dist[lo] {
                dist[lo] = nd;
                parent[lo] = c;
                heap.push(Reverse((nd + h(o), o)));
            }
        }
    }
    if dist[la] == u64::MAX {
        return false;
    }
    let mut c = a;
    for _ in 0..n {
        if c == b {
            return true;
        }
        c = parent[local(g, c)];
        if c == NONE {
            return false;
        }
        out.push(c);
    }
    c == b
}

/// The inner edges of one tile: from each of its nodes, what a search inside the tile costs to
/// each other node it reaches, as (from, to, cost).
fn inner_edges(g: &Grid, nodes: &[u32], node_cell: &[u32]) -> Vec<(u32, u32, u64)> {
    let mut out = Vec::new();
    let Some(&first) = nodes.first() else {
        return out;
    };
    let adj = TileAdj::new(g, g.tile_of(node_cell[first as usize]));
    for &a in nodes {
        let dist = adj.dijkstra(local(g, node_cell[a as usize]));
        for &b in nodes {
            let d = dist[local(g, node_cell[b as usize])];
            if a != b && d != u64::MAX {
                out.push((a, b, d));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 64 by 64 flat grid with walls across it at rows 16, 32 and 48, open at alternating
    /// ends: the graph's route goes round every wall and is about as long as a plain A*'s.
    #[test]
    fn the_graph_finds_the_way_round_walls_like_a_plain_search() {
        let mut g = Grid::flat(64, 64, 1.0, 0.5);
        for (row, open_left) in [(16u32, false), (32, true), (48, false)] {
            for i in 0..64u32 {
                let gap = if open_left { i < 4 } else { i >= 60 };
                if !gap {
                    let c = g.index(0, i, row);
                    g.blocks[c as usize] = 1;
                }
            }
        }
        let jobs = Jobs::with_threads(2);
        let mut graph = TileGraph::start(&g, 0, 4);
        assert!(!graph.complete());
        while !graph.complete() {
            graph.step(&g, &jobs, 4);
        }
        let (nodes, edges) = graph.size();
        assert!(nodes > 20 && edges > nodes, "{nodes} {edges}");
        let start = g.index(0, 10, 4);
        let goal = g.index(0, 50, 60);
        let found = graph.route(&g, start, goal).unwrap();
        assert!(found.complete);
        let plain = search::astar(&g, start, goal, 100_000);
        assert!(plain.complete);
        let cost = |cells: &[u32]| -> u64 {
            cells
                .windows(2)
                .map(|w| match g.nbr[w[0] as usize].iter().position(|x| *x == w[1]) {
                    Some(k) => g.step_cost(w[0], k),
                    None => g.line_cost(w[0], w[1]),
                })
                .sum()
        };
        let (a, b) = (cost(&found.cells), cost(&plain.cells));
        assert!(a as f64 <= b as f64 * 1.2, "graph {a} plain {b}");
        // Every step is open: a neighbour it may step into, or a cell it sees.
        for w in found.cells.windows(2) {
            match g.nbr[w[0] as usize].iter().position(|x| *x == w[1]) {
                Some(k) => assert!(g.can_step(w[0], k)),
                None => assert!(g.line_open(w[0], w[1])),
            }
        }
        // Sealed off: no complete route.
        for i in 0..4u32 {
            let c = g.index(0, i, 32);
            g.blocks[c as usize] = 1;
        }
        let mut graph = TileGraph::start(&g, 0, 64);
        graph.step(&g, &jobs, usize::MAX);
        assert!(graph.route(&g, start, goal).is_none_or(|f| !f.complete));
    }
}
