//! World cells (package WLD-11, decisions 0377 and 0378): load and unload a large world by the
//! positions of simulation anchors.
//!
//! A scene opts in with the resource [`WorldCells`]: the world is cut into square cells of
//! `cell_m` metres on the XZ plane, each an added scene file `<folder>/<x>_<z>.cell.json`
//! (a missing file is an empty cell). Entities with a [`StreamAnchor`] (a player, a town, a
//! camera rig; never the presentation camera) keep the cells within their `radius` loaded,
//! and let go of them beyond `radius + keep`. The loaded set is a pure function of anchor
//! positions and the tick, so every machine loads the same cells in the same tick.
//!
//! A cell asked for at tick T goes live at tick T + `lead` exactly. Its entities arrive
//! switched off ([`Inactive`] plus the marker [`CellArriving`]), at most `per_tick` a tick
//! across all cells, and are switched on together when it goes live. If the cell file is not
//! ready when it is needed, the tick waits (decision 0377): the result never depends on disk
//! speed. While frames are drawn, files of cells one cell beyond an anchor's reach are read
//! and parsed in the background ahead of that tick (decision 0373). A cell's members carry
//! [`InCell`]; a member root whose position crosses into another cell changes cell (in id order), or is written to that cell's store if it is not loaded.
//! Unloading compares the cell with what it was when it went live and keeps the cell in
//! [`WorldCellState`]'s store only when it changed (decision 0378), so memory grows with what
//! the game changed, not with the world's size.
//!
//! Everything is in the fixed step and in the state hash: [`WorldCells`], [`WorldCellState`],
//! [`InCell`] and [`CellArriving`] are scene types. A scene without `WorldCells` gets no hook
//! and runs exactly as before.
//!
//! Ownership in C terms: the module's state is one resource struct owned by the ECS world
//! (like a global struct behind a pointer the world hands out); the between-tick hook borrows
//! the world mutably and the registry immutably for the length of one call. Parsed cell files
//! waiting to arrive are heap buffers in [`CellCache`], dropped once the cell is live.

// Application code returns errors instead of panicking (decision 0104, docs/ai/CODE-RULES.md).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::builtin::Position;
use engine_core::cells::{CellAccess, CellState, CellStreamer};
use engine_core::error::{Diagnostic, Errors, Result};
use engine_core::frame::{CellFrame, CellPosition, FrameAnchor};
use engine_core::module::Module;
use engine_core::registry::Registry;
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

mod ahead;
pub mod bake;
pub mod far;
pub mod far_draw;
pub mod parts;
pub mod round;
mod stream;

pub use far_draw::{FarRuntime, FarStats, FarViews};
pub use stream::{ReadResult, cell_path, read_file};

/// Stable error codes.
pub mod codes {
    /// `WorldCells` has a value it cannot run with (cell size, bands, budget).
    pub const SETTINGS: &str = "cells.settings";
    /// A `StreamAnchor` has a value it cannot run with (radius, keep, too many cells).
    pub const ANCHOR: &str = "cells.anchor";
    /// A cell file cannot be read or holds entities that cannot be loaded.
    pub const CELL_FILE: &str = "cells.cell_file";
    /// An entity has a `CellPosition` in a scene without `WorldCells` (decision 0379).
    pub const NO_CELLS: &str = "cells.position_without_cells";
    /// A `RoundWorld` with world cells cannot run: more than one, not at the origin, or a
    /// face side that is not a quarter great circle (decision 0605).
    pub const ROUND: &str = "cells.round";
    /// A `StreamAnchor` sits on a camera in shared play (decision 0890).
    pub const LOCAL_ANCHOR: &str = "cells.local_anchor";
}

/// Most cells one anchor may keep loaded (a square of 64 by 64). Memory is bounded by anchors,
/// not by world size; this bounds one anchor.
pub const MAX_CELLS_PER_ANCHOR: u64 = 4096;
/// Most anchors a world may have; a game with more puts them on groups.
pub const MAX_ANCHORS: usize = 256;

/// Keeps the cells around an entity loaded. Put it on a simulation entity with a `Position`
/// or a `Transform` (a player, a town, a camera rig); never on the presentation camera, so
/// every machine loads the same cells. Cells within `radius` metres (nearest point of the cell, on the XZ
/// plane) are loaded; a loaded cell stays until it is farther than `radius + keep`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct StreamAnchor {
    pub radius: f32,
    /// Extra distance before a loaded cell is let go, so an anchor walking on a border does
    /// not load and unload the same cell every tick.
    pub keep: f32,
}

/// A world cut into square cells on the XZ plane, loaded around [`StreamAnchor`]s.
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
pub struct WorldCells {
    /// Folder of the cell files, relative to the scene's folder (or absolute). Cell (x, z)
    /// covers `x * cell_m <= X < (x + 1) * cell_m`, the same along Z, and is the file
    /// `<x>_<z>.cell.json`, an added scene. `world_cells_bake` writes them.
    pub folder: String,
    /// Side of a cell in metres.
    pub cell_m: f32,
    /// Detail bands: ascending distances in metres from the nearest anchor. A point within
    /// `bands[0]` is band 0 (full detail), within `bands[1]` band 1, and so on; beyond the
    /// last it is band `bands.len()`. Other modules ask through `CellAccess::band`.
    pub bands: Vec<f32>,
    /// Ticks from asking for a cell to its going live (0: in the tick it is asked for).
    pub lead: u32,
    /// Most entities that arrive in one tick across all cells (default in examples: 500).
    /// A cell larger than `lead * per_tick` puts the rest in its go-live tick.
    pub per_tick: u32,
}

/// The cell an entity belongs to. Added to every entity a cell brings; a game may put it on
/// an entity it spawns to make it part of the world. Members leave with their cell.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InCell {
    pub x: i32,
    pub z: i32,
}

/// Marks an entity the game placed itself (a base, a building the player put down) to stay in
/// the main scene: `world_cells_bake` leaves it, and everything that refers to it, out of the
/// cells, as it does cameras and stream anchors (WLD-21).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Placed;

/// Marks an entity of a cell that is still arriving. It is off until the cell goes live.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CellArriving {
    /// True when the module put `Inactive` on it (and takes it off at go-live); false when
    /// the entity was authored inactive and stays so.
    pub switched_off: bool,
}

/// A loaded cell and its signature when it went live (16 hex characters of a SHA-256 over
/// its members), compared at unload to tell whether it changed.
#[derive(Reflect, Debug, Clone, PartialEq, Eq, Default)]
pub struct LiveCell {
    pub x: i32,
    pub z: i32,
    pub sig: String,
}

/// A cell whose entities are arriving.
#[derive(Reflect, Debug, Clone, PartialEq, Eq, Default)]
pub struct ArrivingCell {
    pub x: i32,
    pub z: i32,
    /// The tick (`SimClock.tick`) at which it goes live.
    pub due: u64,
    /// Entities spawned so far.
    pub next: u32,
    /// Entities in all.
    pub total: u32,
    /// The first id set aside for the cell file's entities (they get `first`, `first + 1`,
    /// ... in file order); stored entities keep their own ids.
    pub first: u64,
    /// Entities from the cell file (the first `from_file` of `total`); the rest come from
    /// the store.
    pub from_file: u32,
}

/// A cell kept in memory because it changed, or because entities walked into it while it was
/// unloaded. `entities` is compact JSON: an array of `{"id", "name", "components"}`.
#[derive(Reflect, Debug, Clone, PartialEq, Eq, Default)]
pub struct StoredCell {
    pub x: i32,
    pub z: i32,
    /// True: load the cell file, then these entities. False: these entities replace it.
    pub with_file: bool,
    pub entities: String,
}

/// What is loaded, arriving and kept. Simulation state: saved and hashed. Lists are sorted
/// by (x, z). Absent until the first tick of a world with `WorldCells`.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Eq, Default)]
pub struct WorldCellState {
    pub live: Vec<LiveCell>,
    pub arriving: Vec<ArrivingCell>,
    pub stored: Vec<StoredCell>,
}

/// The cell holding point (x, z), for cells of `cell_m` metres.
pub fn cell_of(x: f32, z: f32, cell_m: f32) -> (i32, i32) {
    let c = f64::from(cell_m);
    (
        clamp_i32((f64::from(x) / c).floor()),
        clamp_i32((f64::from(z) / c).floor()),
    )
}

/// The cell holding point (x, z) given in metres from the origin as `f64` (a place with a
/// `CellPosition`, decision 0379).
pub fn cell_of_f64(x: f64, z: f64, cell_m: f32) -> (i32, i32) {
    let c = f64::from(cell_m);
    (clamp_i32((x / c).floor()), clamp_i32((z / c).floor()))
}

fn clamp_i32(v: f64) -> i32 {
    // `as` saturates; NaN becomes 0.
    v as i32
}

/// Squared distance on the XZ plane from (x, z) to the nearest point of cell `c`.
pub fn cell_dist2(x: f64, z: f64, c: (i32, i32), cell_m: f64) -> f64 {
    let axis = |p: f64, i: i32| {
        let lo = f64::from(i) * cell_m;
        let hi = lo + cell_m;
        if p < lo {
            lo - p
        } else if p > hi {
            p - hi
        } else {
            0.0
        }
    };
    let dx = axis(x, c.0);
    let dz = axis(z, c.1);
    dx * dx + dz * dz
}

/// Derived from the state and the anchors at the end of the last tick, for [`CellAccess`]
/// answers. Not simulation state: rebuilt by `init` and by every hook run.
#[derive(Resource, Debug, Clone, Default)]
pub struct CellView {
    pub cell_m: f32,
    pub bands: Vec<f32>,
    /// Anchor positions on the XZ plane in metres from the origin, in id order.
    pub anchors: Vec<[f64; 2]>,
    pub live: BTreeSet<(i32, i32)>,
    pub arriving: BTreeSet<(i32, i32)>,
    /// On a round world (decision 0605): the face grids, and the anchors in metres from the
    /// planet's centre, in id order. Bands then count straight-line distance.
    pub faces: Option<round::Faces>,
    pub points: Vec<[f64; 3]>,
}

impl CellView {
    pub fn state(&self, x: i32, z: i32) -> CellState {
        if self.live.contains(&(x, z)) {
            CellState::Live
        } else if self.arriving.contains(&(x, z)) {
            CellState::Arriving
        } else {
            CellState::Unloaded
        }
    }

    /// The band of a point: the index of the first band distance it is within, from the
    /// nearest anchor; `bands.len()` beyond them all. `None` without anchors.
    pub fn band(&self, p: [f32; 3]) -> Option<u32> {
        let (x, z) = (f64::from(p[0]), f64::from(p[2]));
        let d2 = if self.faces.is_some() {
            let y = f64::from(p[1]);
            self.points
                .iter()
                .map(|a| (x - a[0]).powi(2) + (y - a[1]).powi(2) + (z - a[2]).powi(2))
                .reduce(f64::min)?
        } else {
            self.anchors
                .iter()
                .map(|a| {
                    let dx = x - a[0];
                    let dz = z - a[1];
                    dx * dx + dz * dz
                })
                .reduce(f64::min)?
        };
        let band = self
            .bands
            .iter()
            .position(|b| {
                let b = f64::from(*b);
                d2 <= b * b
            })
            .unwrap_or(self.bands.len());
        Some(band as u32)
    }
}

fn access_state(world: &World, x: i32, z: i32) -> CellState {
    world
        .get_resource::<CellView>()
        .map_or(CellState::Unloaded, |v| v.state(x, z))
}

fn access_cell_of(world: &World, p: [f32; 3]) -> Option<(i32, i32)> {
    let v = world.get_resource::<CellView>()?;
    if let Some(f) = v.faces {
        return Some(f.cell_of(p.map(f64::from)));
    }
    Some(cell_of(p[0], p[2], v.cell_m))
}

fn access_band(world: &World, p: [f32; 3]) -> Option<u32> {
    world.get_resource::<CellView>()?.band(p)
}

/// Live and arriving cells merged in (x, z) order, and the cell side.
fn access_loaded(world: &World, out: &mut Vec<(i32, i32)>) -> f32 {
    let Some(v) = world.get_resource::<CellView>() else {
        return 0.0;
    };
    let (mut a, mut b) = (v.live.iter().peekable(), v.arriving.iter().peekable());
    loop {
        let next = match (a.peek(), b.peek()) {
            (Some(x), Some(y)) if x == y => {
                b.next();
                a.next()
            }
            (Some(x), Some(y)) if x < y => a.next(),
            (Some(_), Some(_)) => b.next(),
            (Some(_), None) => a.next(),
            (None, _) => b.next(),
        };
        match next {
            Some(c) => out.push(*c),
            None => return v.cell_m,
        }
    }
}

/// Parsed cells waiting to arrive, and counters for `world_cells_info`. Not simulation state:
/// a restored world reads its arriving cells' files again.
#[derive(Resource, Default)]
pub struct CellCache {
    pub(crate) pending: BTreeMap<(i32, i32), stream::Pending>,
    /// Cell files being read ahead in the background (decision 0373).
    pub(crate) ahead: ahead::Ahead,
    /// The cells near the anchors as of the last hook run (decision 0907).
    pub(crate) near: Option<stream::Near>,
    pub stats: CellStats,
}

/// Counters since the world was built, for `world_cells_info` and budgets. Not simulation
/// state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct CellStats {
    /// Cells that went live, and that left.
    pub went_live: u64,
    pub left: u64,
    /// Entities spawned by cells, and the most in one tick.
    pub spawned: u64,
    pub most_in_a_tick: u32,
    /// Ticks in which a cell's go-live put more than `per_tick` entities in.
    pub over_budget_ticks: u64,
    /// Times a tick waited for a cell file that was not ready.
    pub waits: u64,
    /// Member entities moved into another cell's store because that cell was not loaded.
    pub moved_to_store: u64,
    /// Cell files read and parsed inside the tick that asked for them.
    pub read_in_tick: u64,
    /// Background reads started ahead of the asking tick (decision 0373), and how many are
    /// held now.
    pub ahead_started: u64,
    pub ahead_held: u32,
    /// Cells whose file came from a background read; of those, the ones the tick waited for.
    pub read_ahead: u64,
    pub ahead_waits: u64,
    /// Background reads thrown away because the file changed after them.
    pub ahead_stale: u64,
}

/// How cell files are read. Not simulation state. The default reads the disk; a test puts its
/// own here. Background reads ahead of the asking tick (decision 0373) call it on another
/// thread. [`ReadResult::NotYet`] makes the tick wait and ask again.
#[derive(Resource, Clone, Copy)]
pub struct CellReader(pub fn(&Path) -> ReadResult);

impl Default for CellReader {
    fn default() -> Self {
        Self(read_file)
    }
}

/// The module: registers the scene types and, for a scene with [`WorldCells`], puts the
/// between-tick hook and the [`CellAccess`] questions into the world.
pub struct CellsModule;

impl Module for CellsModule {
    fn name(&self) -> &'static str {
        "cells"
    }

    fn register(&self, r: &mut Registry) {
        r.register_component::<StreamAnchor>();
        r.register_component::<InCell>();
        r.register_component::<Placed>();
        r.register_component::<CellArriving>();
        // Whole cells of this module (decision 0379): a scene without the module refuses it.
        r.register_component::<CellPosition>();
        r.register_resource::<WorldCells>();
        r.register_resource::<WorldCellState>();
        // Far stand-ins (WLD-13, decision 0448): presentation settings, read by nothing in the
        // simulation.
        r.register_resource::<FarViews>();
        // Kept cells are written as save parts (decision 0624).
        r.add_parts(parts::PARTS);
    }

    /// The hook and its checks are set up only by `init`.
    fn reload_on_edit(&self) -> &'static [&'static str] {
        &["WorldCells", "WorldCellState", "FarViews"]
    }

    fn init(&self, world: &mut World) -> Result<()> {
        world.remove_resource::<CellView>();
        world.remove_resource::<CellStreamer>();
        world.remove_resource::<CellAccess>();
        world.remove_resource::<CellFrame>();
        let Some(cells) = world.get_resource::<WorldCells>().cloned() else {
            far_draw::init(world, None);
            return check_no_positions(world);
        };
        check_settings(&cells)?;
        check_anchors(world, &cells)?;
        round::check_round(world, &cells)?;
        world.insert_resource(CellStreamer(stream::run));
        world.insert_resource(CellAccess {
            state: access_state,
            cell_of: access_cell_of,
            band: access_band,
            loaded: access_loaded,
        });
        if !world.contains_resource::<CellCache>() {
            world.insert_resource(CellCache::default());
        }
        if !world.contains_resource::<CellReader>() {
            world.insert_resource(CellReader::default());
        }
        stream::refresh_view(world, &cells);
        far_draw::init(world, Some(&cells));
        Ok(())
    }

    /// Anchors and cell positions added by a live edit are checked like a loaded scene's
    /// (and, in shared play, like [`Module::check_shared`]).
    fn edited(&self, world: &mut World, _ids: &[u64]) -> Result<()> {
        match world.get_resource::<WorldCells>().cloned() {
            Some(cells) => {
                check_anchors(world, &cells)?;
                if world.contains_resource::<engine_core::SharedPlay>() {
                    check_shared_anchors(world)?;
                }
                round::check_round(world, &cells)
            }
            None => check_no_positions(world),
        }
    }

    fn check_shared(&self, world: &mut World) -> Result<()> {
        check_shared_anchors(world)
    }
}

fn settings_error(message: String) -> Errors {
    Diagnostic::error(codes::SETTINGS, message)
        .component("WorldCells")
        .fix("cell_m above 0, bands ascending and above 0, per_tick at least 1")
        .into()
}

/// The checks `init` makes on [`WorldCells`].
pub fn check_settings(c: &WorldCells) -> Result<()> {
    if !(c.cell_m.is_finite() && c.cell_m > 0.0) {
        return Err(settings_error(format!(
            "cell_m is {}; it must be above 0",
            c.cell_m
        )));
    }
    if c.per_tick == 0 {
        return Err(settings_error(
            "per_tick is 0; at least one entity must arrive a tick".into(),
        ));
    }
    if c.bands.len() > 32 {
        return Err(settings_error(format!("{} bands; at most 32", c.bands.len())));
    }
    let mut last = 0.0f32;
    for b in &c.bands {
        if !(b.is_finite() && *b > last) {
            return Err(settings_error(format!(
                "bands {:?} must be finite, above 0 and ascending",
                c.bands
            )));
        }
        last = *b;
    }
    Ok(())
}

/// Cells along one side of the square an anchor of reach `r` may touch.
fn side_cells(r: f32, cell_m: f32) -> u64 {
    (f64::from(2.0 * r) / f64::from(cell_m)).ceil() as u64 + 1
}

/// The checks on every [`StreamAnchor`]: finite, not negative, and at most
/// [`MAX_CELLS_PER_ANCHOR`] cells within `radius + keep`; at most [`MAX_ANCHORS`].
pub fn check_anchors(world: &mut World, c: &WorldCells) -> Result<()> {
    let mut q = world.query::<(&SceneId, &StreamAnchor)>();
    let mut problems = Vec::new();
    let mut count = 0usize;
    for (id, a) in q.iter(world) {
        count += 1;
        let reach = a.radius + a.keep;
        let bad = !(a.radius.is_finite() && a.keep.is_finite() && a.radius >= 0.0 && a.keep >= 0.0);
        if bad {
            problems.push(
                Diagnostic::error(
                    codes::ANCHOR,
                    format!(
                        "radius {} and keep {} must be finite and not negative",
                        a.radius, a.keep
                    ),
                )
                .entity(id.0)
                .component("StreamAnchor"),
            );
            continue;
        }
        let side = side_cells(reach, c.cell_m);
        if side * side > MAX_CELLS_PER_ANCHOR {
            problems.push(
                Diagnostic::error(
                    codes::ANCHOR,
                    format!(
                        "radius + keep = {reach} m spans {} cells of {} m; at most {MAX_CELLS_PER_ANCHOR}",
                        side * side,
                        c.cell_m
                    ),
                )
                .entity(id.0)
                .component("StreamAnchor")
                .fix("make cells larger (WorldCells.cell_m) or the anchor's reach smaller"),
            );
        }
    }
    if count > MAX_ANCHORS {
        problems.push(Diagnostic::error(
            codes::ANCHOR,
            format!("{count} anchors; at most {MAX_ANCHORS}"),
        ));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(Errors(problems))
    }
}

/// In shared play (decision 0890) a [`StreamAnchor`] may not sit on an entity with a
/// `Camera`: a camera, a headset's head included, follows this machine's own view, so the
/// cells, and the ground and digs under them, would differ between machines. A run on one
/// machine never makes this check.
pub fn check_shared_anchors(world: &mut World) -> Result<()> {
    let mut q = world.query_filtered::<&SceneId, (With<StreamAnchor>, With<engine_core::spatial::Camera>)>();
    let mut ids: Vec<u64> = q.iter(world).map(|id| id.0).collect();
    ids.sort_unstable();
    if ids.is_empty() {
        return Ok(());
    }
    Err(Errors(
        ids.into_iter()
            .map(|id| {
                Diagnostic::error(
                    codes::LOCAL_ANCHOR,
                    "a StreamAnchor on a camera loads what this machine sees, so in shared play the machines would load different cells".to_string(),
                )
                .entity(id)
                .component("StreamAnchor")
                .fix("put the StreamAnchor on a simulated entity every machine moves the same way (a player's body, or a focus entity moved by the player's actions), and let the camera follow it")
            })
            .collect(),
    ))
}

/// A `CellPosition` without `WorldCells` has no cell size: refused at load.
fn check_no_positions(world: &mut World) -> Result<()> {
    let mut q = world.query_filtered::<&SceneId, With<CellPosition>>();
    match q.iter(world).map(|id| id.0).min() {
        None => Ok(()),
        Some(id) => Err(Diagnostic::error(
            codes::NO_CELLS,
            "CellPosition counts whole cells of WorldCells, and the scene has no WorldCells".to_string(),
        )
        .entity(id)
        .component("CellPosition")
        .fix("add the WorldCells resource (its cell_m is the cell size), or remove CellPosition")
        .into()),
    }
}

/// Where an entity is, in metres from the origin: its `Position`, else its `Transform`'s
/// translation (physics bodies and models are placed by `Transform`), plus its whole cells
/// when it has a `CellPosition` (decision 0379).
pub fn place(
    p: Option<&Position>,
    t: Option<&Transform>,
    c: Option<&CellPosition>,
    cell_m: f32,
) -> Option<[f64; 3]> {
    let off = match (p, t) {
        (Some(p), _) => [p.x, p.y, p.z],
        (None, Some(t)) => [t.translation.x, t.translation.y, t.translation.z],
        (None, None) => return None,
    };
    let cell = c.map_or([0; 3], |c| c.cell());
    Some(engine_core::frame::CellPoint::new(cell, off).absolute(cell_m))
}

/// Anchor positions on the XZ plane (metres from the origin) with their reach, in id order;
/// off entities do not count.
pub(crate) fn anchors(world: &mut World, cell_m: f32) -> Vec<(u64, [f64; 3], StreamAnchor)> {
    let mut q = world.query_filtered::<(
        &SceneId,
        Option<&Position>,
        Option<&Transform>,
        Option<&CellPosition>,
        &StreamAnchor,
    ), Without<engine_core::active::Off>>();
    let mut out: Vec<(u64, [f64; 3], StreamAnchor)> = q
        .iter(world)
        .filter_map(|(id, p, t, c, a)| place(p, t, c, cell_m).map(|at| (id.0, at, *a)))
        .collect();
    out.sort_by_key(|a| a.0);
    out
}

/// The anchors as other modules see them ([`CellFrame`]): each anchor's cell and its load
/// radius in whole cells (at least 1), so physics runs around it (decision 0379).
pub(crate) fn frame_anchors(anchors: &[(u64, [f64; 3], StreamAnchor)], cell_m: f32) -> Vec<FrameAnchor> {
    anchors
        .iter()
        .map(|(id, at, a)| {
            let p = engine_core::frame::CellPoint::from_absolute(*at, cell_m);
            let reach = (f64::from(a.radius) / f64::from(cell_m)).ceil().clamp(1.0, 64.0) as i32;
            FrameAnchor {
                id: *id,
                cell: p.cell,
                reach,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_and_distances() {
        assert_eq!(cell_of(0.0, 0.0, 10.0), (0, 0));
        assert_eq!(cell_of(-0.1, 9.99, 10.0), (-1, 0));
        assert_eq!(cell_of(25.0, -25.0, 10.0), (2, -3));
        assert_eq!(cell_dist2(5.0, 5.0, (0, 0), 10.0), 0.0);
        assert_eq!(cell_dist2(-3.0, 5.0, (0, 0), 10.0), 9.0);
        assert_eq!(cell_dist2(13.0, 14.0, (0, 0), 10.0), 25.0);
    }

    #[test]
    fn bands_count_from_the_nearest_anchor() {
        let v = CellView {
            cell_m: 10.0,
            bands: vec![10.0, 50.0],
            anchors: vec![[0.0, 0.0], [100.0, 0.0]],
            ..CellView::default()
        };
        assert_eq!(v.band([5.0, 9.0, 0.0]), Some(0));
        assert_eq!(v.band([70.0, 0.0, 0.0]), Some(1));
        assert_eq!(v.band([50.0, 0.0, 60.0]), Some(2));
        assert_eq!(CellView::default().band([0.0; 3]), None);
    }

    #[test]
    fn settings_are_checked() {
        let mut c = WorldCells {
            folder: "cells".into(),
            cell_m: 100.0,
            bands: vec![100.0, 400.0],
            lead: 2,
            per_tick: 500,
        };
        assert!(check_settings(&c).is_ok());
        c.bands = vec![400.0, 100.0];
        assert!(check_settings(&c).is_err());
        c.bands.clear();
        c.cell_m = 0.0;
        assert!(check_settings(&c).is_err());
    }
}
