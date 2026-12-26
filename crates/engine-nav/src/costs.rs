//! Cost boxes ([`NavCost`], decision 0487) painted into a grid's cost table, only where
//! something changed (decision 0828).
//!
//! A cell's cost is the ground's own (decision 0494; 100 without), or the one of the box with
//! the largest entity id that covers it, times its water's (decision 0951). That is a function of
//! the boxes, the ground and the water alone, so painting the cells under what changed again
//! gives the table a whole paint gives. A box that changed asks for the rectangle it covered and the one it covers now; ground read again asks
//! for the rectangle read. Round surfaces are painted whole when one of their boxes changed.
//!
//! Memory: `NavWorld` owns the boxes as last painted, one [`CostBox`] of plain numbers each, in
//! id order; a `Surface` owns its waiting rectangles (at most [`MAX_RECTS`], past them the whole
//! table is painted) and, in its grid, the table.

use crate::ground::CellRect;
use crate::{CostQuery, NavCost, NavWorld, Surface, grid};
use bevy_ecs::prelude::World;

/// Rectangles that wait on a surface at most.
const MAX_RECTS: usize = 4_096;

/// A box as last painted.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CostBox {
    pub id: u64,
    pub surface: u64,
    /// The bits of its values: a box whose key stays is the same box.
    pub key: [u32; 7],
    size: [f32; 3],
    world: [f32; 3],
    /// Percent of the normal cost.
    value: u16,
    place: Place,
}

/// Where a box lies on its flat area, in the area's own frame.
#[derive(Clone, Copy, Debug, Default)]
struct Place {
    local: [f32; 3],
    /// Half extents: across (x), up (y), along (z); a 2D area's z is world y.
    half: [f32; 3],
    /// The columns it can cover (a cell more all round); `None`: beside the area.
    rect: Option<CellRect>,
}

/// What of a surface's cost table is out of date.
#[derive(Debug)]
pub(crate) struct Repaint {
    /// The whole table (a surface just built, probed or restored).
    all: bool,
    rects: Vec<CellRect>,
    /// The surface's place and turn when its boxes were placed on it.
    pose: ([f32; 3], [f32; 4]),
}

impl Default for Repaint {
    fn default() -> Self {
        Self {
            all: true,
            rects: Vec::new(),
            pose: ([0.0; 3], [0.0; 4]),
        }
    }
}

impl Repaint {
    /// The whole table is out of date.
    pub fn whole(&mut self) {
        self.all = true;
        self.rects.clear();
    }

    /// The columns of `r` (inclusive, inside the grid), on every floor.
    pub fn rect(&mut self, r: CellRect) {
        if self.all {
            return;
        }
        if self.rects.len() >= MAX_RECTS {
            self.whole();
            return;
        }
        self.rects.push(r);
    }

    fn waits(&self) -> bool {
        self.all || !self.rects.is_empty()
    }
}

pub(crate) fn key_of(c: &NavCost, p: [f32; 3]) -> [u32; 7] {
    [
        p[0].to_bits(),
        p[1].to_bits(),
        p[2].to_bits(),
        c.size.x.to_bits(),
        c.size.y.to_bits(),
        c.size.z.to_bits(),
        c.cost.to_bits(),
    ]
}

/// Places a box on its flat area.
fn place(s: &Surface, size: [f32; 3], world: [f32; 3]) -> Place {
    let grid::Shape::Flat { w, h, cell, .. } = s.grid.shape else {
        return Place::default();
    };
    let local = s.to_local(world);
    let half = if s.two_d() {
        [0.5 * size[0], f32::MAX, 0.5 * size[1]]
    } else {
        [0.5 * size[0], 0.5 * size[1], 0.5 * size[2]]
    };
    // The cells a centre between `mid - half` and `mid + half` can belong to, and one more on
    // each side for rounding; `covers` then tells each cell.
    let span = |mid: f32, half: f32, n: u32| -> Option<(u32, u32)> {
        let at = |v: f32| (v / cell + 0.5 * n as f32).clamp(-2.0, n as f32 + 2.0).floor() as i64;
        let (a, b) = (at(mid - half) - 1, at(mid + half) + 1);
        // A size below 0 or not a number covers nothing.
        if !(half >= 0.0 && mid.is_finite()) || b < 0 || a >= i64::from(n) {
            return None;
        }
        Some((a.max(0) as u32, b.min(i64::from(n) - 1) as u32))
    };
    let rect = match (span(local[0], half[0], w), span(local[2], half[2], h)) {
        (Some((i0, i1)), Some((j0, j1))) => Some([i0, j0, i1, j1]),
        _ => None,
    };
    Place { local, half, rect }
}

fn overlap(a: CellRect, b: CellRect) -> Option<CellRect> {
    let r = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    (r[0] <= r[2] && r[1] <= r[3]).then_some(r)
}

/// A box with its world point.
pub(crate) type Found = (u64, NavCost, [f32; 3]);

/// The boxes there are, in id order.
pub(crate) fn boxes_of(world: &World, q: &mut CostQuery) -> Vec<Found> {
    let mut found: Vec<Found> = q
        .iter(world)
        .map(|(id, c, t)| {
            let t = t.copied().unwrap_or_default().translation;
            (id.0, *c, [t.x, t.y, t.z])
        })
        .collect();
    found.sort_by_key(|f| f.0);
    found
}

/// Brings every surface's cost table up to date with the boxes and the ground. Cells whose cost
/// changed are told to routes, flow fields and tile graphs, unless `quiet` (after a restore).
/// A surface without boxes, costly ground or costly water has no table.
pub(crate) fn sync(nav: &mut NavWorld, found: &[Found], quiet: bool) {
    let same = found.len() == nav.costs.len()
        && found
            .iter()
            .zip(&nav.costs)
            .all(|((id, c, p), old)| *id == old.id && c.surface.0 == old.surface && key_of(c, *p) == old.key);
    if !same {
        note_boxes(nav, found);
    }
    let boxes = &mut nav.costs;
    for (sid, s) in nav.surfaces.iter_mut() {
        // Painted once its ground is probed.
        if s.pending || !s.repaint.waits() {
            continue;
        }
        // Boxes lie where the area stands now: one that moved is painted whole.
        if s.repaint.pose != (s.pos, s.rot) {
            s.repaint.whole();
        }
        if s.repaint.all {
            for b in boxes.iter_mut().filter(|b| b.surface == *sid) {
                b.place = place(s, b.size, b.world);
            }
            s.repaint.pose = (s.pos, s.rot);
        }
        let mine: Vec<&CostBox> = boxes.iter().filter(|b| b.surface == *sid).collect();
        let cells = paint(s, &mine);
        if !quiet {
            s.mark_cells(&cells);
        }
    }
}

/// Takes the boxes as they are now into `nav.costs`, and asks for the cells under every box that
/// came, went or changed. Both lists are in id order.
fn note_boxes(nav: &mut NavWorld, found: &[Found]) {
    fn ask(nav: &mut NavWorld, b: &CostBox) {
        let Some(s) = nav.surfaces.get_mut(&b.surface) else {
            return;
        };
        if !s.grid.is_flat() {
            s.repaint.whole();
        } else if let Some(r) = b.place.rect {
            s.repaint.rect(r);
        }
    }
    let old = std::mem::take(&mut nav.costs);
    let mut old = old.into_iter().peekable();
    let mut now: Vec<CostBox> = Vec::with_capacity(found.len());
    for (id, c, p) in found {
        while let Some(gone) = old.next_if(|o| o.id < *id) {
            ask(nav, &gone);
        }
        let key = key_of(c, *p);
        let was = old.next_if(|o| o.id == *id);
        if let Some(was) = was {
            if was.key == key && was.surface == c.surface.0 {
                now.push(was);
                continue;
            }
            ask(nav, &was);
        }
        let size = [c.size.x, c.size.y, c.size.z];
        let b = CostBox {
            id: *id,
            surface: c.surface.0,
            key,
            size,
            world: *p,
            value: (c.cost.clamp(0.1, 50.0) * 100.0).round() as u16,
            place: nav
                .surfaces
                .get(&c.surface.0)
                .map_or_else(Place::default, |s| place(s, size, *p)),
        };
        ask(nav, &b);
        now.push(b);
    }
    for gone in old {
        ask(nav, &gone);
    }
    nav.costs = now;
}

/// Paints what waits on `s` with its boxes (in id order), and returns the cells whose cost is
/// another one now.
fn paint(s: &mut Surface, boxes: &[&CostBox]) -> Vec<u32> {
    let cells = s.grid.cells();
    let all = std::mem::replace(&mut s.repaint.all, false);
    let rects = std::mem::take(&mut s.repaint.rects);
    let costly = s.ground.as_ref().is_some_and(|g| g.costly);
    let wet = s.water.as_ref().is_some_and(|w| w.costs());
    if boxes.is_empty() && !costly && !wet {
        let gone = changed_from_plain(&s.grid.cost_pct);
        s.grid.set_cost_pct(Vec::new());
        return gone;
    }
    if s.grid.cost_pct.len() != cells {
        s.grid.set_cost_pct(vec![100; cells]);
    }
    // The table leaves the grid while it is painted, so the grid can be read beside it.
    let mut pct = std::mem::take(&mut s.grid.cost_pct);
    let mut changed = Vec::new();
    match s.grid.shape {
        grid::Shape::Flat { w, h, .. } => {
            let size = |r: &CellRect| u64::from(r[2] - r[0] + 1) * u64::from(r[3] - r[1] + 1);
            // Many rectangles cost more than the whole table does, painted once.
            let work: u64 = rects.iter().map(|r| size(r) + boxes.len() as u64).sum();
            if all || work > cells as u64 + boxes.len() as u64 {
                paint_rect(s, boxes, [0, 0, w - 1, h - 1], &mut pct, &mut changed);
            } else {
                for r in rects {
                    paint_rect(s, boxes, r, &mut pct, &mut changed);
                }
            }
        }
        grid::Shape::Sphere { .. } => {
            let mut now = under(s, 0..cells);
            for b in boxes {
                for c in s.grid.cells_within(s.to_local(b.world), 0.5 * b.size[0]) {
                    now[c as usize] = b.value;
                }
            }
            for (c, (old, new)) in pct.iter().zip(&now).enumerate() {
                if old != new {
                    changed.push(c as u32);
                }
            }
            pct = now;
        }
    }
    s.grid.set_cost_pct(pct);
    changed
}

/// The cells of a table that is taken away whose cost was not the normal one.
fn changed_from_plain(pct: &[u16]) -> Vec<u32> {
    let cells = pct.iter().enumerate().filter(|(_, p)| **p != 100);
    cells.map(|(c, _)| c as u32).collect()
}

/// The ground's own costs of some cells (cells over no ground count 100: they are blocked
/// anyway, or under a deck, which has no mud of its own).
fn under(s: &Surface, cells: std::ops::Range<usize>) -> Vec<u16> {
    let decks = !s.decks.is_empty();
    match s.ground.as_ref().filter(|g| g.costly) {
        Some(g) => g.pct[cells.clone()]
            .iter()
            .zip(cells)
            .map(|(&p, c)| {
                if p == 0 || (decks && s.decks.covers(c as u32)) {
                    100
                } else {
                    p
                }
            })
            .collect(),
        None => vec![100; cells.len()],
    }
}

/// Paints the columns of `r` on every floor: the ground, then the boxes over it in id order.
fn paint_rect(s: &Surface, boxes: &[&CostBox], r: CellRect, pct: &mut [u16], changed: &mut Vec<u32>) {
    let grid::Shape::Flat { w, h, .. } = s.grid.shape else {
        return;
    };
    let (w, wh) = (w as usize, (w * h) as usize);
    let [i0, j0, i1, j1] = r.map(|v| v as usize);
    let wide = i1 - i0 + 1;
    let over: Vec<(&CostBox, CellRect)> = boxes
        .iter()
        .filter_map(|b| Some((*b, overlap(b.place.rect?, r)?)))
        .collect();
    for floor in 0..s.grid.layers() as usize {
        // Rows of the rectangle one after another, painted beside the table: a cell counts as
        // changed only by its last cost.
        let mut now: Vec<u16> = Vec::with_capacity(wide * (j1 - j0 + 1));
        for j in j0..=j1 {
            let row = floor * wh + j * w;
            now.extend(under(s, row + i0..row + i1 + 1));
        }
        for (b, o) in &over {
            let (p, o) = (&b.place, o.map(|v| v as usize));
            for j in o[1]..=o[3] {
                let row = floor * wh + j * w;
                if (s.grid.centre[row][2] - p.local[2]).abs() > p.half[2] {
                    continue;
                }
                for i in o[0]..=o[2] {
                    let c = row + i;
                    if (s.grid.centre[c][0] - p.local[0]).abs() <= p.half[0]
                        && (p.half[1] == f32::MAX || (s.grid.height[c] - p.local[1]).abs() <= p.half[1])
                    {
                        now[(j - j0) * wide + i - i0] = b.value;
                    }
                }
            }
        }
        // Water stands on what lies under it (decision 0951).
        if let Some(water) = s.water.as_ref().filter(|w| w.costs()) {
            for (k, v) in now.iter_mut().enumerate() {
                *v = water.over(floor * wh + (j0 + k / wide) * w + i0 + k % wide, *v);
            }
        }
        for (k, new) in now.chunks_exact(wide).enumerate() {
            let row = floor * wh + (j0 + k) * w + i0;
            for (i, (old, new)) in pct[row..row + wide].iter_mut().zip(new).enumerate() {
                if *old != *new {
                    *old = *new;
                    changed.push((row + i) as u32);
                }
            }
        }
    }
}
