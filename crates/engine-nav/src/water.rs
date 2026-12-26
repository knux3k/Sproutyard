//! Water depth read into a walking area (decision 0951): [`NavWater`] beside a flat 3D
//! [`crate::NavArea`] of one floor makes its cells dearer where water stands on them, or closes
//! them, in bands of depth.
//!
//! Depths come through the core fluid seam ([`FluidAccess`]), so navigation does not know the
//! fluid module. A pass goes over the area's cells in order, a capped number a tick, in the
//! effects stage (after the fluid stepped), and notes the cells whose band is another one now.
//! The navigation step after the pass's end puts them all in force at once: a shoreline that
//! moves all the time makes a crowd's fields and tile graph again at most once a pass. A cell goes
//! deeper at the first pass that finds it so, and back only when every pass of
//! [`NavWater::settle`] seconds found it shallower: under waves a shore keeps its deepest band
//! and stops changing.
//!
//! Memory: a `Surface` owns its [`WaterRt`]: four bytes a cell (the band in force, and how long
//! the cell was found shallower) and the pass's changes, never more than one a cell. A read
//! borrows the world immutably.

use crate::decks::tile_rects;
use crate::{Kind, NavQueries, NavWorld, Surface};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::builtin::{DEFAULT_DT, FixedStep, SimClock};
use engine_core::module::FluidAccess;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Cells read per tick when [`NavWater::cells_per_tick`] is 0.
pub const DEFAULT_CELLS_PER_TICK: u32 = 4096;
/// Bands of one area at most; more are left out, the deepest first.
pub const MAX_BANDS: usize = 4;

/// Beside a flat 3D `NavArea` of one floor (decision 0951): cells under water cost more to walk or
/// are closed, by how deep the water stands above the cell's own ground (a bridge over the water
/// stays dry). Follows the water: the whole area is read in turn, `cells_per_tick` cells a tick,
/// and what changed counts from the end of each round. Reads the fluid field the scripts' fluid
/// calls read (the lowest scene id); cells off the field are dry. A `NavDeck` keeps the cells of
/// a bridge out of the water under it. No effect on a round surface, a
/// 2D area or one with `NavFloors`.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct NavWater {
    /// At most 4, each from a depth on: the deepest one reached counts.
    pub bands: Vec<NavWaterBand>,
    /// Metres the water must fall below a band's depth before a cell leaves the band, so waves
    /// at a band's edge change nothing.
    pub hysteresis: f32,
    /// Seconds a cell must be found shallower before it leaves its band (0: at the next round).
    /// Longer than the time between two waves, or cells on a shore change with every wave and
    /// make routes again. A cell that comes back soon after waits four times as long the next time,
    /// up to 16 times as long.
    pub settle: f32,
    /// Cells read per tick at most (0: 4,096).
    pub cells_per_tick: u32,
}

impl Default for NavWater {
    fn default() -> Self {
        Self {
            bands: vec![
                NavWaterBand {
                    depth: 0.2,
                    cost: 3.0,
                },
                NavWaterBand {
                    depth: 0.8,
                    cost: 0.0,
                },
            ],
            hysteresis: 0.05,
            settle: 5.0,
            cells_per_tick: 0,
        }
    }
}

/// One band of a [`NavWater`].
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct NavWaterBand {
    /// Metres of water from which the band counts (above 0).
    pub depth: f32,
    /// Times what the cell costs without water (ground and `NavCost`), 0.1 to 50; 0 closes it.
    pub cost: f32,
}

/// A band as cells use it: from which depth, and the percent it multiplies by (0: closed).
#[derive(Clone, Copy, Debug)]
struct Band {
    depth: f32,
    pct: u16,
}

/// How a cell settles after it was deeper.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Calm {
    /// Passes in a row that found it shallower, and the deepest band they found.
    passes: u16,
    band: u8,
    /// Times it came back soon after it had settled: each makes the passes it needs four times
    /// as many, so a wave that passes between two reads is learnt.
    back: u8,
    /// The tick it last went shallower.
    left: u32,
}

/// Most times counted: 16 times the settling time.
const MAX_BACK: u8 = 2;

/// An area's water runtime.
#[derive(Debug, Default)]
pub(crate) struct WaterRt {
    /// The component as last seen; `None` until the first look after a build or a restore.
    spec: Option<NavWater>,
    /// The spec's bands, shallow to deep.
    bands: Vec<Band>,
    /// Per cell: the band in force, 0 dry, else its place in `bands` plus 1.
    now: Vec<u8>,
    calm: Vec<Calm>,
    /// Cells whose ground changed under the water (a deck came or went), read next at once.
    again: Vec<u32>,
    /// What reading those found, put in force at the next step whatever the pass does.
    jumps: Vec<(u32, u8)>,
    /// What the pass under way found: cell and new band, in cell order.
    changes: Vec<(u32, u8)>,
    /// The next cell the pass reads; past the last one it waits to be put in force.
    at: u32,
    /// The next read goes over the whole area at once (just built, or its bands changed).
    all: bool,
    /// Cells in a band that is open and costs other than normal.
    costly: u32,
}

type SavedSpec = (Vec<(f32, f32)>, f32, f32, u32);

/// [`WaterRt`] in a snapshot: the bands in force as runs (band, cells).
#[derive(Serialize, Deserialize)]
pub(crate) struct SavedWater {
    /// The component's numbers the rest was read by: bands (depth, cost), hysteresis, settling
    /// time and cells a tick. `None`: not taken up yet.
    spec: Option<SavedSpec>,
    now: Vec<(u8, u32)>,
    calm: Vec<(Calm, u32)>,
    again: Vec<u32>,
    jumps: Vec<(u32, u8)>,
    changes: Vec<(u32, u8)>,
    at: u32,
    all: bool,
}

impl WaterRt {
    pub fn new(cells: usize) -> Self {
        Self {
            now: vec![0; cells],
            calm: vec![Calm::default(); cells],
            all: true,
            ..Self::default()
        }
    }

    /// The ground of `cells` is another one: they are read next, beside the pass.
    pub fn look_again(&mut self, cells: &[u32]) {
        self.again.extend_from_slice(cells);
        self.again.sort_unstable();
        self.again.dedup();
    }

    pub fn save(&self) -> SavedWater {
        // Copies: the snapshot keeps the pass as it stands while the world runs on.
        let spec = self.spec.as_ref().map(|w| {
            let bands = w.bands.iter().map(|b| (b.depth, b.cost)).collect();
            (bands, w.hysteresis, w.settle, w.cells_per_tick)
        });
        SavedWater {
            spec,
            now: runs(&self.now),
            calm: runs(&self.calm),
            again: self.again.clone(),
            jumps: self.jumps.clone(),
            changes: self.changes.clone(),
            at: self.at,
            all: self.all,
        }
    }

    /// The runtime a snapshot holds, or a new one when it is not of an area of `cells` cells.
    pub fn restored(saved: Option<SavedWater>, cells: usize) -> Self {
        let read = |s: SavedWater| -> Option<Self> {
            let known = |c: &u32| (*c as usize) < cells;
            let mut cell = s.changes.iter().chain(&s.jumps).map(|c| &c.0).chain(&s.again);
            if !cell.all(known) {
                return None;
            }
            let spec = s
                .spec
                .map(|(bands, hysteresis, settle, cells_per_tick)| NavWater {
                    bands: bands
                        .into_iter()
                        .map(|(depth, cost)| NavWaterBand { depth, cost })
                        .collect(),
                    hysteresis,
                    settle,
                    cells_per_tick,
                });
            Some(Self {
                bands: spec.as_ref().map(bands_of).unwrap_or_default(),
                spec,
                now: unrun(s.now, cells)?,
                calm: unrun(s.calm, cells)?,
                again: s.again,
                jumps: s.jumps,
                changes: s.changes,
                at: s.at,
                all: s.all,
                ..Self::default()
            })
        };
        saved.and_then(read).unwrap_or_else(|| Self::new(cells))
    }

    /// Whether any cell's cost is multiplied, so the area needs a cost table.
    pub fn costs(&self) -> bool {
        self.costly > 0
    }

    /// A cell's cost in percent with its water (a closed cell keeps its own: it is blocked).
    #[inline]
    pub fn over(&self, cell: usize, pct: u16) -> u16 {
        match self.now.get(cell).map(|&b| self.pct(b)) {
            Some(f) if f != 0 && f != 100 => (u32::from(pct) * u32::from(f) / 100).clamp(10, 5000) as u16,
            _ => pct,
        }
    }

    /// Percent of band `b`; 0 closes.
    #[inline]
    fn pct(&self, b: u8) -> u16 {
        match b {
            0 => 100,
            b => self.bands.get(b as usize - 1).map_or(100, |b| b.pct),
        }
    }

    fn is_costly(&self, b: u8) -> bool {
        !matches!(self.pct(b), 0 | 100)
    }

    /// The band of a cell in band `cur` under `depth` metres: the deepest one reached, kept
    /// until the water is `hysteresis` below it.
    fn band(&self, cur: u8, depth: f32, hysteresis: f32) -> u8 {
        let reached = self.bands.iter().filter(|b| depth >= b.depth).count() as u8;
        let kept = |b: &&Band| depth >= (b.depth - hysteresis).max(MIN_DEPTH);
        let held = self.bands.iter().filter(kept).count() as u8;
        cur.clamp(reached, held.max(reached))
    }
}

/// Runs of equal values, each with its length.
fn runs<T: Copy + PartialEq>(v: &[T]) -> Vec<(T, u32)> {
    v.chunk_by(|a, b| a == b)
        .map(|r| (r[0], r.len() as u32))
        .collect()
}

/// [`runs`] back into `cells` values; `None` when they are of another number. Counted before
/// anything is made: a broken file must not ask for more than the area.
fn unrun<T: Copy>(runs: Vec<(T, u32)>, cells: usize) -> Option<Vec<T>> {
    if runs.iter().map(|r| u64::from(r.1)).sum::<u64>() != cells as u64 {
        return None;
    }
    let mut out = Vec::with_capacity(cells);
    for (v, n) in runs {
        out.resize(out.len() + n as usize, v);
    }
    Some(out)
}

/// Water below this is none, whatever a band says (metres).
const MIN_DEPTH: f32 = 0.001;

fn bands_of(w: &NavWater) -> Vec<Band> {
    let mut out: Vec<Band> = w
        .bands
        .iter()
        .filter(|b| b.depth.is_finite() && b.cost.is_finite())
        .map(|b| Band {
            depth: b.depth.max(MIN_DEPTH),
            pct: if b.cost <= 0.0 {
                0
            } else {
                (b.cost.clamp(0.1, 50.0) * 100.0).round() as u16
            },
        })
        .collect();
    out.sort_by(|a, b| a.depth.total_cmp(&b.depth));
    out.truncate(MAX_BANDS);
    out
}

fn takes_water(s: &Surface) -> bool {
    matches!(s.kind, Kind::Flat { two_d: false, .. }) && s.grid.layers() == 1
}

/// Puts what a restored area had in force back into its grid.
pub(crate) fn restamp(s: &mut Surface) {
    let Some(rt) = s.water.as_mut() else {
        return;
    };
    for (c, &b) in rt.now.iter().enumerate() {
        if rt.pct(b) == 0 {
            s.grid.blocks[c] = s.grid.blocks[c].saturating_add(1);
        }
    }
    rt.costly = rt.now.iter().filter(|&&b| rt.is_costly(b)).count() as u32;
}

/// First in the navigation step: areas take up, change or drop their [`NavWater`].
pub(crate) fn take_up(world: &World, nav: &mut NavWorld, q: &mut NavQueries) {
    let specs: BTreeMap<u64, &NavWater> = q.water.iter(world).map(|(id, w)| (id.0, w)).collect();
    if specs.is_empty() && nav.surfaces.values().all(|s| s.water.is_none()) {
        return;
    }
    for (id, s) in nav.surfaces.iter_mut() {
        let spec = specs.get(id).copied().filter(|_| takes_water(s));
        let Some(spec) = spec else {
            if let Some(old) = s.water.take() {
                drop_water(s, &old);
            }
            continue;
        };
        let cells = s.grid.cells();
        let mut rt = s.water.take().unwrap_or_else(|| WaterRt::new(cells));
        if rt.spec.as_ref() != Some(spec) {
            if rt.spec.is_some() {
                // Other numbers: everything is read again, at once.
                drop_water(s, &rt);
                rt = WaterRt::new(cells);
            }
            rt.bands = bands_of(spec);
            // A copy, to see an edit of the component by.
            rt.spec = Some(spec.clone());
        }
        s.water = Some(rt);
    }
}

/// Takes an area's water away: its closed cells open, its costs are painted without it.
fn drop_water(s: &mut Surface, rt: &WaterRt) {
    let mut opened = Vec::new();
    for (c, &b) in rt.now.iter().enumerate() {
        if rt.pct(b) == 0 {
            s.grid.blocks[c] = s.grid.blocks[c].saturating_sub(1);
            opened.push(c as u32);
        }
    }
    if rt.costs() {
        s.repaint.whole();
    }
    s.mark_cells(&opened);
}

/// Before the costs are painted: puts in force what a pass that ended found, and what cells with
/// other ground were read as.
pub(crate) fn advance(nav: &mut NavWorld) {
    for s in nav.surfaces.values_mut() {
        let Some(mut rt) = s.water.take() else {
            continue;
        };
        if !rt.jumps.is_empty() {
            let jumps = std::mem::take(&mut rt.jumps);
            put_in_force(s, &mut rt, jumps);
        }
        if rt.at as usize >= s.grid.cells() {
            rt.at = 0;
            let changes = std::mem::take(&mut rt.changes);
            put_in_force(s, &mut rt, changes);
        }
        s.water = Some(rt);
    }
}

fn put_in_force(s: &mut Surface, rt: &mut WaterRt, changes: Vec<(u32, u8)>) {
    let (mut turned, mut dearer) = (Vec::new(), Vec::new());
    for (c, b) in changes {
        let old = std::mem::replace(&mut rt.now[c as usize], b);
        let calm = &mut rt.calm[c as usize];
        (calm.passes, calm.band) = (0, 0);
        let (was, is) = (rt.pct(old), rt.pct(b));
        if was == is {
            continue;
        }
        let blocks = &mut s.grid.blocks[c as usize];
        if is == 0 {
            *blocks = blocks.saturating_add(1);
            turned.push(c);
        } else if was == 0 {
            *blocks = blocks.saturating_sub(1);
            turned.push(c);
        }
        rt.costly = rt.costly + u32::from(rt.is_costly(b)) - u32::from(rt.is_costly(old));
        dearer.push(c);
    }
    // Costs are painted tile by tile: a shoreline's cells are many and near each other.
    for r in tile_rects(&s.grid, &dearer) {
        s.repaint.rect(r);
    }
    s.mark_cells(&turned);
}

/// Buffers [`read`] reuses over the areas of one call.
#[derive(Default)]
struct Buffers {
    points: Vec<[f32; 2]>,
    cells: Vec<u32>,
    /// Places in `points` with water that counts, and the points there.
    wet: Vec<u32>,
    wet_points: Vec<[f32; 2]>,
    found: Vec<Option<f32>>,
    over: Vec<f32>,
}

/// Points asked for in one call of the seam.
const CHUNK: usize = 4096;

/// Reads the next cells of every area's pass (effects stage).
pub(crate) fn read(world: &World, nav: &mut NavWorld) {
    if nav.surfaces.values().all(|s| s.water.is_none()) {
        return;
    }
    let access = world.get_resource::<FluidAccess>().copied();
    let dt = world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt);
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick) as u32;
    let mut buf = Buffers::default();
    for s in nav.surfaces.values_mut().filter(|s| !s.pending) {
        let Some(mut rt) = s.water.take() else {
            continue;
        };
        read_area(world, access.as_ref(), s, &mut rt, (tick, dt), &mut buf);
        s.water = Some(rt);
    }
}

fn read_area(
    world: &World,
    access: Option<&FluidAccess>,
    s: &Surface,
    rt: &mut WaterRt,
    (tick, dt): (u32, f32),
    buf: &mut Buffers,
) {
    let Some((cap, hysteresis, settle)) = rt
        .spec
        .as_ref()
        .map(|w| (w.cells_per_tick, w.hysteresis, w.settle))
    else {
        return;
    };
    let hysteresis = if hysteresis > 0.0 { hysteresis } else { 0.0 };
    let cells = s.grid.cells();
    let cap = match cap {
        0 => DEFAULT_CELLS_PER_TICK as usize,
        n => n as usize,
    };
    // How many passes in a row the settling time is: a pass takes whole ticks.
    let pass_ticks = cells.div_ceil(cap).max(1) as u64;
    let passes = (settle / (pass_ticks as f32 * dt.max(1e-6)))
        .ceil()
        .clamp(1.0, f32::from(u16::MAX)) as u16;
    // The least water that can put a cell in a band or keep it in one.
    let least = rt
        .bands
        .first()
        .map_or(f32::MAX, |b| (b.depth - hysteresis).max(MIN_DEPTH));
    let first = std::mem::replace(&mut rt.all, false);
    let from = rt.at as usize;
    let to = if first {
        cells
    } else {
        from.saturating_add(cap).min(cells)
    };
    for start in (from..to).step_by(CHUNK) {
        let end = (start + CHUNK).min(to);
        let list = start as u32..end as u32;
        depths(world, access, s, list.clone(), least, buf);
        for (c, &depth) in list.zip(&buf.over) {
            let k = c as usize;
            let cur = rt.now[k];
            // Most cells of most areas: dry, and still dry.
            if cur == 0 && depth < least {
                continue;
            }
            let b = rt.band(cur, depth, hysteresis);
            let calm = &mut rt.calm[k];
            let needs = passes.saturating_mul(1 << (2 * calm.back));
            if b < cur {
                calm.passes = calm.passes.saturating_add(1);
                calm.band = calm.band.max(b);
                if calm.passes >= needs {
                    calm.left = tick;
                    rt.changes.push((c, calm.band));
                }
                continue;
            }
            (calm.passes, calm.band) = (0, 0);
            if b > cur {
                // Back within four times what it had waited: it left too early.
                let soon = u64::from(needs) * pass_ticks * 4;
                let early = calm.left > 0 && u64::from(tick.saturating_sub(calm.left)) <= soon;
                calm.back = if early { (calm.back + 1).min(MAX_BACK) } else { 0 };
                calm.left = 0;
                rt.changes.push((c, b));
            }
        }
    }
    rt.at = to as u32;
    if !rt.again.is_empty() {
        let again = std::mem::take(&mut rt.again);
        // What the pass found of them was over the old ground.
        rt.changes.retain(|c| again.binary_search(&c.0).is_err());
        for list in again.chunks(CHUNK) {
            depths(world, access, s, list.iter().copied(), least, buf);
            for (&c, &depth) in list.iter().zip(&buf.over) {
                rt.jumps.push((c, rt.band(0, depth, hysteresis)));
            }
        }
    }
}

/// Water over the ground of `cells`, into `buf.over`. Exact from `least` metres on; below, only
/// that it is less.
fn depths(
    world: &World,
    access: Option<&FluidAccess>,
    s: &Surface,
    cells: impl Iterator<Item = u32>,
    least: f32,
    buf: &mut Buffers,
) {
    buf.points.clear();
    buf.cells.clear();
    for c in cells {
        let at = s.grid.centre[c as usize];
        let p = s.to_world([at[0], 0.0, at[2]]);
        buf.points.push([p[0], p[2]]);
        buf.cells.push(c);
    }
    buf.found.clear();
    buf.found.resize(buf.points.len(), None);
    if let Some(a) = access {
        (a.depths)(world, &buf.points, &mut buf.found);
    }
    buf.over.clear();
    buf.over.extend(buf.found.iter().map(|d| d.unwrap_or(0.0)));
    buf.wet.clear();
    buf.wet
        .extend((0..buf.over.len() as u32).filter(|&k| buf.over[k as usize] >= least));
    let Some(a) = access.filter(|_| !buf.wet.is_empty()) else {
        return;
    };
    // Over the cell's own ground: a deck lies above the water under it.
    buf.wet_points.clear();
    buf.wet_points
        .extend(buf.wet.iter().map(|&k| buf.points[k as usize]));
    buf.found.clear();
    buf.found.resize(buf.wet.len(), None);
    (a.surfaces)(world, &buf.wet_points, &mut buf.found);
    for (&k, surface) in buf.wet.iter().zip(&buf.found) {
        let c = buf.cells[k as usize] as usize;
        let at = s.grid.centre[c];
        let ground = s.to_world([at[0], s.grid.height[c], at[2]])[1];
        let over = &mut buf.over[k as usize];
        *over = over.min(surface.unwrap_or(f32::MIN) - ground);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_goes_deeper_at_a_band_and_back_below_its_hysteresis() {
        let spec = NavWater {
            // Out of order, one not a number, and one too many.
            bands: [
                (0.8, 0.0),
                (0.2, 3.0),
                (f32::NAN, 9.0),
                (0.5, 6.0),
                (2.0, 0.0),
                (3.0, 1.0),
            ]
            .map(|(depth, cost)| NavWaterBand { depth, cost })
            .to_vec(),
            ..NavWater::default()
        };
        let rt = WaterRt {
            bands: bands_of(&spec),
            ..WaterRt::default()
        };
        let pct: Vec<u16> = rt.bands.iter().map(|b| b.pct).collect();
        assert_eq!(pct, [300, 600, 0, 0]);
        let mut cur = 0;
        for (depth, want) in [
            (0.19, 0),
            (0.2, 1),
            (0.16, 1),
            (0.14, 0),
            (0.9, 3),
            (0.76, 3),
            (0.74, 2),
            (0.47, 2),
            (0.0, 0),
            (-1.0, 0),
        ] {
            cur = rt.band(cur, depth, 0.05);
            assert_eq!(cur, want, "at {depth}");
        }
        // A hysteresis deeper than the first band still lets a dry cell dry.
        assert_eq!(rt.band(1, 0.1, 5.0), 1);
        assert_eq!(rt.band(1, 0.0, 5.0), 0);
    }

    #[test]
    fn a_snapshot_that_does_not_fit_starts_again() {
        let mut rt = WaterRt::new(10);
        rt.now[3] = 2;
        rt.changes.push((4, 1));
        (rt.at, rt.all) = (7, false);
        let back = WaterRt::restored(Some(rt.save()), 10);
        assert_eq!((&back.now, &back.changes, back.at), (&rt.now, &rt.changes, 7));
        // Too many cells, too few, and a change of a cell that is not there.
        for (cells, change) in [(u32::MAX, 1), (9, 1), (10, 10)] {
            let bad = SavedWater {
                now: vec![(0, cells)],
                changes: vec![(change, 1)],
                ..WaterRt::new(10).save()
            };
            assert!(WaterRt::restored(Some(bad), 10).changes.is_empty(), "{cells}");
        }
    }
}
