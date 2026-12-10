//! Exact positions far from the origin, and views at any scale (package WLD-12, decisions
//! 0379 and 0447).
//!
//! `Transform` holds 32-bit floats: 8 km from the origin a position moves in steps of about
//! 1 mm, 1,000 km out in steps of 6 cm. An entity with [`CellPosition`] is placed in whole
//! cells of the world cells module (`WorldCells.cell_m`, the same side on all three axes),
//! and its `Transform` (or `Position`) then holds the offset from that cell's low corner.
//! An entity without it is in cell zero, as before, so a scene that never names the
//! component runs, hashes and draws exactly as it did.
//!
//! Everything that compares two places goes through one helper, [`CellPoint::minus`]: the
//! whole cells are subtracted as integers and only the small rest is a float, so two
//! entities side by side 5,000 km out are as exact as two at the origin.
//!
//! The engine keeps offsets small: after physics, [`rehome`] moves a root entity whose
//! offset left `[-cell_m / 2, 1.5 * cell_m)` on an axis into the next cell by a whole-cell
//! subtraction, which is exact in floating point for an offset in that band (Sterbenz:
//! `a - b` is exact when `b / 2 <= a <= 2 * b`). The half-cell margin also keeps an entity
//! walking along a border from changing cell every tick. Children (`ChildOf`) take their
//! parent's cell when they are placed (decision 0272's placing pass).
//!
//! Ownership in C terms: every type here is plain data passed by value (a few words, like a
//! C struct on the stack); the helpers borrow the world read-only, and [`rehome`] borrows it
//! mutably for one pass. Nothing is allocated except the id-ordered list `rehome` walks.

use crate::builtin::Position;
use crate::hierarchy::ChildOf;
use crate::module::{RayCaster, RayFilter, RayHit};
use crate::scene::SceneId;
use crate::spatial::{Transform, Vec3};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;

/// Whole cells of the world cells module (`WorldCells.cell_m` on each axis) an entity is
/// placed in. Its `Transform` (or `Position`) holds the offset from the cell's low corner.
/// Without it an entity is in cell zero. The engine moves an entity to the next cell when its
/// offset leaves the band from half a cell below the cell to half a cell above it, by an exact
/// whole-cell subtraction; children take their parent's cell. Needs `WorldCells`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CellPosition {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl CellPosition {
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    pub fn cell(&self) -> [i32; 3] {
        [self.x, self.y, self.z]
    }
}

/// The viewer's size against the world (decision 0447), on a camera, a headset rig or an
/// entity under one: at `scale` 10 a hand spans ten times as much of the world. Pointer
/// rays, grab reach, sound distances, eye distance and the camera's near and far planes are
/// multiplied by it. A missing component, or a value that is not above 0, is 1.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ViewScale {
    pub scale: f32,
}

impl Default for ViewScale {
    fn default() -> Self {
        Self { scale: 1.0 }
    }
}

impl ViewScale {
    /// The scale to use: `scale` when finite and above 0, else 1.
    pub fn get(&self) -> f32 {
        if self.scale.is_finite() && self.scale > 0.0 {
            self.scale
        } else {
            1.0
        }
    }
}

/// An anchor of the world cells module as other modules see it: its scene id, its cell, and
/// how many cells around it on each axis are live for physics (its load radius in cells).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameAnchor {
    pub id: u64,
    pub cell: [i32; 3],
    pub reach: i32,
}

/// Cell positions are on: the side of a cell, and the anchors in id order as of the end of
/// the last tick. Put in the world by the world cells module for a scene with `WorldCells`;
/// not simulation state (it is derived from `WorldCells` and the anchors).
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct CellFrame {
    pub cell_m: f32,
    pub anchors: Vec<FrameAnchor>,
}

/// A place: a whole cell and an offset from its low corner. Plain data, copied by value.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CellPoint {
    pub cell: [i32; 3],
    pub offset: [f32; 3],
}

impl CellPoint {
    pub const fn new(cell: [i32; 3], offset: [f32; 3]) -> Self {
        Self { cell, offset }
    }

    /// A point given in cell zero (how every place without a cell is read).
    pub const fn zero(offset: [f32; 3]) -> Self {
        Self { cell: [0; 3], offset }
    }

    /// Metres from the origin, in 64-bit floats (exact for any cell an `i32` holds and any
    /// `f32` cell size: both parts are exact in an `f64` and so is their sum to 1 nm at
    /// 10,000 km).
    pub fn absolute(&self, cell_m: f32) -> [f64; 3] {
        let c = f64::from(cell_m);
        std::array::from_fn(|i| f64::from(self.cell[i]) * c + f64::from(self.offset[i]))
    }

    /// The point at `p` metres from the origin: the cell holding it and the offset in it.
    pub fn from_absolute(p: [f64; 3], cell_m: f32) -> Self {
        let c = f64::from(cell_m);
        let mut out = Self::default();
        for (i, v) in p.into_iter().enumerate() {
            // `as` saturates and turns NaN into 0: a broken input lands in a valid cell.
            let cell = (v / c).floor() as i32;
            out.cell[i] = cell;
            out.offset[i] = (v - f64::from(cell) * c) as f32;
        }
        out
    }

    /// `self - other`, in metres, as a small vector: the cells are subtracted as integers,
    /// then the offsets, both in `f64`, and only the result is rounded to `f32`. Two points
    /// side by side are as exact as at the origin, however far out they are.
    pub fn minus(&self, other: &CellPoint, cell_m: f32) -> [f32; 3] {
        let c = f64::from(cell_m);
        std::array::from_fn(|i| {
            let cells = i64::from(self.cell[i]) - i64::from(other.cell[i]);
            (cells as f64 * c + (f64::from(self.offset[i]) - f64::from(other.offset[i]))) as f32
        })
    }

    /// This point moved by `d` metres, kept in the same cell (call [`CellPoint::settled`] to
    /// move it into the cell it reached).
    pub fn plus(&self, d: [f32; 3]) -> Self {
        Self {
            cell: self.cell,
            offset: std::array::from_fn(|i| self.offset[i] + d[i]),
        }
    }

    /// The same place with its offset brought back into its cell's band (see [`rehome`]).
    pub fn settled(&self, cell_m: f32) -> Self {
        let mut p = *self;
        for (c, o) in p.cell.iter_mut().zip(p.offset.iter_mut()) {
            settle_axis(c, o, cell_m);
        }
        p
    }
}

/// Brings `off` back into `[-cell_m / 2, 1.5 * cell_m)` by whole cells; returns true when
/// the cell changed. One cell at a time is an exact subtraction; a jump of more than two
/// cells (a teleport) takes the whole cells off at once in `f64` and is exact to the
/// rounding of the result.
fn settle_axis(cell: &mut i32, off: &mut f32, cell_m: f32) -> bool {
    let lo = -0.5 * cell_m;
    let hi = 1.5 * cell_m;
    if !off.is_finite() || (*off >= lo && *off < hi) {
        return false;
    }
    let before = *cell;
    if *off >= hi && *off <= 2.0 * cell_m {
        *off -= cell_m;
        *cell = cell.saturating_add(1);
    } else if *off < lo && *off >= -2.0 * cell_m {
        *off += cell_m;
        *cell = cell.saturating_sub(1);
    } else {
        let c = f64::from(cell_m);
        let n = (f64::from(*off) / c).floor();
        *off = (f64::from(*off) - n * c) as f32;
        *cell = cell.saturating_add(n as i32);
    }
    *cell != before
}

/// [`CellRayCaster`]: world, the ray's start as a cell and an offset, direction (need not be
/// unit length), maximum distance, filter. The hit point comes back as an offset in the
/// start's cell.
pub type CellRayFn = fn(&World, CellPoint, [f32; 3], f32, RayFilter) -> Option<RayHit>;

/// A ray cast that knows cells, offered by the physics module (decision 0379): it casts in
/// the physics world of the group nearest the start. Inserted in the physics module's `init`;
/// not simulation state.
#[derive(Resource, Clone, Copy)]
pub struct CellRayCaster(pub CellRayFn);

/// Casts a ray from `from`. With cell positions on it goes through [`CellRayCaster`] and the
/// hit point is an offset in `from`'s cell; otherwise through the plain `RayCaster`, with
/// `from`'s offset as the start (cell zero).
pub fn raycast(world: &World, from: CellPoint, dir: [f32; 3], max: f32, filter: RayFilter) -> Option<RayHit> {
    if cell_m(world).is_some()
        && let Some(c) = world.get_resource::<CellRayCaster>()
    {
        return (c.0)(world, from, dir, max, filter);
    }
    let c = world.get_resource::<RayCaster>()?;
    (c.0)(world, from.offset, dir, max, filter)
}

/// The side of a cell when cell positions are on (the world has a [`CellFrame`]).
pub fn cell_m(world: &World) -> Option<f32> {
    world.get_resource::<CellFrame>().map(|f| f.cell_m)
}

/// Where an entity is: its cell (zero without [`CellPosition`]) and its `Position`, else its
/// `Transform`'s translation. `None` for an entity with neither.
pub fn point_of(world: &World, e: Entity) -> Option<CellPoint> {
    let offset = match (world.get::<Position>(e), world.get::<Transform>(e)) {
        (Some(p), _) => [p.x, p.y, p.z],
        (None, Some(t)) => [t.translation.x, t.translation.y, t.translation.z],
        (None, None) => return None,
    };
    let cell = world.get::<CellPosition>(e).map_or([0; 3], |c| c.cell());
    Some(CellPoint { cell, offset })
}

/// The vector from entity `from` to entity `to` in metres, exact however far both are from
/// the origin. Without cell positions it is the plain difference of their translations.
pub fn relative(world: &World, from: Entity, to: Entity) -> Option<[f32; 3]> {
    let a = point_of(world, from)?;
    let b = point_of(world, to)?;
    Some(b.minus(&a, cell_m(world).unwrap_or(1.0)))
}

/// The cell of entity `e` (zero without [`CellPosition`]).
pub fn cell_of(world: &World, e: Entity) -> [i32; 3] {
    world.get::<CellPosition>(e).map_or([0; 3], |c| c.cell())
}

/// The view scale of entity `e`: its own [`ViewScale`], else the nearest one up its chain of
/// `ChildOf` parents, else 1. A chain longer than 64 links counts as none.
pub fn view_scale(world: &World, e: Entity) -> f32 {
    if world.components().component_id::<ViewScale>().is_none() {
        return 1.0;
    }
    let mut at = e;
    for _ in 0..64 {
        if let Some(s) = world.get::<ViewScale>(at) {
            return s.get();
        }
        let Some(c) = world.get::<ChildOf>(at) else {
            return 1.0;
        };
        let parent = c.parent.0;
        let found = world
            .iter_entities()
            .find(|r| r.get::<SceneId>().is_some_and(|id| id.0 == parent))
            .map(|r| r.id());
        match found {
            Some(p) => at = p,
            None => return 1.0,
        }
    }
    1.0
}

/// Moves root entities (no `ChildOf`) whose offset left their cell's band into the cell they
/// reached, in id order, by exact whole-cell steps. Runs after physics and before the second
/// placing of children, so children are placed from the moved parent in the same tick. Costs
/// one missing-resource check in a world without [`CellFrame`].
pub fn rehome(world: &mut World) {
    let Some(cell_m) = cell_m(world) else {
        return;
    };
    if !(cell_m.is_finite() && cell_m > 0.0) {
        return;
    }
    let mut q = world.query_filtered::<(
        &SceneId,
        &mut CellPosition,
        Option<&mut Position>,
        Option<&mut Transform>,
    ), Without<ChildOf>>();
    // Each entity is moved by its own values only, so the order changes nothing; the query
    // order is still deterministic for a given world.
    for (_, mut cell, p, t) in q.iter_mut(world) {
        let mut c = cell.cell();
        match (p, t) {
            (Some(mut p), t) => {
                let mut off = [p.x, p.y, p.z];
                if settle(&mut c, &mut off, cell_m) {
                    let shift = shift_of(cell.cell(), c, cell_m);
                    p.x = off[0];
                    p.y = off[1];
                    p.z = off[2];
                    // A `Transform` beside a `Position` follows it by the same whole cells.
                    if let Some(mut t) = t {
                        t.translation = Vec3::new(
                            t.translation.x - shift[0],
                            t.translation.y - shift[1],
                            t.translation.z - shift[2],
                        );
                    }
                    *cell = CellPosition::new(c[0], c[1], c[2]);
                }
            }
            (None, Some(mut t)) => {
                let mut off = [t.translation.x, t.translation.y, t.translation.z];
                if settle(&mut c, &mut off, cell_m) {
                    t.translation = Vec3::new(off[0], off[1], off[2]);
                    *cell = CellPosition::new(c[0], c[1], c[2]);
                }
            }
            (None, None) => {}
        }
    }
}

fn settle(cell: &mut [i32; 3], off: &mut [f32; 3], cell_m: f32) -> bool {
    let mut moved = false;
    for i in 0..3 {
        moved |= settle_axis(&mut cell[i], &mut off[i], cell_m);
    }
    moved
}

/// Metres from cell `from` to cell `to`, per axis.
fn shift_of(from: [i32; 3], to: [i32; 3], cell_m: f32) -> [f32; 3] {
    std::array::from_fn(|i| ((i64::from(to[i]) - i64::from(from[i])) as f64 * f64::from(cell_m)) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_cell_steps_are_exact() {
        let m = 1000.0f32;
        // Every offset in the band a single step leaves comes back exactly.
        for off in [1500.0f32, 1_500.000_1, 1999.999, 1_734.567_9] {
            let (mut c, mut o) = (7, off);
            assert!(settle_axis(&mut c, &mut o, m));
            assert_eq!((c, o), (8, off - m));
            assert_eq!(o + m, off, "the step back gives the same bits");
        }
        for off in [-500.000_06f32, -999.0, -1234.5] {
            let (mut c, mut o) = (-3, off);
            assert!(settle_axis(&mut c, &mut o, m));
            assert_eq!(c, -4);
            assert_eq!(o - m, off);
        }
        let (mut c, mut o) = (0, 999.0f32);
        assert!(!settle_axis(&mut c, &mut o, m));
        let (mut c, mut o) = (0, -499.0f32);
        assert!(!settle_axis(&mut c, &mut o, m));
    }

    #[test]
    fn teleports_land_in_the_right_cell() {
        let (mut c, mut o) = (0, 12_345.5f32);
        assert!(settle_axis(&mut c, &mut o, 1000.0));
        assert_eq!((c, o), (12, 345.5));
        let (mut c, mut o) = (0, -7_000.25f32);
        assert!(settle_axis(&mut c, &mut o, 1000.0));
        assert_eq!((c, o), (-8, 999.75));
    }

    #[test]
    fn far_points_subtract_exactly() {
        let m = 1000.0;
        // 5,000 km out: in f32 the absolute coordinates would be 0.5 m apart steps.
        let a = CellPoint::new([5000, 0, -5000], [0.25, 1.0, 999.875]);
        let b = CellPoint::new([5001, 0, -5000], [0.125, 1.5, 999.75]);
        assert_eq!(b.minus(&a, m), [999.875, 0.5, -0.125]);
        let abs = a.absolute(m);
        assert_eq!(abs, [5_000_000.25, 1.0, -4_999_000.125]);
        assert_eq!(CellPoint::from_absolute(abs, m), a);
        assert_eq!(
            a.plus([1000.5, 0.0, 0.0]).settled(m).cell,
            a.cell,
            "inside the band: kept"
        );
        assert_eq!(a.plus([1600.0, 0.0, 0.0]).settled(m).cell, [5001, 0, -5000]);
    }

    #[test]
    fn view_scale_defaults_to_one() {
        assert_eq!(ViewScale { scale: 0.0 }.get(), 1.0);
        assert_eq!(ViewScale { scale: f32::NAN }.get(), 1.0);
        assert_eq!(ViewScale { scale: 1e4 }.get(), 1e4);
    }
}
