//! The ground seam (decisions 0333, 0430): how simulation modules read the ground without
//! depending on the module that makes it.
//!
//! A ground module (terrain, WLD-3) inserts [`GroundAccess`] in its `init`; readers (fluids,
//! decision 0719; navigation, NAV-6) look it up and call its plain functions. Neither crate
//! links the other, and each runs without the other: no resource, no ground.
//!
//! Units are whole millimetres in world X and Z, so a read gives the same integers on every
//! machine. A read asks for a rectangle of samples at the reader's own cell size and writes
//! them into the reader's own slice (no allocation per read). The resource is a table of
//! function pointers, not simulation state: it is not in the scene, the schema or the hash.

use bevy_ecs::prelude::*;

use crate::round::{FACES, Sphere, round_world};

/// A sample that lies on no ground.
pub const NO_GROUND: i64 = i64::MIN;

/// A rectangle of samples: sample `(i, j)` is the centre of the cell whose corner is at
/// world `(x_mm + i * cell_mm, z_mm + j * cell_mm)`. Samples go row after row: `j` along +Z,
/// `i` along +X, so sample `(i, j)` is at index `j * columns + i`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroundRead {
    pub x_mm: i64,
    pub z_mm: i64,
    /// Cell side, at least 1.
    pub cell_mm: i64,
    pub columns: usize,
    pub rows: usize,
}

impl GroundRead {
    /// Samples the read writes.
    pub fn len(&self) -> usize {
        self.columns.saturating_mul(self.rows)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A world rectangle in millimetres: X from `x_mm` to `x_mm + width_mm`, Z likewise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GroundRect {
    pub x_mm: i64,
    pub z_mm: i64,
    pub width_mm: i64,
    pub depth_mm: i64,
}

impl GroundRect {
    /// This changed rectangle as a reader with cells of `cell_mm` must read it again: one cell
    /// wider on every side (decision 0997). Cells as coarse as a tile's coarse samples get heights
    /// blended between those samples, so a changed vertex moves them up to a coarse step away,
    /// which is never more than such a reader's cell.
    pub fn for_cells(&self, cell_mm: i64) -> GroundRect {
        let c = cell_mm.max(0);
        GroundRect {
            x_mm: self.x_mm.saturating_sub(c),
            z_mm: self.z_mm.saturating_sub(c),
            width_mm: self.width_mm.saturating_add(c.saturating_mul(2)),
            depth_mm: self.depth_mm.saturating_add(c.saturating_mul(2)),
        }
    }

    /// The smallest rectangle holding both (no overflow: sides saturate).
    pub fn union(&self, o: &GroundRect) -> GroundRect {
        let x0 = self.x_mm.min(o.x_mm);
        let z0 = self.z_mm.min(o.z_mm);
        let x1 = self
            .x_mm
            .saturating_add(self.width_mm)
            .max(o.x_mm.saturating_add(o.width_mm));
        let z1 = self
            .z_mm
            .saturating_add(self.depth_mm)
            .max(o.z_mm.saturating_add(o.depth_mm));
        GroundRect {
            x_mm: x0,
            z_mm: z0,
            width_mm: x1.saturating_sub(x0),
            depth_mm: z1.saturating_sub(z0),
        }
    }
}

/// Changes of the ground in the order they were made, each with a number (decision 0897).
///
/// [`GroundChangedFn`] lists what changed since the end of the last tick, so a reader that
/// runs before a change in the same tick never sees it: the list is cleared at the end of the
/// tick. A reader that keeps the number it has read up to asks this log for what came after
/// that ([`GroundLog::since`]) and sees every change once, wherever in the tick it was made.
///
/// The ground module inserts the log in its `init`, pushes each change, calls
/// [`GroundLog::end_tick`] at the end of a tick and saves the log with its snapshot data.
/// Readers keep their number with their own snapshot data, and only while changes wait for
/// them; a reader with no number starts at [`GroundLog::end_mark`], which is where it stood
/// when the last tick ended unless it saved one. Bounded: changes older than the tick before
/// are folded into one rectangle that covers them all, and so are any past [`GroundLog::CAP`].
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct GroundLog {
    /// The number the next change gets.
    next: u64,
    /// `next` at the end of the last tick.
    end_mark: u64,
    /// `end_mark` of the tick before: kept changes start here.
    prev_mark: u64,
    /// Changes kept, the first numbered `next - kept.len()`.
    kept: std::collections::VecDeque<GroundRect>,
    /// Every change folded out of `kept`, covered by one rectangle.
    older: Option<GroundRect>,
}

impl GroundLog {
    /// Changes kept one by one; past this the oldest fold into one rectangle.
    pub const CAP: usize = 4096;

    /// Records one change and returns its number.
    pub fn push(&mut self, r: GroundRect) -> u64 {
        let n = self.next;
        self.kept.push_back(r);
        self.next += 1;
        while self.kept.len() > Self::CAP {
            self.fold_oldest();
        }
        n
    }

    fn fold_oldest(&mut self) {
        if let Some(r) = self.kept.pop_front() {
            self.older = Some(self.older.map_or(r, |o| o.union(&r)));
        }
    }

    /// The number of the first change kept one by one.
    fn first_kept(&self) -> u64 {
        self.next - self.kept.len() as u64
    }

    /// The number the next change will get: a reader that has read everything holds this.
    pub fn now(&self) -> u64 {
        self.next
    }

    /// Takes back the changes numbered `n` and after (a ground module undoing what it
    /// recorded, such as the tiles its first refresh after a load reads).
    pub fn truncate_to(&mut self, n: u64) {
        while self.next > n.max(self.end_mark) && self.kept.pop_back().is_some() {
            self.next -= 1;
        }
    }

    /// Where the log stood at the end of the last tick (0 before the first).
    pub fn end_mark(&self) -> u64 {
        self.end_mark
    }

    /// Appends the changes numbered `from` and after (`None`: from [`GroundLog::end_mark`])
    /// and returns the number to ask from next time. Changes no longer kept one by one come
    /// as one rectangle covering them, so a reader never misses one.
    pub fn since(&self, from: Option<u64>, out: &mut Vec<GroundRect>) -> u64 {
        let from = from.unwrap_or(self.end_mark).min(self.next);
        let first = self.first_kept();
        if from < first
            && let Some(o) = self.older
        {
            out.push(o);
        }
        let skip = from.saturating_sub(first) as usize;
        out.extend(self.kept.iter().skip(skip));
        self.next
    }

    /// Appends the changes made since the end of the last tick (what [`GroundChangedFn`]
    /// gives).
    pub fn this_tick(&self, out: &mut Vec<GroundRect>) {
        self.since(Some(self.end_mark), out);
    }

    /// The end of a tick: folds changes from before the last tick into one rectangle and
    /// marks where this tick ended. Readers that read every tick have passed them.
    pub fn end_tick(&mut self) {
        while !self.kept.is_empty() && self.first_kept() < self.prev_mark {
            self.fold_oldest();
        }
        self.prev_mark = self.end_mark;
        self.end_mark = self.next;
    }

    /// Whether any change is kept one by one (a snapshot needs the log only then).
    pub fn has_kept(&self) -> bool {
        !self.kept.is_empty()
    }

    /// The log as bytes, for the ground module's snapshot data: little-endian integers.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(48 + self.kept.len() * 32);
        for v in [self.next, self.end_mark, self.prev_mark, self.kept.len() as u64] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        let rect = |b: &mut Vec<u8>, r: &GroundRect| {
            for v in [r.x_mm, r.z_mm, r.width_mm, r.depth_mm] {
                b.extend_from_slice(&v.to_le_bytes());
            }
        };
        b.push(u8::from(self.older.is_some()));
        if let Some(o) = &self.older {
            rect(&mut b, o);
        }
        for r in &self.kept {
            rect(&mut b, r);
        }
        b
    }

    /// Reads what [`GroundLog::to_bytes`] wrote; `None` when the bytes are not such a log.
    pub fn from_bytes(bytes: &[u8]) -> Option<GroundLog> {
        // A cursor over the bytes: each read takes the next eight as a little-endian word.
        struct Words<'a>(&'a [u8]);
        impl Words<'_> {
            fn word(&mut self) -> Option<u64> {
                let (w, rest) = self.0.split_first_chunk::<8>()?;
                self.0 = rest;
                Some(u64::from_le_bytes(*w))
            }
            fn rect(&mut self) -> Option<GroundRect> {
                Some(GroundRect {
                    x_mm: self.word()? as i64,
                    z_mm: self.word()? as i64,
                    width_mm: self.word()? as i64,
                    depth_mm: self.word()? as i64,
                })
            }
        }
        let mut w = Words(bytes);
        let (next, end_mark, prev_mark, n) = (w.word()?, w.word()?, w.word()?, w.word()?);
        let (&flag, rest) = w.0.split_first()?;
        w.0 = rest;
        let older = match flag {
            0 => None,
            1 => Some(w.rect()?),
            _ => return None,
        };
        // Each kept change is 32 bytes, so a count past what is left is not a log.
        if n > (w.0.len() / 32) as u64 || n > next || end_mark > next || prev_mark > end_mark {
            return None;
        }
        let mut kept = std::collections::VecDeque::with_capacity(n as usize);
        for _ in 0..n {
            kept.push_back(w.rect()?);
        }
        if !w.0.is_empty() {
            return None;
        }
        Some(GroundLog {
            next,
            end_mark,
            prev_mark,
            kept,
            older,
        })
    }
}

/// What an edit asks of the ground (the same edits the `terrain_edit` operation makes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroundEditMode {
    /// Up by `amount` steps at the centre, less toward the edge.
    Raise,
    /// Down by `amount` steps at the centre.
    Lower,
    /// Toward the mean of the eight neighbours; `amount` 0 to 100 is how far, in percent.
    Smooth,
    /// Toward `height` (steps) by up to `amount` steps.
    Flatten,
    /// Adds `amount` (1 to 255) to the weight of `layer`.
    Paint,
}

/// One stroke. Positions and the radius are metres in world space; they are turned into
/// whole millimetres before anything else, so the result is the same on every machine.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundEdit {
    pub mode: GroundEditMode,
    pub x: f64,
    pub z: f64,
    pub radius: f64,
    pub amount: i64,
    pub layer: usize,
    pub height: i64,
}

/// Heights in mm into `out` (`read.len()` long); [`NO_GROUND`] off the ground. Returns how
/// many samples lie on ground.
pub type GroundHeightsFn = fn(&World, &GroundRead, &mut [i64]) -> usize;
/// Layer weights (four, summing to 255 on ground, zero off it) into `out`.
pub type GroundWeightsFn = fn(&World, &GroundRead, &mut [[u8; 4]]) -> usize;
/// The version of the ground chunk that holds a point: a content hash of its heights and
/// weights, so equal versions mean equal ground across saves and restores. 0 off the ground.
pub type GroundVersionFn = fn(&World, i64, i64) -> u64;
/// Appends the rectangles whose ground changed since the end of the last tick.
pub type GroundChangedFn = fn(&World, &mut Vec<GroundRect>);
/// Appends the numbers the game gave layer `layer` of the ground at a point (stored, never
/// interpreted: soaking rates, friction, what a material is worth).
pub type GroundNumbersFn = fn(&World, i64, i64, usize, &mut Vec<i64>);
/// Height (metres) and unit normal at a world point, for game code placing things.
pub type GroundHeightAtFn = fn(&World, f64, f64) -> Option<(f64, [f64; 3])>;
/// Heights of a rectangle in mm for a reader whose own cells are the last argument wide, when
/// it samples them finer than that (several samples a cell). Ground that streams in parts
/// answers such a reader the way it answers cells that wide, whatever is loaded: from the
/// same coarse heights, blended between their points. So machines with different parts
/// loaded read the same samples. Otherwise as [`GroundHeightsFn`].
pub type GroundCoarseHeightsFn = fn(&World, &GroundRead, i64, &mut [i64]) -> usize;
/// Applies one stroke to the ground under its centre; returns the vertices changed. For
/// game code and scripts: other simulation modules read the ground and never write it.
pub type GroundEditFn = fn(&mut World, &GroundEdit) -> Result<usize, String>;

/// Appends the changes numbered `from` and after (`None`: from where the last tick ended) and
/// returns the number to ask from next time: [`GroundLog::since`] on the ground module's log.
pub type GroundChangesSinceFn = fn(&World, Option<u64>, &mut Vec<GroundRect>) -> u64;

/// The numbered ground changes (decision 0897), filled by the ground module beside
/// [`GroundAccess`]. A separate resource so ground modules written before it still build.
#[derive(Resource, Clone, Copy)]
pub struct GroundChanges {
    pub since: GroundChangesSinceFn,
}

impl GroundChanges {
    /// What changed from `from` on (see [`GroundLog::since`]); `None` without a ground
    /// module that numbers its changes.
    pub fn since(world: &World, from: Option<u64>, out: &mut Vec<GroundRect>) -> Option<u64> {
        let c = world.get_resource::<GroundChanges>()?;
        Some((c.since)(world, from, out))
    }

    /// The number a reader that holds `seen` still reads from, when changes numbered from
    /// it on exist: what the reader keeps in a snapshot, so a change made after its read is
    /// still read after a restore. `None` when nothing waits or without numbered changes.
    pub fn owed(world: &World, seen: Option<u64>) -> Option<u64> {
        let seen = seen?;
        // Asking from past the end lists nothing and returns the number the next change gets.
        let next = Self::since(world, Some(u64::MAX), &mut Vec::new())?;
        (seen < next).then_some(seen)
    }
}

/// The ground seam's functions, filled by the ground module.
#[derive(Resource, Clone, Copy)]
pub struct GroundAccess {
    pub heights: GroundHeightsFn,
    pub weights: GroundWeightsFn,
    pub version: GroundVersionFn,
    pub changed: GroundChangedFn,
    pub numbers: GroundNumbersFn,
    pub height_at: GroundHeightAtFn,
    pub edit: GroundEditFn,
    pub coarse_heights: GroundCoarseHeightsFn,
}

impl GroundAccess {
    /// Heights of a rectangle in mm, or `None` when the world has no ground module.
    pub fn read_heights(world: &World, read: &GroundRead, out: &mut [i64]) -> Option<usize> {
        let a = world.get_resource::<GroundAccess>()?;
        Some((a.heights)(world, read, out))
    }

    /// Height (metres) and unit normal of the ground at world `(x, z)`; `None` off the ground
    /// or without a ground module. On round ground `x` and `z` are strip coordinates
    /// ([`GroundStrip`]); [`GroundAccess::height_at_point`] takes a point in space instead.
    pub fn height_at(world: &World, x: f64, z: f64) -> Option<(f64, [f64; 3])> {
        let a = world.get_resource::<GroundAccess>()?;
        (a.height_at)(world, x, z)
    }

    /// The ground under a point in space (metres): on flat ground straight below or above it,
    /// on round ground on the line from the planet's centre. `None` off the ground, at the
    /// planet's centre or without a ground module. On a round world this looks the planet up
    /// in the scene; a system that asks for many points takes a [`GroundStrip`] once.
    pub fn height_at_point(world: &World, p: [f64; 3]) -> Option<GroundPoint> {
        match GroundStrip::of(world) {
            Some(strip) => strip.height_at_point(world, p),
            // Round ground whose planet is missing has no flat reading to give.
            None if GroundFaces::face_mm(world).is_some() => None,
            None => {
                let (height, normal) = Self::height_at(world, p[0], p[2])?;
                Some(GroundPoint {
                    height,
                    point: [p[0], height, p[2]],
                    normal,
                })
            }
        }
    }

    /// One stroke on the ground (what the `terrain_edit` operation does), seen by
    /// [`GroundAccess::height_at`] at once. Returns the vertices changed; `None` without a
    /// ground module.
    pub fn edit(world: &mut World, e: &GroundEdit) -> Option<Result<usize, String>> {
        let a = *world.get_resource::<GroundAccess>()?;
        Some((a.edit)(world, e))
    }
}

/// The ground under a point in space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundPoint {
    /// Metres: world Y on flat ground, above the sphere on round ground.
    pub height: f64,
    /// The point on the ground, in the same frame as the point asked about.
    pub point: [f64; 3],
    /// The unit normal of the ground there, out of it, in the same frame as `point`: what
    /// something standing on a slope takes as its up.
    pub normal: [f64; 3],
}

/// How points in space find a round world's ground strip: the planet's cube map and the face
/// side. Plain data by value; it stays right for as long as the scene's planet does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundStrip {
    sphere: Sphere,
    face_mm: i64,
}

impl GroundStrip {
    /// The strip of this world's round ground; `None` when the ground is flat or missing.
    /// Looks through the scene's entities for the planet.
    pub fn of(world: &World) -> Option<Self> {
        let face_mm = GroundFaces::face_mm(world).filter(|&m| m > 0)?;
        let (_, rw, _) = round_world(world)?;
        Some(Self {
            sphere: Sphere::new(f64::from(rw.radius_m), face_mm as f64 / 1000.0),
            face_mm,
        })
    }

    /// The strip `(x, z)` in metres under a point from the planet's centre: what
    /// [`GroundEdit`], [`StoreEdit`] and [`GroundAccess::height_at`] take on round ground.
    pub fn xz(&self, p: [f64; 3]) -> (f64, f64) {
        let (x, z) = self.sphere.strip_mm(p, self.face_mm);
        (x as f64 / 1000.0, z as f64 / 1000.0)
    }

    /// [`GroundAccess::height_at_point`] without looking the planet up again.
    pub fn height_at_point(&self, world: &World, p: [f64; 3]) -> Option<GroundPoint> {
        let out = libm::sqrt(p[0] * p[0] + p[1] * p[1] + p[2] * p[2]);
        if !(out.is_finite() && out > 0.0) {
            return None;
        }
        let (x, z) = self.xz(p);
        let (height, flat) = GroundAccess::height_at(world, x, z)?;
        let r = self.sphere.radius + height;
        Some(GroundPoint {
            height,
            point: p.map(|v| v / out * r),
            normal: self.bent_normal(x, z, r, flat),
        })
    }

    /// The seam's normal at strip `(x, z)` is the one of the face laid flat. This is the one
    /// of the same slopes on the sphere, at `r` metres from the centre: a face's cells are
    /// not the same size everywhere, and its axes turn from place to place.
    fn bent_normal(&self, x: f64, z: f64, r: f64, flat: [f64; 3]) -> [f64; 3] {
        // Small against any cell, large against f64 rounding.
        const STEP: f64 = 1e-4;
        let side = self.sphere.side;
        let face = ((x / side) as usize).min(FACES - 1);
        let s = x - face as f64 * side;
        let up = self.sphere.dir_at(face, s, z);
        // The ground's tangent along one strip axis: how the direction from the centre
        // turns, times the distance out, plus the rise along that direction.
        let tangent = |ds: f64, dt: f64, slope: f64| -> [f64; 3] {
            let a = self.sphere.dir_at(face, s - ds, z - dt);
            let b = self.sphere.dir_at(face, s + ds, z + dt);
            std::array::from_fn(|i| (b[i] - a[i]) / (2.0 * STEP) * r + up[i] * slope)
        };
        let ts = tangent(STEP, 0.0, -flat[0] / flat[1]);
        let tt = tangent(0.0, STEP, -flat[2] / flat[1]);
        // `t x s` points out on every face.
        let n = [
            tt[1] * ts[2] - tt[2] * ts[1],
            tt[2] * ts[0] - tt[0] * ts[2],
            tt[0] * ts[1] - tt[1] * ts[0],
        ];
        let len = libm::sqrt(n[0] * n[0] + n[1] * n[1] + n[2] * n[2]);
        n.map(|v| v / len)
    }
}

/// The side of one face of a round world's ground strip in mm (WLD-15's face strip: face `f`
/// covers X from `f * side` to `(f + 1) * side`, Z from 0 to `side`), or `None` when the
/// ground is not round.
pub type GroundFaceFn = fn(&World) -> Option<i64>;

/// Filled by the ground module beside [`GroundAccess`] (decision 0359, package NAV-7), so a
/// reader can turn a point on a round world into the strip's X and Z by the cube map of
/// [`crate::round`] without knowing the ground's tiles. Not simulation state.
#[derive(Resource, Clone, Copy)]
pub struct GroundFaces {
    pub face_mm: GroundFaceFn,
}

impl GroundFaces {
    /// The face side in mm, when the world's ground is round.
    pub fn face_mm(world: &World) -> Option<i64> {
        let a = world.get_resource::<GroundFaces>()?;
        (a.face_mm)(world)
    }
}

/// What a ground store edit does to each cell of its shape (package WLD-16, decision 0580).
/// Every mode moves whole units and returns what really moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreEditMode {
    /// Adds up to `amount` to each cell, as far as its cap allows.
    Give,
    /// Takes up to `amount` from each cell, as far as it holds.
    Take,
    /// Moves up to `amount` from each cell of `store` to the same place in store `to`.
    Move,
    /// Fluid into the store: takes up to `amount` units' worth of fluid of `kind` over each
    /// cell and adds it (needs the store's `cm3_per_unit` and a fluid field).
    Soak,
    /// Store into fluid: takes up to `amount` from each cell and adds it as fluid of
    /// `kind`; what the fluid cannot hold goes back to the cell.
    Spring,
}

/// One ground store edit: a circle of `radius` metres round world `(x, z)` (radius 0: the
/// one cell under the point). Cells whose centre lies in the circle take part, in row order.
#[derive(Debug, Clone, PartialEq)]
pub struct StoreEdit {
    pub mode: StoreEditMode,
    /// The store's name.
    pub store: String,
    /// The other store of a move.
    pub to: String,
    /// Fluid type of a soak or a spring ("": built-in water).
    pub kind: String,
    pub x: f64,
    pub z: f64,
    pub radius: f64,
    /// Units per cell.
    pub amount: u64,
}

/// Amounts of one store over a rectangle: each sample is the amount of the store cell that
/// holds its centre, 0 off the stores. Returns how many samples lie on a store cell.
pub type StoreReadFn = fn(&World, &str, &GroundRead, &mut [u64]) -> usize;
/// The version of the store tile that holds a point: it grows with every change there.
pub type StoreVersionFn = fn(&World, &str, i64, i64) -> u64;
/// Appends the rectangles of a store whose amounts changed since the end of the last tick.
pub type StoreChangedFn = fn(&World, &str, &mut Vec<GroundRect>);
/// Applies one edit to the stores under its centre; returns the units moved.
pub type StoreEditFn = fn(&mut World, &StoreEdit) -> Result<u64, String>;

/// Ground stores' functions (named amounts in the ground, WLD-16), filled by the ground
/// module when a scene has stores. Not simulation state.
#[derive(Resource, Clone, Copy)]
pub struct GroundStoreAccess {
    pub read: StoreReadFn,
    pub version: StoreVersionFn,
    pub changed: StoreChangedFn,
    pub edit: StoreEditFn,
}

/// World millimetres from metres: rounded to the nearest whole millimetre.
pub fn to_mm(metres: f64) -> i64 {
    (metres * 1000.0).round() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_count_samples_and_mm_round() {
        let r = GroundRead {
            x_mm: 0,
            z_mm: 0,
            cell_mm: 500,
            columns: 4,
            rows: 3,
        };
        assert_eq!(r.len(), 12);
        assert_eq!(to_mm(1.2345), 1235);
        assert_eq!(to_mm(-0.0004), 0);
        let mut w = World::new();
        assert_eq!(GroundAccess::read_heights(&w, &r, &mut [0; 12]), None);
        fn h(_: &World, r: &GroundRead, out: &mut [i64]) -> usize {
            out.fill(7);
            r.len()
        }
        w.insert_resource(GroundAccess {
            heights: h,
            weights: |_, _, _| 0,
            version: |_, _, _| 0,
            changed: |_, _| {},
            numbers: |_, _, _, _, _| {},
            height_at: |_, _, _| None,
            edit: |_, _| Ok(0),
            coarse_heights: |_, _, _, _| 0,
        });
        let mut out = [0; 12];
        assert_eq!(GroundAccess::read_heights(&w, &r, &mut out), Some(12));
        assert_eq!(out[11], 7);
    }
}

#[cfg(test)]
mod log_tests {
    use super::*;

    fn r(x: i64) -> GroundRect {
        GroundRect {
            x_mm: x,
            z_mm: 0,
            width_mm: 10,
            depth_mm: 10,
        }
    }

    #[test]
    fn a_reader_sees_a_change_made_after_its_read_in_the_same_tick() {
        let mut log = GroundLog::default();
        let mut out = Vec::new();
        // Tick 1: the reader reads, then game code digs.
        let at = log.since(None, &mut out);
        assert!(out.is_empty());
        log.push(r(1));
        let mut this = Vec::new();
        log.this_tick(&mut this);
        assert_eq!(this, [r(1)]);
        log.end_tick();
        this.clear();
        log.this_tick(&mut this);
        assert!(this.is_empty(), "the per-tick list forgets it");
        // Tick 2: the numbered reader still gets it, once.
        let at = log.since(Some(at), &mut out);
        assert_eq!(out, [r(1)]);
        out.clear();
        log.since(Some(at), &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn old_and_overflowing_changes_fold_into_one_rectangle() {
        let mut log = GroundLog::default();
        log.push(r(0));
        log.end_tick();
        log.end_tick();
        log.end_tick();
        assert!(!log.has_kept());
        let mut out = Vec::new();
        log.since(Some(0), &mut out);
        assert_eq!(out, [r(0)], "a reader far behind gets the folded rectangle");
        for i in 0..GroundLog::CAP as i64 + 3 {
            log.push(r(i * 100));
        }
        out.clear();
        log.since(Some(1), &mut out);
        assert_eq!(out.len(), GroundLog::CAP + 1);
        assert_eq!(out[0].x_mm, 0);
        assert_eq!(out[0].width_mm, 210);
    }

    #[test]
    fn the_log_round_trips_through_bytes_and_refuses_damage() {
        let mut log = GroundLog::default();
        log.push(r(5));
        log.end_tick();
        log.push(r(-7));
        log.end_tick();
        log.end_tick();
        log.push(r(9));
        let b = log.to_bytes();
        assert_eq!(GroundLog::from_bytes(&b), Some(log));
        assert_eq!(GroundLog::from_bytes(&b[..b.len() - 1]), None);
        let mut long = b.clone();
        long.push(0);
        assert_eq!(GroundLog::from_bytes(&long), None);
        assert_eq!(GroundLog::from_bytes(&[]), None);
    }
}
