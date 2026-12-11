//! Hooks for loading a world by position (package WLD-11, decision 0377).
//!
//! The world cells module (`engine-cells`) cuts a large world into square cells and loads the
//! cells near simulation anchors. Core does not know it; it offers two hook resources, the
//! pattern of [`TileAccess`](crate::module::TileAccess):
//!
//! - [`CellStreamer`]: work the module does between ticks, right after scene composition,
//!   with the registry and the module list in hand (loading a cell is an added scene). The
//!   simulation calls it once per tick from [`Sim::step`](crate::Sim::step).
//! - [`CellAccess`]: read-only questions any module or script may ask: is a cell live, which
//!   cell is a point in, and which detail band is a point in. Crowds, animation, fluids and
//!   sound scale their work by the same answer, so two machines do the same work.
//!
//! Neither is simulation state: the module inserts both in its `init`. A world without the
//! module has neither, and costs one missing-resource check per tick.

use crate::module::Modules;
use crate::registry::Registry;
use bevy_ecs::prelude::*;
use std::path::Path;

/// A cell's state as [`CellAccess::state`] reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellState {
    /// Not loaded and not asked for.
    Unloaded,
    /// Asked for: its entities are arriving, switched off, until the tick it goes live.
    Arriving,
    /// Loaded and running.
    Live,
}

impl CellState {
    /// The word scripts and operations use.
    pub fn as_str(self) -> &'static str {
        match self {
            CellState::Unloaded => "unloaded",
            CellState::Arriving => "arriving",
            CellState::Live => "live",
        }
    }
}

/// [`CellAccess::state`]: world, cell column (x), cell row (z).
pub type CellStateFn = fn(&World, i32, i32) -> CellState;
/// [`CellAccess::cell_of`]: world, point. `None` when the world has no cells.
pub type CellOfFn = fn(&World, [f32; 3]) -> Option<(i32, i32)>;
/// [`CellAccess::band`]: world, point. `None` when the world has no cells or no anchor.
pub type BandFn = fn(&World, [f32; 3]) -> Option<u32>;
/// [`CellAccess::loaded`]: world, list to fill. Returns the cell side in metres.
pub type LoadedFn = fn(&World, &mut Vec<(i32, i32)>) -> f32;

/// Questions about the loaded world, offered by the world cells module to code that must not
/// depend on it. Answers read the state as of the end of the last tick, so every reader in a
/// tick sees the same answer.
#[derive(Resource, Clone, Copy)]
pub struct CellAccess {
    pub state: CellStateFn,
    pub cell_of: CellOfFn,
    /// Band 0 is full detail; band `n` is beyond the `n`th distance from the nearest anchor;
    /// one past the last distance is "beyond every band".
    pub band: BandFn,
    /// Appends every cell that is live or arriving, sorted by (x, z), and returns the cell
    /// side in metres: what a module that loads its own data by cells (terrain tiles, WLD-9)
    /// keeps in memory. The caller's list is not cleared.
    pub loaded: LoadedFn,
}

/// [`CellStreamer`]: world, registry, modules, the running scene's folder.
pub type StreamFn = fn(&mut World, &Registry, &Modules, &Path);

/// Between-tick work of the world cells module: ask, load, switch on and unload cells.
#[derive(Resource, Clone, Copy)]
pub struct CellStreamer(pub StreamFn);

/// Runs the world's [`CellStreamer`], if it has one. Called by the simulation after scene
/// composition each tick.
pub(crate) fn stream(world: &mut World, registry: &Registry, modules: &Modules, dir: &Path) {
    if let Some(CellStreamer(run)) = world.get_resource::<CellStreamer>().copied() {
        run(world, registry, modules, dir);
    }
}

/// Derived state after entities were created, changed or deleted between ticks (`Off`
/// markers, children's places, each module for the entities `ids`, `created` when they are
/// new), as live edits and added scenes do. For modules that spawn or remove scene entities
/// from a [`CellStreamer`].
pub fn settle(world: &mut World, modules: &Modules, ids: &[u64], created: bool) -> crate::Result<()> {
    crate::live_edit::settle_world(world, modules, ids, created)
}
