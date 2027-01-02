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
//! The graph is a pure function of the grid. It is built in shares of tiles over ticks on
//! the job pool; searches wait until it is complete (rows keep walking the routes they have),
//! and the tick it becomes complete is fixed when the build starts. A restored world builds
//! it whole on its first tick and waits for the same tick, so routes are the same after a
//! snapshot.
//!
//! Cost (decision 0826): a tile where every step is allowed and costs the same takes its
//! doorway costs from a closed form, not one search per doorway; when cells change and the
//! change says which (obstacle stamps), only the tiles round them are made again. Searches
//! break ties by cell, never by node number, so a graph made again in part finds the routes
//! a whole build finds.
//!
//! Ownership in C terms: [`TileGraph`] is a struct of flat arrays (node cells, per-node edge
//! lists, per-tile node lists) owned by the crowd world, one per area; searches borrow it
//! read-only from the job threads.

use crate::grid::{Grid, NONE, Shape};
use crate::search;
use engine_jobs::Jobs;
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap};

/// A route found through the graph: cells from start to goal, each seeing the next in a
/// straight line (neighbours, or farther apart), and whether it reaches the goal.
pub(super) struct Found {
    pub cells: Vec<u32>,
    pub complete: bool,
}

/// One area's tile graph. Runtime: rebuilt from the grid, never saved but for when it is
/// complete.
///
/// Node numbers depend on the order nodes were made (a tile made again keeps its old nodes'
/// numbers and adds new ones at the end), so nothing a search returns may depend on them:
/// tile node lists are in cell order, and searches break ties by cell. A graph made again in
/// part then finds the same routes as one built whole from the same grid.
#[derive(Default)]
pub(super) struct TileGraph {
    /// Node -> its cell.
    node_cell: Vec<u32>,
    /// Node -> (other node, cost in the grid's millimetres): doorway steps, then inner edges.
    edges: Vec<Vec<(u32, u64)>>,
    /// Tile -> its nodes, in cell order.
    tile_nodes: Vec<Vec<u32>>,
    /// Tile -> its side and diagonal step costs when it is plain ([`plain_costs`]): costs
    /// inside it then follow from a closed form. `None`: searched cell by cell.
    plain: Vec<Option<(u64, u64)>>,
    /// Tile -> its doorways out: (cell, cell in the other tile, cost), in run order.
    doors: Vec<Vec<Door>>,
    /// Cell -> its node. Kept so a tile made again keeps its nodes. A hash map, not a list of
    /// every cell: only doorway cells have nodes, and a fresh 1 MiB list for a 512 m area cost
    /// a quarter of a millisecond in page faults on the build's first tick. Only looked up,
    /// never walked, so its order never shows.
    node_of: HashMap<u32, u32>,
    /// The build under way: tiles whose doorways are made (in tile order), and tiles whose
    /// nodes and inner edges are made (in tile order; the first and their neighbours).
    remake: Vec<u32>,
    rejoin: Vec<u32>,
    /// Of `remake`, tiles made so far; whether the nodes are joined; of `rejoin`, tiles whose
    /// inner edges are made.
    made: usize,
    joined: bool,
    done: usize,
    /// Tiles a build step makes doorways for, and inner edges for.
    doors_per_step: usize,
    inner_per_step: usize,
    /// Tile -> whether it is rejoined, while the doorways are registered.
    here: Vec<bool>,
    /// The tick from which searches use the graph.
    pub ready_at: u64,
}

/// A graph in a snapshot.
#[derive(Clone, Default)]
pub(super) struct SavedGraph {
    pub ready_at: u64,
    /// The tiles to make and to join of a build of a part of the graph.
    pub part: Option<GraphPart>,
}

pub(super) type GraphPart = (Vec<u32>, Vec<u32>);

/// A doorway out of a tile: (cell, cell in the other tile, cost).
type Door = (u32, u32, u64);

/// A node without its number, for the tests: its cell and its edges as (cell, cost).
#[cfg(test)]
type CanonNode = (u32, Vec<(u32, u64)>);

impl TileGraph {
    /// Starts a whole build at `tick`. Nothing is done on that tick; from the next one each
    /// step does one share: the doorways of a share of the tiles, then the nodes joined, then a
    /// share of the tiles' inner edges. The graph is used from `ready_at`, the tick after the
    /// last share, fixed now from the grid's size: as many shares as [`SCAN_PER_STEP`] cells
    /// and `per_tick` tiles take, split evenly between doorways and inner edges (doorways cost
    /// the most a tile, so a share of them is what bounds a tick).
    pub fn start(g: &Grid, tick: u64, per_tick: u32) -> Self {
        let tiles = g.tiles();
        let scans = g.cells().div_ceil(SCAN_PER_STEP).max(1);
        let slices = tiles.div_ceil(per_tick.max(1) as usize).max(1);
        let shares = scans + slices;
        let door_shares = shares.div_ceil(2);
        Self {
            doors: vec![Vec::new(); tiles],
            remake: (0..tiles as u32).collect(),
            rejoin: (0..tiles as u32).collect(),
            doors_per_step: tiles.div_ceil(door_shares).max(1),
            inner_per_step: tiles.div_ceil(shares - door_shares).max(1),
            ready_at: tick + shares as u64 + 2,
            ..Self::default()
        }
    }

    /// Starts making again, at `tick`, the part of the graph that cells changed in `tiles`
    /// touch: those tiles' and their neighbours' doorways, and the nodes and inner edges of
    /// those and their neighbours. A build under way is folded in and starts over. Where a
    /// part cannot be told (a round or many-floored area, links, every tile changed), the
    /// whole graph is built again. The graph is used from `ready_at`, fixed now from the
    /// part's size in the whole build's shares, and until then searches wait as for a whole
    /// build.
    pub fn again(&mut self, g: &Grid, tick: u64, per_tick: u32, tiles: &BTreeSet<u32>) {
        let whole = !g.is_flat() || g.layers() != 1 || !g.links.is_empty() || self.tile_nodes.is_empty();
        if whole || self.doors.len() != g.tiles() {
            *self = Self::start(g, tick, per_tick);
            return;
        }
        // A build under way is folded in; a complete one leaves nothing to fold. Told by the
        // tick, not by the work done: a graph restored from a snapshot was built whole at once.
        let under_way = tick < self.ready_at;
        let mut remake: BTreeSet<u32> = BTreeSet::new();
        let mut rejoin: BTreeSet<u32> = BTreeSet::new();
        if under_way {
            remake.extend(self.remake.iter().copied());
            rejoin.extend(self.rejoin.iter().copied());
        }
        for &t in tiles {
            near_tiles(g, t, &mut remake);
        }
        for &t in &remake {
            near_tiles(g, t, &mut rejoin);
        }
        if rejoin.len() >= g.tiles() {
            *self = Self::start(g, tick, per_tick);
            return;
        }
        self.remake = remake.into_iter().collect();
        self.rejoin = rejoin.into_iter().collect();
        self.made = 0;
        self.joined = false;
        self.done = 0;
        let steps = self.remake.len().div_ceil(self.doors_per_step).max(1) as u64;
        let slices = self.rejoin.len().div_ceil(self.inner_per_step).max(1) as u64;
        self.ready_at = tick + steps + 1 + slices + 1;
    }

    /// What a snapshot keeps of the graph at `tick`: the tiles of a build in part under way, for
    /// [`TileGraph::again`] to fold in. The graph itself is made again from the grid.
    pub fn saved(&self, tick: u64) -> SavedGraph {
        let part = tick <= self.ready_at && self.remake.len() < self.doors.len();
        SavedGraph {
            ready_at: self.ready_at,
            // Copies: the snapshot keeps its own lists while the build runs on.
            part: part.then(|| (self.remake.clone(), self.rejoin.clone())),
        }
    }

    /// The graph a snapshot kept, built whole at once from the grid.
    pub fn restored(saved: SavedGraph, g: &Grid, tick: u64, per_tick: u32, jobs: &Jobs) -> Self {
        let mut graph = Self::start(g, tick, per_tick);
        graph.step(g, jobs, true);
        graph.ready_at = saved.ready_at;
        let known = |l: &[u32]| l.iter().all(|&t| (t as usize) < g.tiles());
        if let Some((remake, rejoin)) = saved.part.filter(|p| known(&p.0) && known(&p.1)) {
            graph.done = rejoin.len();
            graph.made = remake.len();
            (graph.remake, graph.rejoin) = (remake, rejoin);
        }
        graph
    }

    pub fn complete(&self) -> bool {
        self.joined && self.done >= self.rejoin.len()
    }

    /// Does the next share of the build: a share of the doorways, the nodes joined, or a share
    /// of the inner edges; everything left when `all`.
    pub fn step(&mut self, g: &Grid, jobs: &Jobs, all: bool) {
        let tiles = if all { usize::MAX } else { self.inner_per_step };
        if self.made == 0 && !self.joined {
            self.begin(g);
        }
        while self.made < self.remake.len() {
            let from = self.made;
            let to = if all {
                self.remake.len()
            } else {
                (from + self.doors_per_step).min(self.remake.len())
            };
            let list = &self.remake[from..to];
            let found: Vec<Vec<Door>> = jobs
                .map_chunks_heavy(list.len(), DOOR_TILES, |r| {
                    r.map(|k| doors_of(g, list[k])).collect::<Vec<_>>()
                })
                .into_iter()
                .flatten()
                .collect();
            for (k, d) in found.into_iter().enumerate() {
                let t = self.remake[from + k];
                if let Some(slot) = self.doors.get_mut(t as usize) {
                    *slot = d;
                }
                self.register(g, t);
            }
            self.made = to;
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
        let to = from.saturating_add(tiles).min(self.rejoin.len());
        if from >= to {
            return;
        }
        // Plain tiles cost a look and a closed form each, less than waking the job pool: the
        // pool takes the slice only when a tile with nodes needs its searches.
        let list = &self.rejoin[from..to];
        let plain: Vec<Option<(u64, u64)>> = list.iter().map(|&t| plain_costs(g, t)).collect();
        let searched = list
            .iter()
            .zip(&plain)
            .any(|(&t, p)| p.is_none() && !self.tile_nodes[t as usize].is_empty());
        let found: Vec<TileBuild> = {
            let (tile_nodes, node_cell, plain) = (&self.tile_nodes, &self.node_cell, &plain);
            jobs.map_chunks_when(list.len(), 4, searched, |r| {
                r.map(|k| inner_edges(g, list[k], plain[k], &tile_nodes[list[k] as usize], node_cell))
                    .collect::<Vec<_>>()
            })
            .into_iter()
            .flatten()
            .collect()
        };
        // In tile order, so the edge lists are the same on every thread count.
        for (k, (list, plain)) in found.into_iter().enumerate() {
            self.plain[self.rejoin[from + k] as usize] = plain;
            for (a, b, cost) in list {
                self.edges[a as usize].push((b, cost));
            }
        }
        self.done = to;
    }

    /// Clears the rejoined tiles' nodes (their lists and edges) before their doorways are
    /// registered again; a cell keeps the node it had.
    fn begin(&mut self, g: &Grid) {
        let tiles = g.tiles();
        self.tile_nodes.resize(tiles, Vec::new());
        self.plain.resize(tiles, None);
        self.here = vec![false; tiles];
        for &t in &self.rejoin {
            self.here[t as usize] = true;
            for &n in &self.tile_nodes[t as usize] {
                self.edges[n as usize].clear();
            }
            self.tile_nodes[t as usize].clear();
        }
    }

    /// Registers tile `t`'s doorways that touch a rejoined tile: both cells are nodes, and the
    /// doorway is a step from the first to the second when the first's tile is rejoined (its
    /// edges were cleared; others keep theirs).
    fn register(&mut self, g: &Grid, t: u32) {
        for k in 0..self.doors[t as usize].len() {
            let (c, o, cost) = self.doors[t as usize][k];
            let (tc, to) = (t as usize, g.tile_of(o) as usize);
            if !(self.here[tc] || self.here[to]) {
                continue;
            }
            let a = self.node(c);
            let b = self.node(o);
            if self.here[tc] {
                self.tile_nodes[tc].push(a);
                self.edges[a as usize].push((b, cost));
            }
            if self.here[to] {
                self.tile_nodes[to].push(b);
            }
        }
    }

    /// A cell's node, made when it has none.
    fn node(&mut self, cell: u32) -> u32 {
        let next = self.node_cell.len() as u32;
        let n = *self.node_of.entry(cell).or_insert(next);
        if n == next {
            self.node_cell.push(cell);
            self.edges.push(Vec::new());
        }
        n
    }

    /// Ends the nodes of the rejoined tiles: the doorways of tiles beside them that were not
    /// made again are registered too, then each tile's list goes into cell order. Nodes of
    /// those tiles that no doorway names any more drop out of the lists, with their edges;
    /// nothing outside the rejoined tiles steps into them (a doorway out of a tile that was
    /// not made again leads to a cell that is still a doorway's).
    fn join(&mut self, g: &Grid) {
        if self.rejoin.len() < g.tiles() {
            let mut near = BTreeSet::new();
            for &t in &self.rejoin {
                near_tiles(g, t, &mut near);
            }
            for t in near {
                if self.remake.binary_search(&t).is_err() {
                    self.register(g, t);
                }
            }
        }
        for &t in &self.rejoin {
            let list = &mut self.tile_nodes[t as usize];
            list.sort_unstable_by_key(|&n| self.node_cell[n as usize]);
            list.dedup();
        }
        self.here = Vec::new();
        self.joined = true;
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
        let plain = |t: u32| self.plain.get(t as usize).copied().flatten();
        let from = in_tile(
            g,
            start,
            self.tile_nodes.get(ts as usize)?,
            &self.node_cell,
            plain(ts),
        );
        let to = in_tile(
            g,
            goal,
            self.tile_nodes.get(tg as usize)?,
            &self.node_cell,
            plain(tg),
        );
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
        // keeps or shortens it), so a search runs only round what stands between them. With
        // costs painted, only inside a tile of one cost: elsewhere the line could cross mud
        // or leave a road (decision 0829).
        let straight = |a: u32, b: u32| {
            let t = g.tile_of(a);
            g.line_open(a, b) && (g.cost_pct.is_empty() || (t == g.tile_of(b) && plain(t).is_some()))
        };
        let mut cells = vec![start];
        for w in points.windows(2) {
            if straight(w[0], w[1]) {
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

    /// A* over the nodes from the start's (node, cost) list to the goal's; ties by cell (node
    /// numbers depend on the build's history, cells do not).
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
            let cell = |node: u32| self.node_cell[node as usize];
            let h = |node: u32| g.estimate(cell(node), goal);
            let mut heap: BinaryHeap<Reverse<(u64, u64, u32, u32)>> = BinaryHeap::new();
            for &(node, c) in from {
                let i = node as usize;
                if s.stamp[i] != gen_ || c < s.cost[i] {
                    s.stamp[i] = gen_;
                    s.cost[i] = c;
                    s.parent[i] = NONE;
                    heap.push(Reverse((c + h(node), u64::MAX - c, cell(node), node)));
                }
            }
            // The best total so far through a goal-tile node: (cost, cell, node).
            let mut best: Option<(u64, u32, u32)> = None;
            while let Some(Reverse((f, _, _, node))) = heap.pop() {
                if best.is_some_and(|(b, _, _)| f >= b) {
                    break;
                }
                let i = node as usize;
                let here = s.cost[i];
                if f > here + h(node) {
                    continue;
                }
                if let Some(&last) = finish.get(&node) {
                    let total = here + last;
                    if best.is_none_or(|b| (total, cell(node)) < (b.0, b.1)) {
                        best = Some((total, cell(node), node));
                    }
                }
                for &(o, step) in &self.edges[i] {
                    let j = o as usize;
                    let nc = here + step;
                    if s.stamp[j] != gen_ || nc < s.cost[j] {
                        s.stamp[j] = gen_;
                        s.cost[j] = nc;
                        s.parent[j] = node;
                        heap.push(Reverse((nc + h(o), u64::MAX - nc, cell(o), o)));
                    }
                }
            }
            let (_, _, end) = best?;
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

    /// The graph without its node numbers, for the tests: per tile its nodes' cells, each with
    /// its edges as (cell, cost), in order.
    #[cfg(test)]
    fn canon(&self) -> Vec<Vec<CanonNode>> {
        self.tile_nodes
            .iter()
            .map(|list| {
                list.iter()
                    .map(|&n| {
                        let e = self.edges[n as usize]
                            .iter()
                            .map(|&(o, c)| (self.node_cell[o as usize], c));
                        (self.node_cell[n as usize], e.collect())
                    })
                    .collect()
            })
            .collect()
    }

    /// Nodes and edges, for the tests.
    #[cfg(test)]
    pub fn size(&self) -> (usize, usize) {
        let nodes: usize = self.tile_nodes.iter().map(Vec::len).sum();
        (nodes, self.edges.iter().map(Vec::len).sum())
    }
}

/// A step from one tile into another: (tile, other tile, cell, neighbour, cost).
type Crossing = (u32, u32, u32, u32, u64);

/// Tiles one job makes doorways for.
const DOOR_TILES: usize = 8;
/// A whole build takes one doorway step per this many cells (a 200 m area at 1 m cells takes
/// three steps).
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

/// The doorways out of tile `t`: a run of crossings (a cell, and a neighbour in another tile
/// it can step into) whose cells on each side join each other is one doorway, at the run's
/// middle crossing. Links that cross tiles are doorways of their own. Crossings are read in
/// cell order and sorted by the other tile (stable), so the doorways are a pure function of
/// the tile's cells and the cells beside it.
fn doors_of(g: &Grid, t: u32) -> Vec<Door> {
    // On a sphere or one floor, a cell off its tile's edge steps only inside its tile.
    let one_floor = !g.is_flat() || g.layers() == 1;
    let flat_one = g.is_flat() && g.layers() == 1;
    let (w, h) = g.face_size();
    let (pw, ph) = g.tiles_across();
    let (f, rest) = (t / (pw * ph), t % (pw * ph));
    let (ti, tj) = (rest % pw, rest / pw);
    let inner = |a: u32, n: u32| !a.is_multiple_of(SIDE) && a % SIDE != SIDE - 1 && a + 1 < n;
    let mut list: Vec<Crossing> = Vec::new();
    for j in tj * SIDE..((tj + 1) * SIDE).min(h) {
        for i in ti * SIDE..((ti + 1) * SIDE).min(w) {
            let c = g.index(f, i, j);
            if g.weight(c) == 0 {
                continue;
            }
            if !(one_floor && inner(i, w) && inner(j, h)) {
                for (k, (di, dj)) in crate::grid::OFFSETS.iter().enumerate() {
                    let o = g.nbr[c as usize][k];
                    if o == NONE {
                        continue;
                    }
                    // On one floor of a flat grid the neighbour's tile follows from where it
                    // lies (a step inside the tile is skipped before anything is read);
                    // elsewhere neighbours may cross faces or floors and are looked up.
                    let u = if flat_one {
                        let (ni, nj) = ((i as i32 + di) as u32, (j as i32 + dj) as u32);
                        if ni / SIDE == ti && nj / SIDE == tj {
                            continue;
                        }
                        (nj / SIDE) * pw + ni / SIDE
                    } else {
                        g.tile_of(o)
                    };
                    if u != t && g.can_step(c, k) {
                        list.push((t, u, c, o, g.step_cost(c, k)));
                    }
                }
            }
            if !g.links.is_empty() {
                for &(_, o, cost) in g.links_from(c) {
                    let u = g.tile_of(o);
                    if u != t && g.weight(o) != 0 {
                        // A link is a run of one: marked in the cost's top bit.
                        list.push((t, u, c, o, cost | LINK));
                    }
                }
            }
        }
    }
    list.sort_by_key(|e| e.1);
    let mut out = Vec::new();
    for pair in list.chunk_by(|p, q| p.1 == q.1) {
        for run in runs(g, pair) {
            let (_, _, c, o, cost) = run[run.len() / 2];
            out.push((c, o, cost & !LINK));
            if let Some((_, _, c, o, cost)) = cheap_crossing(g, run) {
                out.push((c, o, cost));
            }
        }
    }
    out
}

/// Where cost boxes or the ground make part of a run cheaper than its middle (a road over the
/// tile's edge, the dry end of a muddy one): the middle of the first longest stretch of its
/// cheapest crossings, a second doorway (decision 0829). `None`: the middle is as cheap.
fn cheap_crossing(g: &Grid, run: &[Crossing]) -> Option<Crossing> {
    if g.cost_pct.is_empty() || run.len() < 2 {
        return None;
    }
    // By the two cells' costs, not the step's: a run holds side and diagonal steps.
    let dear = |e: &Crossing| {
        let of = |c: u32| u64::from(g.weight(c)) * u64::from(g.cost_pct[c as usize]);
        of(e.2) + of(e.3)
    };
    let least = run.iter().map(dear).min()?;
    if dear(&run[run.len() / 2]) == least {
        return None;
    }
    let mut best: &[Crossing] = &[];
    for part in run.chunk_by(|p, q| (dear(p) == least) == (dear(q) == least)) {
        if dear(&part[0]) == least && part.len() > best.len() {
            best = part;
        }
    }
    best.get(best.len() / 2).copied()
}

/// Adds tile `t` and the tiles round it (one floor of a flat grid) to `out`.
fn near_tiles(g: &Grid, t: u32, out: &mut BTreeSet<u32>) {
    let (pw, ph) = g.tiles_across();
    let (ti, tj) = ((t % pw) as i64, (t / pw) as i64);
    for dj in -1..=1i64 {
        for di in -1..=1i64 {
            let (i, j) = (ti + di, tj + dj);
            if i >= 0 && j >= 0 && i < pw as i64 && j < ph as i64 {
                out.insert((j * pw as i64 + i) as u32);
            }
        }
    }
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
/// reaches, as (node, cost). The start may stand in a closed cell. A plain tile (its side
/// and diagonal costs given) needs no search: the closed form gives the same costs.
fn in_tile(
    g: &Grid,
    from: u32,
    nodes: &[u32],
    node_cell: &[u32],
    plain: Option<(u64, u64)>,
) -> Vec<(u32, u64)> {
    let (t, l) = tile_local(g, from);
    if let Some((side, diag)) = plain {
        return nodes
            .iter()
            .map(|&n| (n, octile(l, local(g, node_cell[n as usize]), side, diag)))
            .collect();
    }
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

/// What a build of one tile gives: its inner edges (from, to, cost), and its side and
/// diagonal costs when it is plain.
type TileBuild = (Vec<(u32, u32, u64)>, Option<(u64, u64)>);

/// The inner edges of tile `t`: from each of its nodes, what a search inside the tile costs to
/// each other node it reaches, as (from, to, cost). A plain tile (`plain`, from
/// [`plain_costs`]) takes them from the closed form, in the same order, instead of one search
/// per node.
fn inner_edges(g: &Grid, t: u32, plain: Option<(u64, u64)>, nodes: &[u32], node_cell: &[u32]) -> TileBuild {
    let mut out = Vec::new();
    if nodes.is_empty() {
        return (out, plain);
    }
    if let Some((side, diag)) = plain {
        for &a in nodes {
            let la = local(g, node_cell[a as usize]);
            for &b in nodes {
                if a != b {
                    out.push((a, b, octile(la, local(g, node_cell[b as usize]), side, diag)));
                }
            }
        }
        return (out, plain);
    }
    let adj = TileAdj::new(g, t);
    for &a in nodes {
        let dist = adj.dijkstra(local(g, node_cell[a as usize]));
        for &b in nodes {
            let d = dist[local(g, node_cell[b as usize])];
            if a != b && d != u64::MAX {
                out.push((a, b, d));
            }
        }
    }
    (out, None)
}

/// A tile's side and diagonal step costs when the tile is plain: on a flat grid of one floor,
/// every cell inside the grid, no link between two of its cells, and every step between two
/// of its cells allowed and costing the same as every other step of its kind. A search inside
/// such a tile is a search over an open 8-way grid of two costs, whose least cost between two
/// cells is the closed form [`octile`]. Checking costs one pass over the tile's steps, about
/// what reading it into a [`TileAdj`] costs; the searches it saves cost more.
fn plain_costs(g: &Grid, t: u32) -> Option<(u64, u64)> {
    let Shape::Flat { step, .. } = g.shape else {
        return None;
    };
    if g.layers() != 1 {
        return None;
    }
    let (pw, _) = g.tiles_across();
    let (ti, tj) = (t % pw, t / pw);
    let (w, h) = g.face_size();
    if (ti + 1) * SIDE > w || (tj + 1) * SIDE > h {
        return None;
    }
    // The quick look: one weight and one cost percentage in the whole tile, ground within one
    // step everywhere (no step inside is too high then), every cell's neighbours where the grid
    // puts them and its edges of one length per kind. That is what the steps' checks and costs
    // read; ground that varies more is checked step by step below.
    let first = g.index(0, ti * SIDE, tj * SIDE);
    let (w0, p0) = (g.weight(first), g.cost_pct.get(first as usize).copied());
    let (side_mm, diag_mm) = (g.len_mm[first as usize][4], g.len_mm[first as usize][7]);
    let (mut low, mut high) = (f32::MAX, f32::MIN);
    let mut quick = w0 > 0;
    for lj in 0..SIDE {
        let row = g.index(0, ti * SIDE, tj * SIDE + lj) as usize;
        for c in row..row + SIDE as usize {
            if g.weight(c as u32) != w0 || g.cost_pct.get(c).copied() != p0 {
                return None;
            }
            let ht = g.height[c];
            low = low.min(ht);
            high = high.max(ht);
        }
    }
    quick &= high - low <= step;
    if quick {
        let wide = w as i32;
        'cells: for lj in 0..SIDE as i32 {
            for li in 0..SIDE as i32 {
                let c = g.index(0, ti * SIDE + li as u32, tj * SIDE + lj as u32);
                for (k, (di, dj)) in crate::grid::OFFSETS.iter().enumerate() {
                    let (ni, nj) = (li + di, lj + dj);
                    if ni < 0 || nj < 0 || ni >= SIDE as i32 || nj >= SIDE as i32 {
                        continue;
                    }
                    let want = if *di != 0 && *dj != 0 { diag_mm } else { side_mm };
                    let o = (c as i32 + dj * wide + di) as u32;
                    if g.nbr[c as usize][k] != o || g.len_mm[c as usize][k] != want {
                        quick = false;
                        break 'cells;
                    }
                }
            }
        }
    }
    if quick && g.links.is_empty() {
        // Steps 4 (right) and 7 (down-right) of the tile's first cell stay inside it.
        let (side, diag) = (g.step_cost(first, 4), g.step_cost(first, 7));
        return (side > 0 && diag > 0).then_some((side, diag));
    }
    plain_costs_by_step(g, t)
}

/// [`plain_costs`] step by step: every step's own check and cost.
fn plain_costs_by_step(g: &Grid, t: u32) -> Option<(u64, u64)> {
    let (pw, _) = g.tiles_across();
    let (ti, tj) = (t % pw, t / pw);
    let (mut side, mut diag) = (0u64, 0u64);
    for lj in 0..SIDE as i32 {
        for li in 0..SIDE as i32 {
            let (i, j) = (ti * SIDE + li as u32, tj * SIDE + lj as u32);
            let c = g.index(0, i, j);
            if g.links_from(c).iter().any(|l| g.tile_of(l.1) == t) {
                return None;
            }
            for (k, (di, dj)) in crate::grid::OFFSETS.iter().enumerate() {
                let (ni, nj) = (li + di, lj + dj);
                if ni < 0 || nj < 0 || ni >= SIDE as i32 || nj >= SIDE as i32 {
                    continue;
                }
                let o = g.index(0, (i as i32 + di) as u32, (j as i32 + dj) as u32);
                if g.nbr[c as usize][k] != o || !g.can_step(c, k) {
                    return None;
                }
                let cost = g.step_cost(c, k);
                let want = if *di != 0 && *dj != 0 {
                    &mut diag
                } else {
                    &mut side
                };
                if *want == 0 {
                    *want = cost;
                } else if *want != cost {
                    return None;
                }
            }
        }
    }
    (side > 0 && diag > 0).then_some((side, diag))
}

/// The least cost between two places of a plain tile: `m` diagonal steps and `n - m` side
/// steps, `m` and `n` the smaller and larger distance across (or only side steps where a
/// diagonal costs as much as two of them).
#[inline]
fn octile(a: usize, b: usize, side: u64, diag: u64) -> u64 {
    let s = SIDE as usize;
    let (dx, dy) = ((a % s).abs_diff(b % s) as u64, (a / s).abs_diff(b / s) as u64);
    let (m, n) = (dx.min(dy), dx.max(dy));
    if diag < 2 * side {
        m * diag + (n - m) * side
    } else {
        (dx + dy) * side
    }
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
            graph.step(&g, &jobs, false);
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
        graph.step(&g, &jobs, true);
        assert!(graph.route(&g, start, goal).is_none_or(|f| !f.complete));
    }

    /// The closed form of a plain tile gives what the search inside it gives, from every cell
    /// to every cell; tiles with a wall, a costly cell, a link or the grid's edge in them are not
    /// plain.
    #[test]
    fn plain_tiles_cost_what_a_search_inside_them_costs() {
        for diag_cheap in [true, false] {
            // 40 by 40: the third tile in each direction is cut by the grid's edge.
            let mut g = Grid::flat(40, 40, 1.0, 0.5);
            if !diag_cheap {
                // Only side steps where a diagonal is dearer than two of them cannot happen on
                // a grid of one weight; a heavier weight everywhere checks the scale instead.
                g.base.fill(3);
            }
            let wall = g.index(0, 20, 5);
            g.blocks[wall as usize] = 1;
            let heavy = g.index(0, 5, 20);
            g.base[heavy as usize] = 4;
            let (mut plain, mut not) = (0, 0);
            for t in 0..g.tiles() as u32 {
                assert_eq!(plain_costs(&g, t), plain_costs_by_step(&g, t), "tile {t}");
                let Some((side, diag)) = plain_costs(&g, t) else {
                    not += 1;
                    continue;
                };
                plain += 1;
                let adj = TileAdj::new(&g, t);
                for from in 0..(SIDE * SIDE) as usize {
                    let dist = adj.dijkstra(from);
                    for (to, &d) in dist.iter().enumerate() {
                        assert_eq!(d, octile(from, to, side, diag), "tile {t} {from} -> {to}");
                    }
                }
            }
            // Tiles 0 (open), 1 and 3 hold the wall and the heavy cell; 2, 5, 6, 7, 8 the edge.
            assert_eq!((plain, not), (2, 7), "{plain} {not}");
        }
    }

    /// The quick look of [`plain_costs`] says what the step-by-step check says, on ground that
    /// rises gently (still plain), steeply (not) and in a step (not), and with a link.
    #[test]
    fn the_quick_plain_look_agrees_with_the_steps() {
        let mut g = Grid::flat(48, 32, 1.0, 0.5);
        for j in 0..32u32 {
            for i in 0..48u32 {
                let c = g.index(0, i, j) as usize;
                g.height[c] = match i / 16 {
                    0 => 0.01 * i as f32,
                    1 => 0.2 * (i - 16) as f32,
                    _ => {
                        if i > 40 {
                            1.0
                        } else {
                            0.0
                        }
                    }
                };
            }
        }
        let quick: Vec<_> = (0..g.tiles() as u32).map(|t| plain_costs(&g, t)).collect();
        let slow: Vec<_> = (0..g.tiles() as u32)
            .map(|t| plain_costs_by_step(&g, t))
            .collect();
        assert_eq!(quick, slow);
        assert!(quick[0].is_some() && quick[3].is_some(), "{quick:?}");
        let (a, b) = (g.index(0, 2, 2), g.index(0, 9, 9));
        g.set_links(vec![(a, b, 5_000)]);
        for t in 0..g.tiles() as u32 {
            assert_eq!(plain_costs(&g, t), plain_costs_by_step(&g, t), "tile {t}");
        }
        assert!(plain_costs(&g, 0).is_none());
    }

    /// A graph made again round changed tiles is the graph a whole build makes of the changed
    /// grid, and finds the same routes; also when a change comes while the part is made.
    #[test]
    fn a_graph_made_again_in_part_is_the_whole_graph() {
        let mut g = Grid::flat(160, 128, 1.0, 0.5);
        for i in 0..90u32 {
            let c = g.index(0, i, 40);
            g.blocks[c as usize] = 1;
        }
        let jobs = Jobs::with_threads(2);
        let whole = |g: &Grid| {
            let mut w = TileGraph::start(g, 0, 4);
            w.step(g, &jobs, true);
            w
        };
        let mut graph = whole(&g);
        let stamp = |g: &mut Grid, cells: &[(u32, u32)], on: bool| -> BTreeSet<u32> {
            let mut tiles = BTreeSet::new();
            for &(i, j) in cells {
                let c = g.index(0, i, j);
                g.blocks[c as usize] = u16::from(on);
                tiles.insert(g.tile_of(c));
            }
            tiles
        };
        // A post on a doorway, the wall's gap closed and another opened, a post mid-tile.
        let changes: [(&[(u32, u32)], bool); 4] = [
            (&[(16, 20), (15, 20), (16, 21), (15, 21)], true),
            (
                &[(90, 40), (91, 40), (92, 40), (93, 40), (94, 40), (95, 40)],
                true,
            ),
            (&[(30, 40), (31, 40), (32, 40)], false),
            (&[(56, 60), (57, 60)], true),
        ];
        for (k, (cells, on)) in changes.iter().enumerate() {
            let tiles = stamp(&mut g, cells, *on);
            let now = graph.ready_at;
            graph.again(&g, now, 4, &tiles);
            if k == 1 {
                // A change while the part is made folds in.
                graph.step(&g, &jobs, false);
                let tiles = stamp(&mut g, &[(70, 10)], true);
                graph.again(&g, now + 1, 4, &tiles);
            }
            assert!(!graph.complete());
            // Only the part round the change is made again.
            assert!(graph.rejoin.len() <= 30, "change {k}: {}", graph.rejoin.len());
            while !graph.complete() {
                graph.step(&g, &jobs, false);
            }
            let fresh = whole(&g);
            assert!(graph.canon() == fresh.canon(), "change {k}");
            for (a, b) in [((2, 2), (90, 70)), ((50, 30), (10, 75)), ((17, 22), (60, 60))] {
                let (a, b) = (g.index(0, a.0, a.1), g.index(0, b.0, b.1));
                let (x, y) = (graph.route(&g, a, b), fresh.route(&g, a, b));
                assert_eq!(x.map(|f| (f.cells, f.complete)), y.map(|f| (f.cells, f.complete)));
            }
        }
    }

    /// Cells painted dearer and cheaper (cost boxes, decision 0828) told by their tiles: the
    /// part made again is the whole graph, on ground that was plain and on ground that was not.
    #[test]
    fn a_graph_made_again_round_painted_cells_is_the_whole_graph() {
        let mut g = Grid::flat(160, 128, 1.0, 0.5);
        for i in 0..90u32 {
            let c = g.index(0, i, 40);
            g.blocks[c as usize] = 1;
        }
        let jobs = Jobs::with_threads(2);
        let whole = |g: &Grid| {
            let mut w = TileGraph::start(g, 0, 4);
            w.step(g, &jobs, true);
            w
        };
        let mut graph = whole(&g);
        let cells = g.cells();
        // A road over tile borders, a part of it made mud, and all of it gone (table and all).
        for (k, (rect, pct)) in [
            ([10u32, 30, 60, 33], 50u16),
            ([30, 28, 40, 36], 400),
            ([10, 28, 60, 36], 100),
        ]
        .into_iter()
        .enumerate()
        {
            let mut table = std::mem::take(&mut g.cost_pct);
            table.resize(cells, 100);
            let mut tiles = BTreeSet::new();
            for j in rect[1]..=rect[3] {
                for i in rect[0]..=rect[2] {
                    let c = g.index(0, i, j);
                    table[c as usize] = pct;
                    tiles.insert(g.tile_of(c));
                }
            }
            g.set_cost_pct(if k == 2 { Vec::new() } else { table });
            let now = graph.ready_at;
            graph.again(&g, now, 4, &tiles);
            assert!(graph.rejoin.len() < g.tiles(), "a part: {}", graph.rejoin.len());
            while !graph.complete() {
                graph.step(&g, &jobs, false);
            }
            let fresh = whole(&g);
            assert!(graph.canon() == fresh.canon(), "change {k}");
            for (a, b) in [((2, 2), (90, 70)), ((5, 31), (70, 31)), ((35, 20), (35, 38))] {
                let (a, b) = (g.index(0, a.0, a.1), g.index(0, b.0, b.1));
                let (x, y) = (graph.route(&g, a, b), fresh.route(&g, a, b));
                assert_eq!(x.map(|f| (f.cells, f.complete)), y.map(|f| (f.cells, f.complete)));
            }
        }
    }

    #[test]
    fn a_plain_tile_costs_by_octiles() {
        let s = SIDE as usize;
        // Five across and two down: two diagonals and three sides.
        let (a, b) = (s + 1, 3 * s + 6);
        assert_eq!(octile(a, b, 10, 14), 2 * 14 + 3 * 10);
        assert_eq!(octile(b, a, 10, 14), 2 * 14 + 3 * 10);
        // A diagonal that costs two sides or more is never taken.
        assert_eq!(octile(a, b, 10, 25), 7 * 10);
    }
}
