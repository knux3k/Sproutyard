//! Decks ([`NavDeck`], decision 0951): bridges, piers and ramps that stand in for the ground of a
//! flat 3D [`crate::NavArea`] of one floor.
//!
//! A cell whose centre lies under a deck has the deck's height, and is open. What the ground
//! module, a box cast or a game's own function says of such a cell goes to the deck's store and
//! comes back when the deck leaves. A deck that came, went or moved touches only the cells it
//! covered and the ones it covers now, and tells only those whose height or weight is another.
//!
//! Memory: a `Surface` owns its [`DeckRt`]: its decks as last laid (plain numbers) and one entry
//! per covered cell. The components are borrowed for one look a tick.

use crate::ground::CellRect;
use crate::{Kind, NavQueries, NavWorld, Surface, grade_weight, grid, update_ledges};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::builtin::SceneRef;
use engine_core::spatial::Transform;
use engine_core::vmath::{add, dot, qconj, qmul, qnorm, qrot};
use std::collections::{BTreeMap, BTreeSet};

/// A walkable deck over a flat 3D `NavArea` of one floor (decision 0951): a bridge, a pier, a
/// ramp. It turns and tilts with the entity's `Transform` (scale is not used), so it can sit on
/// the bridge itself. Cells whose centre is under it take its height in place of the ground's and
/// are open, whatever lies below (steeper than the area's `max_grade`: closed); agents and crowd
/// rows walk at that height, and `NavWater` measures from it. The way under it is not walkable
/// (one height per cell). Obstacles and `NavCost` boxes on it count. Make it at least 1.5 cells
/// wide, and let each end reach over the bank's edge onto walkable ground within the area's
/// `step_height` of it. Where decks overlap, the higher one counts.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct NavDeck {
    /// The entity with the `NavArea`.
    pub surface: SceneRef,
    /// Metres along the entity's own X, centred on it.
    pub width: f32,
    /// Metres along the entity's own Z, centred on it.
    pub length: f32,
    /// Metres from the entity's origin up to the walking surface.
    pub top: f32,
}

/// What a deck was laid from; the same bits mean the same cells.
type Key = [u32; 10];

/// A deck as last laid, in its area's frame.
#[derive(Clone, Copy, Debug)]
struct Deck {
    id: u64,
    key: Key,
    /// The middle of the walking surface.
    mid: [f32; 3],
    /// The deck's own X, up and Z.
    axes: [[f32; 3]; 3],
    half: [f32; 2],
    /// Walk weight at its grade: 0 where it is too steep.
    weight: u8,
    rect: Option<CellRect>,
}

/// An area's decks.
#[derive(Debug, Default)]
pub(crate) struct DeckRt {
    list: Vec<Deck>,
    /// The area's place and turn when the decks were laid.
    pose: ([f32; 3], [f32; 4]),
    /// The ground's own height and weight of every cell under a deck.
    under: BTreeMap<u32, (f32, u8)>,
}

/// [`DeckRt`] in a snapshot: cell, height, weight. The decks come from their components.
pub(crate) type SavedDecks = Vec<(u32, f32, u8)>;

impl DeckRt {
    pub fn is_empty(&self) -> bool {
        self.under.is_empty()
    }

    pub fn covers(&self, cell: u32) -> bool {
        self.under.contains_key(&cell)
    }

    pub fn save(&self) -> SavedDecks {
        self.under.iter().map(|(c, g)| (*c, g.0, g.1)).collect()
    }

    pub fn restored(saved: SavedDecks, cells: usize) -> Self {
        let cells = saved.into_iter().filter(|c| (c.0 as usize) < cells);
        Self {
            under: cells.map(|(c, h, w)| (c, (h, w))).collect(),
            ..Self::default()
        }
    }

    /// Where the ground's height and weight of a cell are kept: the grid, or here under a deck.
    pub fn ground_of<'a>(&'a mut self, g: &'a mut grid::Grid, cell: usize) -> (&'a mut f32, &'a mut u8) {
        match self.under.get_mut(&(cell as u32)) {
            Some((h, w)) => (h, w),
            None => (&mut g.height[cell], &mut g.base[cell]),
        }
    }
}

fn takes_decks(s: &Surface) -> bool {
    matches!(s.kind, Kind::Flat { two_d: false, .. }) && s.grid.layers() == 1
}

fn key_of(d: &NavDeck, t: &Transform) -> Key {
    let (p, q) = (t.translation, t.rotation);
    [p.x, p.y, p.z, q.x, q.y, q.z, q.w, d.width, d.length, d.top].map(f32::to_bits)
}

/// Lays a deck on its area.
fn lay(s: &Surface, id: u64, d: &NavDeck, t: &Transform) -> Deck {
    let p = [t.translation.x, t.translation.y, t.translation.z];
    let q = qnorm([t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w]);
    let own = qmul(qconj(s.rot), q);
    let axes = [
        qrot(own, [1.0, 0.0, 0.0]),
        qrot(own, [0.0, 1.0, 0.0]),
        qrot(own, [0.0, 0.0, 1.0]),
    ];
    let mid = s.to_local(add(p, qrot(q, [0.0, d.top, 0.0])));
    let half = [0.5 * d.width, 0.5 * d.length];
    let grade = match s.kind {
        Kind::Flat { area, .. } => area.max_grade,
        Kind::Round { .. } => 0.0,
    };
    Deck {
        id,
        key: key_of(d, t),
        mid,
        axes,
        half,
        weight: grade_weight(grade, axes[1][1]),
        rect: rect_of(s, mid, &axes, half),
    }
}

/// The cells a deck can cover, with one more all round for rounding; `None`: beside the area,
/// on edge or upside down, or of no size.
fn rect_of(s: &Surface, mid: [f32; 3], axes: &[[f32; 3]; 3], half: [f32; 2]) -> Option<CellRect> {
    let grid::Shape::Flat { w, h, cell, .. } = s.grid.shape else {
        return None;
    };
    let sized = half.iter().all(|v| *v > 0.0 && v.is_finite());
    let flat = axes[1][1] > 0.1;
    if !sized || !flat || mid.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let span = |k: usize, n: u32| -> Option<(u32, u32)> {
        let reach = axes[0][k].abs() * half[0] + axes[2][k].abs() * half[1];
        let at = |v: f32| (v / cell + 0.5 * n as f32).clamp(-2.0, n as f32 + 2.0).floor() as i64;
        let (a, b) = (at(mid[k] - reach) - 1, at(mid[k] + reach) + 1);
        (b >= 0 && a < i64::from(n)).then(|| (a.max(0) as u32, b.min(i64::from(n) - 1) as u32))
    };
    let ((i0, i1), (j0, j1)) = (span(0, w)?, span(2, h)?);
    Some([i0, j0, i1, j1])
}

impl Deck {
    /// The deck's height over a cell centre, when that lies under it.
    fn height(&self, c: [f32; 3]) -> Option<f32> {
        let up = self.axes[1];
        let (x, z) = (c[0] - self.mid[0], c[2] - self.mid[2]);
        let y = -(up[0] * x + up[2] * z) / up[1];
        let d = [x, y, z];
        // A millimetre less, so rounding never takes half of a row of centres on the very edge.
        let in_reach = |axis: usize, half: f32| dot(d, self.axes[axis]).abs() <= half - 0.001;
        let on = in_reach(0, self.half[0]) && in_reach(2, self.half[1]);
        on.then_some(self.mid[1] + y)
    }
}

/// Brings every area's decks up to date with their components, before water, obstacles and costs
/// look at the grid. Areas it changed ask for their cost table and links again there.
pub(crate) fn sync(world: &World, nav: &mut NavWorld, q: &mut NavQueries) {
    let mut found: BTreeMap<u64, Vec<(u64, NavDeck, Transform)>> = BTreeMap::new();
    for (id, d, t) in q.decks.iter(world) {
        let t = t.copied().unwrap_or_default();
        found.entry(d.surface.0).or_default().push((id.0, *d, t));
    }
    let mut changed = false;
    for (sid, s) in nav.surfaces.iter_mut() {
        let mut now = found.remove(sid).filter(|_| takes_decks(s)).unwrap_or_default();
        now.sort_by_key(|d| d.0);
        let moved = s.decks.pose != (s.pos, s.rot);
        let same = now.len() == s.decks.list.len()
            && now
                .iter()
                .zip(&s.decks.list)
                .all(|((id, d, t), old)| *id == old.id && key_of(d, t) == old.key);
        // A restored area holds covered cells and no list yet: it is laid again.
        if same && !(moved && !now.is_empty()) && !(now.is_empty() && !s.decks.is_empty()) {
            continue;
        }
        let list: Vec<Deck> = now.iter().map(|(id, d, t)| lay(s, *id, d, t)).collect();
        let all = moved || s.decks.list.is_empty() || list.is_empty();
        s.decks.pose = (s.pos, s.rot);
        changed |= put(s, list, all);
    }
    // Link ends stand on the ground: placed again when a deck changed it.
    nav.stale |= changed && !nav.links.is_empty();
}

/// Lays `list` in place of the area's decks. `all`: every covered cell is looked at, else only
/// those of decks that differ. Returns whether a cell changed.
fn put(s: &mut Surface, list: Vec<Deck>, all: bool) -> bool {
    let grid::Shape::Flat { w, cell, .. } = s.grid.shape else {
        return false;
    };
    let old = std::mem::take(&mut s.decks.list);
    let is_in = |d: &Deck, l: &[Deck]| {
        l.binary_search_by_key(&d.id, |o| o.id)
            .is_ok_and(|k| l[k].key == d.key)
    };
    let gone = old.iter().filter(|d| all || !is_in(d, &list));
    let new = list.iter().filter(|d| all || !is_in(d, &old));
    let mut look: BTreeSet<u32> = BTreeSet::new();
    for [i0, j0, i1, j1] in gone.chain(new).filter_map(|d| d.rect) {
        for j in j0..=j1 {
            look.extend((i0..=i1).map(|i| j * w + i));
        }
    }
    if all {
        look.extend(s.decks.under.keys());
    }
    let mut changed: Vec<u32> = Vec::new();
    for c in look {
        let k = c as usize;
        let centre = s.grid.centre[k];
        let (i, j) = (c % w, c / w);
        let top = list
            .iter()
            .filter(|d| {
                d.rect
                    .is_some_and(|r| r[0] <= i && i <= r[2] && r[1] <= j && j <= r[3])
            })
            .filter_map(|d| d.height(centre).map(|h| (h, d.weight)))
            .max_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let was = (s.grid.height[k], s.grid.base[k]);
        let covered = s.decks.under.contains_key(&c);
        let is = match top {
            Some(deck) => {
                s.decks.under.entry(c).or_insert(was);
                deck
            }
            None => s.decks.under.remove(&c).unwrap_or(was),
        };
        if (was.0.to_bits(), was.1, covered) != (is.0.to_bits(), is.1, top.is_some()) {
            (s.grid.height[k], s.grid.base[k]) = is;
            changed.push(c);
        }
    }
    s.decks.list = list;
    if changed.is_empty() {
        return false;
    }
    s.mark_cells(&changed);
    if let Some(water) = s.water.as_mut() {
        water.look_again(&changed);
    }
    // Costs and steps in blocks of the grid's tiles, so two far decks do not ask for all between.
    let reach = (s.clearance() / cell).ceil().max(0.0) as u32 + 1;
    for [i0, j0, i1, j1] in tile_rects(&s.grid, &changed) {
        s.repaint.rect([i0, j0, i1, j1]);
        update_ledges(
            s,
            Some([
                i0.saturating_sub(reach),
                j0.saturating_sub(reach),
                i1 + reach,
                j1 + reach,
            ]),
        );
    }
    true
}

/// The rectangles round `cells` of a flat grid, one per tile that holds any.
pub(crate) fn tile_rects(g: &grid::Grid, cells: &[u32]) -> Vec<CellRect> {
    let mut rects: BTreeMap<u32, CellRect> = BTreeMap::new();
    for &c in cells {
        let (_, i, j) = g.coords(c);
        let r = rects.entry(g.tile_of(c)).or_insert([i, j, i, j]);
        *r = [r[0].min(i), r[1].min(j), r[2].max(i), r[3].max(j)];
    }
    rects.into_values().collect()
}

/// Whether a cell under a deck is kept off for something that stands higher than a step beside it
/// (a wall, a house at the bank). A drop beside a deck closes the ground there, not the deck: a
/// narrow bridge stays open to its edges.
pub(crate) fn beside_wall(s: &Surface, c: u32, step: f32, clearance: f32) -> bool {
    let g = &s.grid;
    let top = g.height[c as usize];
    let rises = |o: u32| !s.decks.covers(o) && g.height[o as usize] - top > step;
    let next = g.nbr[c as usize].iter().any(|&o| o != grid::NONE && rises(o));
    next || g
        .cells_within(g.centre[c as usize], clearance)
        .into_iter()
        .any(|o| {
            rises(o)
                && g.nbr[o as usize]
                    .iter()
                    .any(|&n| n != grid::NONE && g.height[o as usize] - g.height[n as usize] > step)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tilted_deck_rises_along_its_length() {
        // A quarter of a right angle about X: its far end (+Z) goes down.
        let half = std::f32::consts::FRAC_PI_8;
        let q = [(0.5 * half).sin(), 0.0, 0.0, (0.5 * half).cos()];
        let axes = [
            qrot(q, [1.0, 0.0, 0.0]),
            qrot(q, [0.0, 1.0, 0.0]),
            qrot(q, [0.0, 0.0, 1.0]),
        ];
        let d = Deck {
            id: 1,
            key: [0; 10],
            mid: [0.0, 2.0, 0.0],
            axes,
            half: [1.0, 5.0],
            weight: 1,
            rect: None,
        };
        let h = d.height([0.5, 9.0, 4.0]).unwrap();
        assert!((h - (2.0 - 4.0 * half.tan())).abs() < 1e-4, "{h}");
        assert_eq!(d.height([1.1, 0.0, 0.0]), None);
        // Its shadow on the plane is shorter than it is.
        assert_eq!(d.height([0.0, 0.0, 4.8]), None);
    }
}
