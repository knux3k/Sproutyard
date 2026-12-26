//! Rows with places of their own (package NAV-8, decisions 0821 and 0822).
//!
//! Beside a crowd's shared goals, a row can be given a target of its own: a world point,
//! another row of the crowd, or an entity, the last two followed where they go. Such a row
//! reads as goal [`OWN_GOAL`]. It asks for a route of its own: rows wait in one queue per
//! crowd in the order they asked, and each tick takes up to
//! [`CrowdRouteSettings::searches_per_tick`] from the front, runs a budgeted A* for each on
//! the job pool and smooths it to corners. The row then walks corner to corner, and the last
//! stretch straight to where its target is now. A followed target that moves further than
//! the re-route distance from where the route ended puts the row back in the queue; it walks
//! the old route meanwhile, as rows on a flow field do while the field is rebuilt.
//!
//! Why searches and not fields (decision 0821): a flow field costs every cell of the area,
//! and hundreds of rows heading for hundreds of places would need hundreds of them; an A*
//! costs the cells near one line. Fields per district would need districts the engine does
//! not have, and still a search for the last stretch.
//!
//! State (decision 0822): a row's target is written into `Crowd::state` only for rows that
//! have one (a flag in the row's status number), so a crowd that never uses this writes the
//! same text as before and keeps its hashes. Routes and the queue are runtime, saved in the
//! module's bytes after the older part, and only when a crowd has targets.
//!
//! Ownership in C terms: [`Own`] is a plain struct inside the crowd's runtime. Targets and
//! routes are ordered maps keyed by row index (a sorted table, so walking them has a fixed
//! order); a route owns its corner array on the heap; the queue is a ring buffer of row
//! indices. A tick lends the grid and read-only copies of the requests to the job threads and
//! writes each search's result back in queue order.

use super::graph::TileGraph;
use super::{CrowdRt, Events, Row, RowStatus, cell_at, goal_gap};
use crate::grid::NONE;
use crate::{Surface, search};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::module::{CROWD_OWN_GOAL, CrowdTarget};
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use engine_core::vmath::*;
use engine_jobs::Jobs;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The goal index of a row with a target of its own.
pub const OWN_GOAL: u16 = CROWD_OWN_GOAL as u16;
/// Cells looked at round a target point for the nearest open one.
const NEAREST: usize = 256;
/// Corners a near row may skip in one tick when it reaches or sees past them.
const SKIP: usize = 4;
/// Metres from a corner's centre at which a row counts it as reached.
const REACHED: f32 = 0.75;
/// Metres ahead a near row checks for walls each tick.
const AHEAD: f32 = 1.5;
/// Metres ahead at which a near row probes single points for a wall corner.
const PROBES: [f32; 4] = [0.05, 0.15, 0.3, 0.6];
/// Ticks between two looks past its corner by one row.
pub(super) const LOOK_TICKS: u64 = 8;

/// Tunables of own routes (optional resource; these defaults apply without it).
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct CrowdRouteSettings {
    /// Route searches each crowd runs a tick at most.
    pub searches_per_tick: u32,
    /// Cells one search expands at most; past it the route ends as near as it got.
    pub cells_per_search: u32,
    /// Metres a followed target may move from where the route ended before the row asks for a
    /// new route.
    pub reroute_distance: f32,
    /// Paces the area's tile graph (built when an area with such rows is first baked, and
    /// again after its cells change): a whole build takes one tick per this many tiles, and
    /// one per 16,384 cells, its work spread evenly over them.
    pub graph_tiles_per_tick: u32,
}

impl Default for CrowdRouteSettings {
    fn default() -> Self {
        Self {
            searches_per_tick: 8,
            cells_per_search: 4_096,
            reroute_distance: 3.0,
            graph_tiles_per_tick: 8,
        }
    }
}

/// A row's own route: corner cells to its target, the target's cell last.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub(super) struct OwnRoute {
    /// Empty until the first search is done.
    pub corners: Vec<u32>,
    /// The corner the row heads for.
    pub next: u32,
    /// The target point (local to the area) the route was searched to.
    pub end: [f32; 3],
    /// False when the target could not be reached: the route ends as near as it got.
    pub complete: bool,
    /// In the queue.
    pub queued: bool,
}

/// One crowd's own targets and routes.
#[derive(Default)]
pub(super) struct Own {
    /// Row -> target. Written into `Crowd::state`.
    pub targets: BTreeMap<u32, CrowdTarget>,
    /// Row -> route. Runtime: saved in the module's bytes.
    pub routes: BTreeMap<u32, OwnRoute>,
    /// Rows waiting for a search, oldest first.
    pub queue: VecDeque<u32>,
    /// Per row, where its target is now (local to the area), or `None` for no target or one
    /// that is gone. Filled each tick, only while the crowd has targets; saved, because the
    /// far slow system reads it before the next tick's crowd step fills it again.
    pub at: Vec<Option<[f32; 3]>>,
}

impl Own {
    /// Drops row `i`'s target and route (a shared goal, or the row was freed). A queued index
    /// stays in the queue and is skipped when it comes up.
    pub fn clear(&mut self, i: u32) {
        self.targets.remove(&i);
        self.routes.remove(&i);
        if let Some(a) = self.at.get_mut(i as usize) {
            *a = None;
        }
    }

    /// Gives row `i` a target and puts it in the queue (it keeps its place if it waits
    /// already).
    pub fn set(&mut self, i: u32, t: CrowdTarget) {
        self.targets.insert(i, t);
        let r = self.routes.entry(i).or_default();
        if !r.queued {
            r.queued = true;
            self.queue.push_back(i);
        }
    }

    /// Queues every row with a target that does not wait already, in row order (a scene
    /// loaded, or the area's cells changed).
    pub fn queue_all(&mut self) {
        for &i in self.targets.keys() {
            let r = self.routes.entry(i).or_default();
            if !r.queued {
                r.queued = true;
                self.queue.push_back(i);
            }
        }
    }
}

/// Routes and queues of every crowd, and the tick from which each area's tile graph is used,
/// as the module saves them after its older part.
#[derive(Serialize, Deserialize, Default)]
pub(super) struct SavedOwn {
    pub crowds: BTreeMap<u64, SavedCrowd>,
    pub graphs: BTreeMap<u64, u64>,
    /// Crowd and goal of each field that must build again once its present build ends.
    pub again: Vec<(u64, u16)>,
}

/// One crowd's part of [`SavedOwn`].
#[derive(Serialize, Deserialize, Default)]
pub(super) struct SavedCrowd {
    pub routes: BTreeMap<u32, OwnRoute>,
    pub queue: VecDeque<u32>,
    /// Where each target stood at the last tick: the far slow system reads it before the
    /// next tick's crowd step fills it again.
    pub at: Vec<Option<[f32; 3]>>,
}

/// Bit set in a row's status number in `Crowd::state` when a target follows the row.
pub(super) const TARGET_FLAG: u64 = 0x40;

/// Writes a target after a row's fields: its kind, then three floats, a row or an id.
pub(super) fn encode_target(out: &mut Vec<u8>, t: &CrowdTarget, put: fn(&mut Vec<u8>, u64)) {
    match *t {
        CrowdTarget::Point(p) => {
            put(out, 0);
            for v in p {
                put(out, u64::from(v.to_bits()));
            }
        }
        CrowdTarget::Row(r) => {
            put(out, 1);
            put(out, u64::from(r));
        }
        CrowdTarget::Entity(e) => {
            put(out, 2);
            put(out, e);
        }
    }
}

/// Reads what [`encode_target`] wrote.
pub(super) fn decode_target(
    bytes: &[u8],
    at: &mut usize,
    get: fn(&[u8], &mut usize) -> std::result::Result<u64, String>,
) -> std::result::Result<CrowdTarget, String> {
    let float = |at: &mut usize| -> std::result::Result<f32, String> {
        let v = get(bytes, at)?;
        Ok(f32::from_bits(
            u32::try_from(v).map_err(|_| "a float is too large")?,
        ))
    };
    match get(bytes, at)? {
        0 => Ok(CrowdTarget::Point([float(at)?, float(at)?, float(at)?])),
        1 => Ok(CrowdTarget::Row(
            u32::try_from(get(bytes, at)?).map_err(|_| "a target row is too large")?,
        )),
        2 => Ok(CrowdTarget::Entity(get(bytes, at)?)),
        k => Err(format!("unknown target kind {k}")),
    }
}

/// World points of the entities that rows of any crowd follow, by scene id. One scan of the
/// entities with a transform, only when some row follows an entity.
pub(super) fn entity_points(world: &mut World, wanted: &BTreeSet<u64>) -> BTreeMap<u64, [f32; 3]> {
    if wanted.is_empty() {
        return BTreeMap::new();
    }
    world
        .query::<(&SceneId, &Transform)>()
        .iter(world)
        .filter(|(id, _)| wanted.contains(&id.0))
        .map(|(id, t)| (id.0, [t.translation.x, t.translation.y, t.translation.z]))
        .collect()
}

/// The entities this crowd's rows follow.
pub(super) fn followed(rt: &CrowdRt, out: &mut BTreeSet<u64>) {
    for t in rt.own.targets.values() {
        if let CrowdTarget::Entity(e) = t {
            out.insert(*e);
        }
    }
}

/// Before the crowd's rows move: where each target is now, which rows ask for a new route,
/// and the searches of this tick. Does nothing for a crowd without targets.
#[allow(clippy::too_many_arguments)]
pub(super) fn prepare(
    s: &Surface,
    rt: &mut CrowdRt,
    arrive: f32,
    entities: &BTreeMap<u64, [f32; 3]>,
    changed: bool,
    settings: &CrowdRouteSettings,
    graph: Option<&TileGraph>,
    jobs: &Jobs,
    events: &mut Events<'_>,
) {
    if rt.own.targets.is_empty() {
        rt.own.at.clear();
        return;
    }
    // Where each target stands now (local to the area).
    let n = rt.rows.len();
    let mut at = std::mem::take(&mut rt.own.at);
    at.clear();
    at.resize(n, None);
    for (&i, t) in &rt.own.targets {
        let p = match *t {
            CrowdTarget::Point(p) => Some(s.to_local(p)),
            CrowdTarget::Row(r) => rt
                .rows
                .get(r as usize)
                .filter(|o| o.status != RowStatus::Free)
                .map(|o| o.pos),
            CrowdTarget::Entity(e) => entities.get(&e).map(|p| s.to_local(*p)),
        };
        // A target in a closed cell (inside a wall) is reached at the open cell the route
        // ends in: aiming at the point itself would press the row into the wall forever.
        let p = p.map(|p| match rt.own.routes.get(&i) {
            Some(r) if r.complete && s.grid.weight(cell_at(s, p)) == 0 => match r.corners.last() {
                Some(&end) => s.on_ground(s.grid.centre[end as usize], 0.0),
                None => p,
            },
            _ => p,
        });
        if let Some(slot) = at.get_mut(i as usize) {
            *slot = p;
        }
    }
    rt.own.at = at;
    if changed {
        rt.own.queue_all();
    }
    // Rows whose target is gone stand blocked; rows whose followed target moved off ask again;
    // an arrived row whose target walked away walks again.
    let reroute = settings.reroute_distance.max(0.0);
    let ids: Vec<u32> = rt.own.targets.keys().copied().collect();
    for i in ids {
        let Some(row) = rt.rows.get(i as usize).copied() else {
            continue;
        };
        if row.status == RowStatus::Out || row.goal != OWN_GOAL {
            continue;
        }
        let Some(p) = rt.own.at.get(i as usize).copied().flatten() else {
            if row.status != RowStatus::Blocked {
                let r = &mut rt.rows[i as usize];
                r.status = RowStatus::Blocked;
                r.vel = [0.0; 3];
                rt.blocked += 1;
                events.push(rt, "crowd_blocked", i, OWN_GOAL);
            }
            continue;
        };
        // A row sent to where it already stands arrives at once: no search, no wait for the
        // graph. Its route is the empty one ending at the target, so it asks again only once
        // the target moves off.
        if row.status == RowStatus::Waiting && goal_gap(&s.grid, row.pos, p) <= arrive {
            let route = rt.own.routes.entry(i).or_default();
            route.corners.clear();
            route.next = 0;
            route.end = p;
            route.complete = true;
            let r = &mut rt.rows[i as usize];
            r.status = RowStatus::Arrived;
            r.vel = [0.0; 3];
            rt.arrived += 1;
            events.push(rt, "crowd_arrived", i, OWN_GOAL);
            continue;
        }
        if row.status == RowStatus::Arrived && goal_gap(&s.grid, row.pos, p) > arrive * 1.5 {
            rt.rows[i as usize].status = RowStatus::Moving;
        }
        if row.status == RowStatus::Blocked && rt.own.routes.get(&i).is_some_and(|r| r.complete) {
            // A target that came back.
            rt.rows[i as usize].status = RowStatus::Waiting;
        }
        let route = rt.own.routes.entry(i).or_default();
        if !route.queued && len(sub(route.end, p)) > reroute {
            route.queued = true;
            rt.own.queue.push_back(i);
        }
    }
    // Searches wait while the area's graph is being built (rows keep their routes).
    if let Some(graph) = graph {
        search(s, rt, settings, graph, jobs);
    }
}

/// One search request: the row, its cell, the target's cell and point.
struct Ask {
    row: u32,
    from: u32,
    to: Option<u32>,
    end: [f32; 3],
}

/// Runs up to `searches_per_tick` searches from the front of the queue, in parallel, and
/// writes the routes back in queue order.
fn search(s: &Surface, rt: &mut CrowdRt, settings: &CrowdRouteSettings, graph: &TileGraph, jobs: &Jobs) {
    let cap = settings.searches_per_tick as usize;
    let mut asks: Vec<Ask> = Vec::with_capacity(cap.min(rt.own.queue.len()));
    while asks.len() < cap {
        let Some(i) = rt.own.queue.pop_front() else {
            break;
        };
        // A row that went back to a shared goal, or was freed, while it waited.
        let Some(route) = rt.own.routes.get_mut(&i) else {
            continue;
        };
        route.queued = false;
        let (Some(row), Some(Some(p))) = (rt.rows.get(i as usize), rt.own.at.get(i as usize)) else {
            continue;
        };
        // Arrived at once after it was queued: nothing to search.
        if row.status == RowStatus::Arrived && route.complete && route.corners.is_empty() && route.end == *p {
            continue;
        }
        asks.push(Ask {
            row: i,
            from: cell_at(s, row.pos),
            to: search::nearest_open(&s.grid, cell_at(s, *p), NEAREST),
            end: *p,
        });
    }
    if asks.is_empty() {
        return;
    }
    let budget = settings.cells_per_search.max(1);
    // A search that stays in one tile costs microseconds, less than waking the job pool: the
    // pool takes the batch only when two or more cross tiles.
    let far = asks
        .iter()
        .filter(|a| {
            a.to.is_some_and(|to| s.grid.tile_of(a.from) != s.grid.tile_of(to))
        })
        .count();
    let found: Vec<(Vec<u32>, bool)> = {
        let asks = &asks;
        jobs.map_chunks_when(asks.len(), 1, far >= 2, |r| {
            r.map(|k| {
                let a = &asks[k];
                match a.to {
                    None => (Vec::new(), false),
                    Some(to) => {
                        // Through the tile graph; inside one tile a plain search.
                        let (cells, complete) = match graph.route(&s.grid, a.from, to) {
                            Some(f) => (f.cells, f.complete),
                            None => {
                                let r = search::astar(&s.grid, a.from, to, budget);
                                (r.cells, r.complete)
                            }
                        };
                        let mut corners = search::smooth(&s.grid, &cells);
                        // The row stands in the first cell; keep at least the last one.
                        if corners.len() > 1 {
                            corners.remove(0);
                        }
                        (corners, complete)
                    }
                }
            })
            .collect::<Vec<_>>()
        })
        .into_iter()
        .flatten()
        .collect()
    };
    for (a, (corners, complete)) in asks.into_iter().zip(found) {
        let Some(route) = rt.own.routes.get_mut(&a.row) else {
            continue;
        };
        route.corners = corners;
        route.next = 0;
        route.end = a.end;
        route.complete = complete;
    }
}

/// Where a near row with its own route heads this tick, and the corner it now heads for.
pub(super) struct OwnAim {
    pub target: Option<[f32; 3]>,
    pub last: bool,
    pub status: RowStatus,
    pub next: u32,
    /// The row was pushed off its route where it cannot see on: search again from here.
    pub replan: bool,
}

/// A near row's heading along its own route (`p`: where the target is now). With `look` it
/// also checks whether it sees past its corner (a line test as long as the leg, so rows take
/// turns: one tick in [`LOOK_TICKS`] each).
pub(super) fn aim(
    s: &Surface,
    route: Option<&OwnRoute>,
    row: &Row,
    p: Option<[f32; 3]>,
    look: bool,
) -> OwnAim {
    let mut out = OwnAim {
        target: None,
        last: false,
        status: RowStatus::Waiting,
        next: 0,
        replan: false,
    };
    let (Some(route), Some(p)) = (route, p) else {
        out.status = RowStatus::Blocked;
        return out;
    };
    if route.corners.is_empty() {
        // Waiting for its first search, or searched and no open cell near the target.
        if !route.queued {
            out.status = RowStatus::Blocked;
        }
        return out;
    }
    let g = &s.grid;
    let c = cell_at(s, row.pos);
    let last = route.corners.len() - 1;
    let mut k = (route.next as usize).min(last);
    for _ in 0..SKIP {
        if k >= last {
            break;
        }
        let at = c == route.corners[k]
            || goal_gap(g, row.pos, s.on_ground(g.centre[route.corners[k] as usize], 0.0)) < REACHED;
        // Where cells have costs, a corner in sight is still walked to unless the straight
        // line past it is no dearer (decision 0829).
        let past = || {
            let (via, next) = (route.corners[k], route.corners[k + 1]);
            g.line_open(c, next)
                && (g.cost_pct.is_empty()
                    || g.line_cost(c, next) <= g.line_cost(c, via) + g.line_cost(via, next))
        };
        if at || (look && past()) {
            k += 1;
        } else {
            break;
        }
    }
    out.next = k as u32;
    out.status = RowStatus::Moving;
    let end = route.corners[last];
    if k == last {
        // The leg before the end was seen whole when the route was smoothed.
        if route.complete {
            // The last stretch: straight to where the target is now.
            out.target = Some(p);
            out.last = true;
        } else if !route.complete && c == end {
            out.status = RowStatus::Blocked;
        } else {
            out.target = Some(s.on_ground(g.centre[end as usize], 0.0));
            out.last = !route.complete;
        }
    } else {
        out.target = Some(s.on_ground(g.centre[route.corners[k] as usize], 0.0));
    }
    // Legs join cell centres; a row pushed off that line (by others, or round a corner) can
    // face a wall on its way, where sliding along it would stand. When the next metre and a
    // half is not open, it steps cell by cell instead: to the neighbour it may step into that
    // is nearest the target, as a flow field would lead it. With no such neighbour the route
    // does not start here, and it asks for one from where it stands.
    if let Some(t) = out.target {
        let to = sub(t, row.pos);
        let d = len(to);
        let ahead = if d > AHEAD {
            add(row.pos, scale(to, AHEAD / d))
        } else {
            t
        };
        // The line test samples every half cell and can pass the corner of a wall that this
        // tick's short step clips, so the first few tenths of a metre are probed as well.
        let clipped = d > 1e-4
            && PROBES.iter().any(|&x| {
                let o = g.cell_of(add(row.pos, scale(to, x.min(d) / d)));
                o != c && g.weight(o) == 0
            });
        if clipped || !g.line_open_dirs(row.pos, ahead) {
            let here = goal_gap(g, s.on_ground(g.centre[c as usize], 0.0), t);
            let mut best: Option<(f32, u32)> = None;
            for k in 0..8 {
                let o = g.nbr[c as usize][k];
                if o == NONE || !g.can_step(c, k) {
                    continue;
                }
                let gap = goal_gap(g, s.on_ground(g.centre[o as usize], 0.0), t);
                if gap < here && best.is_none_or(|(b, _)| gap < b) {
                    best = Some((gap, o));
                }
            }
            match best {
                Some((_, o)) => out.target = Some(s.on_ground(g.centre[o as usize], 0.0)),
                None => {
                    out.replan = true;
                    out.target = Some(s.on_ground(g.centre[c as usize], 0.0));
                    out.last = true;
                }
            }
        }
    }
    out
}

/// Walks a far row `dist` metres along its own route, corner centre to corner centre and
/// the last stretch to `p`. Returns position, velocity, status and the corner it heads for.
pub(super) fn far_walk(
    s: &Surface,
    route: &OwnRoute,
    mut pos: [f32; 3],
    p: [f32; 3],
    mut dist: f32,
    speed: f32,
) -> ([f32; 3], [f32; 3], RowStatus, u32) {
    if route.corners.is_empty() {
        return (pos, [0.0; 3], RowStatus::Waiting, 0);
    }
    let g = &s.grid;
    let last = route.corners.len() - 1;
    let mut k = (route.next as usize).min(last);
    let mut dir = [0.0; 3];
    for _ in 0..super::FAR_STEPS {
        if dist <= 0.0 {
            break;
        }
        let end_leg = k == last;
        let target = if end_leg && route.complete {
            p
        } else {
            s.on_ground(g.centre[route.corners[k] as usize], 0.0)
        };
        let up = g.up(pos);
        let to = sub(target, pos);
        let to = sub(to, scale(up, dot(to, up)));
        let d = len(to);
        if d <= 1e-4 {
            if end_leg {
                if !route.complete {
                    return (pos, [0.0; 3], RowStatus::Blocked, k as u32);
                }
                break;
            }
            k += 1;
            continue;
        }
        dir = scale(to, 1.0 / d);
        if dist >= d {
            pos = target;
            dist -= d;
            if !end_leg {
                k += 1;
            }
        } else {
            pos = s.on_ground(add(pos, scale(dir, dist)), 0.0);
            dist = 0.0;
        }
    }
    (pos, scale(dir, speed), RowStatus::Moving, k as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_round_trip_through_their_bytes() {
        fn put(out: &mut Vec<u8>, mut v: u64) {
            loop {
                let b = (v & 0x7f) as u8;
                v >>= 7;
                if v == 0 {
                    out.push(b);
                    return;
                }
                out.push(b | 0x80);
            }
        }
        fn get(bytes: &[u8], at: &mut usize) -> std::result::Result<u64, String> {
            let mut v = 0u64;
            for shift in (0..64).step_by(7) {
                let b = bytes[*at];
                *at += 1;
                v |= u64::from(b & 0x7f) << shift;
                if b & 0x80 == 0 {
                    return Ok(v);
                }
            }
            Err("long".into())
        }
        for t in [
            CrowdTarget::Point([1.5, -2.0, 1e6]),
            CrowdTarget::Row(77),
            CrowdTarget::Entity(u64::MAX - 3),
        ] {
            let mut b = Vec::new();
            encode_target(&mut b, &t, put);
            let mut at = 0;
            assert_eq!(decode_target(&b, &mut at, get).unwrap(), t);
            assert_eq!(at, b.len());
        }
    }
}
