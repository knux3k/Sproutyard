//! Engine modules: how optional parts (input, physics, audio) plug into the simulation
//! without the core depending on them.
//!
//! A module registers its component and resource types, adds systems to one of the fixed
//! [`Stage`]s, builds its runtime state after a scene is loaded, and can save and restore
//! that state for snapshots. Stages run in order every tick, on one thread.

use crate::error::Result;
use crate::registry::Registry;
use crate::sim::SavedState;
use bevy_ecs::prelude::*;
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

/// The fixed order of work inside one tick.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[deny(missing_docs)]
pub enum Stage {
    /// Turn input events into action state.
    Input,
    /// Game scripts (`engine-script`): read actions, change components.
    Script,
    /// Game logic and built-in systems (random impulses, follow, integrate).
    Logic,
    /// Physics: character controllers, the physics step, writing results back.
    Physics,
    /// Effects that read the finished tick: sounds, events.
    Effects,
    /// Bookkeeping (the tick counter).
    End,
}

/// A part of the engine or of a game: the component and resource types it adds, the systems
/// it runs and the state it keeps outside components. Pass one to `Engine::builder().module(m)`
/// (`engine-agent`). A game's modules run after the built-in ones, in the order they were
/// added, so existing scenes keep their hashes. Only `name` is required.
#[deny(missing_docs)]
pub trait Module: Send + Sync + 'static {
    /// Stable name, used as the key of this module's snapshot data.
    fn name(&self) -> &'static str;
    /// Register component and resource types (they become part of the schema).
    fn register(&self, _registry: &mut Registry) {}
    /// Add systems to the schedule, each in a [`Stage`]. Runs for every new world, on the
    /// thread that builds it (decision 1005), and so does the making of each system's
    /// `Local`s: what [`Module::init`] says of threads goes for both. A `Local` is made before
    /// [`Module::carry_over`], so it must not read what that brings.
    fn add_systems(&self, _schedule: &mut Schedule) {}
    /// Called after a scene is loaded into `world` (also after reload and restore). Build
    /// runtime state from components here. [`SceneDir`] is available.
    ///
    /// The promise (decision 0909): one world's inits run one at a time, in registration
    /// order, on one thread, with that world to themselves. That thread may be neither the
    /// one that ticks nor the one that draws (a window or headset builds the next scene's
    /// world on a thread of its own), so leave nothing bound to a thread: no `thread_local!`
    /// a system reads, no handle that only works on the thread that made it. On the web
    /// everything runs on the page's thread.
    fn init(&self, _world: &mut World) -> Result<()> {
        Ok(())
    }
    /// Runtime state that components do not capture (for snapshots).
    fn save(&self, _world: &World) -> Option<Vec<u8>> {
        None
    }
    /// [`Module::save`] for a save whose bytes are made on another thread while the game goes
    /// on (autosaves, a joining player's snapshot; decision 1006). Called on the thread that
    /// ticks, so it should only take hold of the state; the bytes must come out as
    /// [`Module::save`] would give them now. Default: [`Module::save`], on the spot.
    fn save_later(&self, world: &World) -> Option<SavedState> {
        self.save(world).map(SavedState::Bytes)
    }
    /// Restores what [`Module::save`] produced. Called after [`Module::init`].
    fn load(&self, _world: &mut World, _bytes: &[u8]) -> Result<()> {
        Ok(())
    }
    /// Files the module read at [`Module::init`] changed on disk (asset hot reload, decision
    /// 0540). Read again only what `changed` touches; when a file fails, keep the old
    /// version and return the error. Never called during a tick, and not in packaged games.
    fn reload_assets(&self, _world: &mut World, _changed: &crate::reload::AssetChanges) -> Result<()> {
        Ok(())
    }
    /// Component and resource names whose edit in a live world this module can only follow
    /// by building its state again (decision 0350): something [`Module::init`] reads once,
    /// such as a file a value names, or a check only `init` makes. A live edit that touches
    /// one reloads the whole world instead of changing it in place.
    fn reload_on_edit(&self) -> &'static [&'static str] {
        &[]
    }
    /// A live edit (decision 0350) created or changed the scene entities `ids` in place,
    /// between ticks. Bring this module's state up to date for them, as for entities a script
    /// spawned, and return the problems a scene holding them would be refused for at
    /// [`Module::init`]; the edit is then undone. Deleted entities are simply gone, as after
    /// a script's destroy.
    fn edited(&self, _world: &mut World, _ids: &[u64]) -> Result<()> {
        Ok(())
    }
    /// A [`SceneChange`] replaced `old` with `new`, whose `init` has run (decision 0348).
    /// Move into `new` the runtime state that belongs to the play session rather than to the
    /// scene, such as queued input, held keys or an input recording, so a replay or scripted
    /// input goes on across the change. Scene state stays behind: it is the new file's.
    fn carry_over(&self, _old: &mut World, _new: &mut World) {}
    /// This module's part of a rollback checkpoint ([`crate::Sim::checkpoint`], decision
    /// 0567), taken every tick a rollback game runs. Default: [`Module::save`]. A module whose
    /// state only grows during a run (a recording) may keep just its length here and take the
    /// rest from the world being left in [`Module::rewind`].
    fn checkpoint(&self, world: &World) -> Option<Vec<u8>> {
        self.save(world)
    }
    /// Puts bytes from [`Module::checkpoint`] into `new`, whose `init` has run. `old` is the
    /// world being left: the same run at the checkpoint's tick or later, so whatever only grew
    /// since the checkpoint is there to be cut back. Default: [`Module::load`].
    fn rewind(&self, _old: &mut World, new: &mut World, bytes: &[u8]) -> Result<()> {
        self.load(new, bytes)
    }
    /// The world is about to run as one of several machines that must stay identical
    /// (lockstep shared play, decision 0890), and [`SharedPlay`] is in it. Return the problems
    /// that would let this machine's world drift from the others', such as state that
    /// follows this machine's own view. A run on one machine never calls it, so what is fine
    /// there stays fine.
    fn check_shared(&self, _world: &mut World) -> Result<()> {
        Ok(())
    }
}

/// Present while the world runs as one of several machines that must stay identical
/// (decision 0890). [`crate::Sim::begin_shared`] puts it in; a module's
/// [`Module::edited`] may read it to make the [`Module::check_shared`] checks on a live
/// edit too. A runtime marker: never saved or hashed, since every machine has it.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[deny(missing_docs)]
pub struct SharedPlay;

/// The set of modules a simulation runs with.
pub type Modules = Arc<Vec<Box<dyn Module>>>;

/// The directory of the scene file; relative asset paths (models, input maps, sounds)
/// resolve against it.
#[derive(Resource, Debug, Clone, Default)]
#[deny(missing_docs)]
pub struct SceneDir(pub PathBuf);

/// A game's request to replace the running scene with another scene file (decision 0176): a
/// title screen's Continue, Load or New game. The simulation honours it after the tick that
/// set it, in headless and windowed runs alike, keeping the tick count, RNG and event log.
/// A relative path resolves against the current [`SceneDir`]. Not saved with the scene
/// beyond the tick it is set in, since the change empties it.
#[derive(Resource, bevy_reflect::Reflect, Debug, Clone, Default, PartialEq, Eq)]
pub struct SceneChange {
    pub path: String,
}

/// A ray hit: the entity, distance along the ray, hit point and surface normal.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct RayHit {
    /// The entity hit; for a solid tile (see `tile`) the tile map's entity.
    pub entity: u64,
    pub distance: f32,
    pub point: [f32; 3],
    pub normal: [f32; 3],
    /// Set when a solid cell of the tile map `entity` was hit (decision 0446).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tile: Option<TileCell>,
}

/// A cell of a tile map: layer index, column, row (row 0 is the top text row).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TileCell {
    pub layer: u8,
    pub x: i32,
    pub y: i32,
}

/// Game body keys with this bit set belong to tile maps (decision 0440): the map's scene id
/// is in bits 40 to 62, the layer in bits 32 to 39.
pub const TILE_KEY_BIT: u64 = 1 << 63;

/// The scene id of the tile map a tile body key belongs to.
pub fn tile_key_map(key: u64) -> u64 {
    (key >> 40) & 0x7f_ffff
}

/// Turns a tile body's key and a hit on it into the map's cell (decision 0446), offered by
/// the tile map module to the physics queries that must not depend on it. Arguments: world,
/// body key, hit point, surface normal. Not simulation state.
#[derive(Resource, Clone, Copy)]
pub struct TileResolve(pub fn(&World, u64, [f32; 3], [f32; 3]) -> Option<TileCell>);

/// Which colliders a ray may hit.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RayFilter {
    /// Skip this entity's collider (the shooter itself).
    pub exclude: Option<u64>,
    /// Skip sensors (trigger volumes).
    pub skip_sensors: bool,
}

/// What a module wants logged when an entity is destroyed (decision 0498): it sees the entity
/// while it still exists, so it can keep what is lost with it (a sound's place, its volume).
/// Returns `(event kind, detail)` pairs, logged with the destroyed entity's id in the tick of
/// the destroy. Offered like [`RayCaster`]: a module adds its function in `init`, scripts
/// call it, and neither depends on the other. Not simulation state.
pub type DestroyFn = fn(&World, Entity) -> Vec<(&'static str, serde_json::Value)>;

/// The [`DestroyFn`]s of the loaded modules, in the order they were added.
#[derive(Resource, Clone, Default)]
pub struct DestroyHooks(pub Vec<DestroyFn>);

impl DestroyHooks {
    /// Adds `hook` to the world's list once (`init` runs again after a reload).
    pub fn add(world: &mut World, hook: DestroyFn) {
        let mut hooks = world.get_resource_or_insert_with(DestroyHooks::default);
        if !hooks.0.iter().any(|h| std::ptr::fn_addr_eq(*h, hook)) {
            hooks.0.push(hook);
        }
    }
}

/// What a ray hit is, for code that must say more than "an entity" (a hand's target, decision
/// 0517). Physics answers body or ground itself; other modules add a [`HitKindFn`] for what
/// they own (navigation: crowd agents; fluids later). Not simulation state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitKind {
    /// Something that moves (a dynamic or kinematic body).
    Body,
    /// Fixed level geometry, or a collider without a body.
    Ground,
    /// A crowd or navigation agent.
    Agent,
    /// A fluid surface or volume.
    Fluid,
}

/// Says what kind entity `Entity` is, or `None` when the module does not own it.
pub type HitKindFn = fn(&World, Entity) -> Option<HitKind>;

/// The [`HitKindFn`]s of the loaded modules, asked in the order they were added.
#[derive(Resource, Clone, Default)]
pub struct HitKinds(pub Vec<HitKindFn>);

impl HitKinds {
    /// Adds `f` to the world's list once (`init` runs again after a reload).
    pub fn add(world: &mut World, f: HitKindFn) {
        let mut kinds = world.get_resource_or_insert_with(HitKinds::default);
        if !kinds.0.iter().any(|k| std::ptr::fn_addr_eq(*k, f)) {
            kinds.0.push(f);
        }
    }

    /// The first answer of the loaded modules for `e`.
    pub fn of(world: &World, e: Entity) -> Option<HitKind> {
        world
            .get_resource::<HitKinds>()
            .and_then(|k| k.0.iter().find_map(|f| f(world, e)))
    }
}

/// A ray query offered by a module (physics) to code that must not depend on it (scripts).
/// The module inserts this resource in its `init`; it is not simulation state. Arguments:
/// origin, direction (need not be unit length), maximum distance, filter.
#[derive(Resource, Clone, Copy)]
pub struct RayCaster(pub RayFn);

/// The signature of a [`RayCaster`]: world, origin, direction, maximum distance, filter.
pub type RayFn = fn(&World, [f32; 3], [f32; 3], f32, RayFilter) -> Option<RayHit>;

/// What a hand is doing this tick, as the hands module tells code that must not depend on it
/// (finger poses, decision 0467). Plain numbers and scene ids.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HandReading {
    /// Grip and trigger amounts, 0 to 1.
    pub grip: f32,
    pub trigger: f32,
    /// Scene id of what the hand holds, 0 for nothing.
    pub holding: u64,
    /// Scene id of the grabbable thing within reach that the hand points at, 0 for none.
    pub near: u64,
}

/// A hand reading offered by the hands module to code that must not depend on it (the
/// animation module's `HandPose`). The module inserts it in its `init`; not simulation state.
/// Argument: the hand's entity; `None` when it is not a hand.
#[derive(Resource, Clone, Copy)]
pub struct HandReader(pub fn(&World, Entity) -> Option<HandReading>);

/// Cell reads and writes offered by the tile map module to code that must not depend on it
/// (scripts' `engine.tile` and `engine.setTile`, decision 0440). The module inserts it in its
/// `init`; not simulation state. Arguments: the map's entity, layer index, column, row (row 0
/// is the top text row).
#[derive(Resource, Clone, Copy)]
pub struct TileAccess {
    /// The character in a cell; `None` outside the map, for a missing layer, or when the
    /// entity has no tile map. An empty cell is its space or other unlisted character.
    pub get: TileGetFn,
    /// Writes one cell; the error text says why it was refused. The map's drawing and
    /// colliders follow before the next physics step.
    pub set: TileSetFn,
}

/// Path sampling offered by the path module to code that must not depend on it (scripts'
/// `engine.pathAt`, decision 0426). The module inserts it in its `init`; not simulation
/// state. Arguments: the path's entity and a distance from its start in path units (wrapped
/// round a closed path, held to the ends of an open one).
#[derive(Resource, Clone, Copy)]
pub struct PathAccess {
    /// World position, world direction (unit length) and the path's whole length; `None`
    /// when the entity has no usable `Path`.
    pub at: fn(&World, Entity, f64) -> Option<PathPoint>,
}

/// A point on a path, as [`PathAccess::at`] gives it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathPoint {
    pub position: [f32; 3],
    pub tangent: [f32; 3],
    pub length: f64,
}

/// Functions run on the world just before it is read as a scene ([`crate::scene::extract`]
/// and [`crate::scene::capture`]: snapshots, state hashes, saves). A module whose working
/// state is cheaper to keep outside its components writes them here, once per read instead
/// of every tick (the fluid module's state strings, decision 0477). Named, so a module that
/// initialises again adds its function once. Not simulation state.
#[derive(Resource, Default, Clone)]
pub struct BeforeExtract(pub Vec<(&'static str, BeforeExtractFn)>);

/// One [`BeforeExtract`] function.
pub type BeforeExtractFn = fn(&mut World);

impl BeforeExtract {
    /// Adds `f` under `name` unless a function of that name is there already.
    pub fn add(world: &mut World, name: &'static str, f: BeforeExtractFn) {
        let mut hooks = world.get_resource_or_insert_with(BeforeExtract::default);
        if !hooks.0.iter().any(|(n, _)| *n == name) {
            hooks.0.push((name, f));
        }
    }

    /// Runs every function, in the order they were added.
    pub fn run(world: &mut World) {
        let Some(hooks) = world.get_resource::<BeforeExtract>() else {
            return;
        };
        // A few function pointers, copied because each call borrows the world mutably.
        let hooks = hooks.0.clone();
        for (_, f) in hooks {
            f(world);
        }
    }
}

/// [`FluidAccess::depths`] and [`FluidAccess::surfaces`]: world, points `[x, z]`, out.
pub type FluidDepths = fn(&World, &[[f32; 2]], &mut [Option<f32>]) -> usize;

/// Fluid reads and edits offered by the fluid module to code that must not depend on it
/// (scripts' `engine.fluid*` calls, decision 0719). The module inserts it in its `init`; not
/// simulation state. Points are world `x`, `z`; an area is `[x, z, radius]` (radius 0: the
/// one cell under the point, so an exact volume goes to or comes from that cell alone: a fine
/// cell where a fine tile is open); volumes are cubic metres; a type name "" means every type.
/// All act on the field with the lowest scene id. On a round world `x`, `z` are the field's
/// strip coordinates.
#[derive(Resource, Clone, Copy)]
pub struct FluidAccess {
    /// Total depth and surface height (world y) at a point; `None` outside every field.
    pub sample: fn(&World, f32, f32) -> Option<[f32; 2]>,
    /// Total depth at many points `[x, z]` at once: `out[i]` is what `sample` gives as the
    /// depth at `points[i]` (`None` outside the field), without the surface, the flow or the
    /// layers. Fills as many as both slices hold; returns how many points lie in the field.
    pub depths: FluidDepths,
    /// Surface height (world y) at many points at once, the same way: the bed's height where
    /// the field is dry.
    pub surfaces: FluidDepths,
    /// Volume of a type in an area.
    pub volume: fn(&World, &str, [f32; 3]) -> f64,
    /// Adds fluid of one type over an area; returns what fitted.
    pub add: fn(&mut World, &str, [f32; 3], f64) -> std::result::Result<f64, String>,
    /// Takes fluid from an area (a volume of 0 or less: all of it); returns what was taken.
    pub remove: fn(&mut World, &str, [f32; 3], f64) -> std::result::Result<f64, String>,
    /// [`FluidAccess::add`] in whole cubic centimetres, for exact exchanges (ground stores,
    /// WLD-16): what fitted.
    pub add_cm3: fn(&mut World, &str, [f32; 3], u64) -> std::result::Result<u64, String>,
    /// [`FluidAccess::remove`] in whole cubic centimetres: what was taken.
    pub remove_cm3: fn(&mut World, &str, [f32; 3], u64) -> std::result::Result<u64, String>,
    /// Velocity of the top layer at a point in m/s along X and Z (zero when dry); `None`
    /// outside every field.
    pub flow: fn(&World, f32, f32) -> Option<[f32; 2]>,
    /// Cubic centimetres of a type ever added to the field and ever removed from it: what it
    /// holds now is the first minus the second. `None` without a working field.
    pub ledger: fn(&World, &str) -> Option<[u64; 2]>,
}

/// The grid a [`FluidBulk`] call works by (a weather grid). Each fluid place belongs to the
/// cell its centre is in; places outside the grid are left alone.
///
/// With `faces` 0, whole-metre cells over the XZ plane: cell (0, 0) has its corner at
/// `origin`, `n[0]` columns along +X, `n[1]` rows along +Z, and only a flat field matches.
/// With `faces` above 0, a round world's face strip of six faces of `faces` cells a side
/// (`n` is `[6 * faces, faces]`, `origin` and `cell_m` unused): a place belongs by its share
/// of its face, so the two grids need not share a cell size or a face length, and only a
/// round field matches.
///
/// With `calm`, a trade lays its share over water at rest as one even volume per cell of
/// each connected body, pooled over the whole body, so the body stays asleep (see the fluid
/// module's calm bodies); the rest of each cell trades as without it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BulkGrid {
    pub origin: [i64; 2],
    pub cell_m: u32,
    pub n: [u32; 2],
    pub faces: u32,
    pub calm: bool,
}

/// [`FluidBulk::read`]: world, field (`None`: the lowest scene id), type ("" water), grid, the
/// grid cells to read (a range in row order, so a caller may read a grid in slices), out
/// (cleared, then per cell of the range `[wet, area, cm3]`: the area in cm2 of the places
/// holding the type, the area of every place, and the type's volume).
pub type FluidBulkReadFn = fn(
    &mut World,
    Option<u64>,
    &str,
    &BulkGrid,
    std::ops::Range<usize>,
    &mut Vec<[u64; 3]>,
) -> std::result::Result<(), String>;
/// [`FluidBulk::trade`]: world, field, type, grid, cm3 to take from each cell (in proportion
/// to what its places hold), cm3 to give to each (spread by area), out (cleared, then per cell
/// `[taken, given]`). Exact: the field's ledger books what moved, and only that.
pub type FluidBulkTradeFn = fn(
    &mut World,
    Option<u64>,
    &str,
    &BulkGrid,
    &[u64],
    &[u64],
    &mut Vec<[u64; 2]>,
) -> std::result::Result<(), String>;

/// Bulk water trades between a fluid field and a module that must not depend on it (the
/// weather's counted water, package WLD-23, decision 0802): a whole grid in one call, one
/// visit per fluid place. Inserted by the fluid module; not simulation state.
#[derive(Resource, Clone, Copy)]
pub struct FluidBulk {
    pub read: FluidBulkReadFn,
    pub trade: FluidBulkTradeFn,
}

/// Crowd calls offered by the crowd module (navigation, package NAV-5, decision 0492) to code
/// that must not depend on it (scripts' `engine.crowd*` calls). The module inserts it in its
/// `init`; not simulation state. Crowds and taken-out rows are named by scene entity id;
/// points are world space.
#[derive(Resource, Clone, Copy)]
pub struct CrowdAccess {
    /// Adds a row at a point: crowd, point, goal, kind, tag. Returns its row.
    pub add: CrowdAddFn,
    /// Removes a row (one taken out stays). Returns how many went (0 or 1).
    pub remove: fn(&mut World, u64, u32) -> std::result::Result<u32, String>,
    /// Sends the rows that pass a filter to a goal. Returns how many.
    pub goal: fn(&mut World, u64, CrowdFilter, u32) -> std::result::Result<u32, String>,
    /// Counts the rows that pass a filter.
    pub count: fn(&World, u64, CrowdFilter) -> std::result::Result<u64, String>,
    /// One row, or `None` for an empty slot or no such crowd.
    pub row: fn(&World, u64, u32) -> Option<CrowdRowView>,
    /// Takes a row out as an entity. Returns the entity's id.
    pub take: fn(&mut World, u64, u32) -> std::result::Result<u64, String>,
    /// Puts the row an entity stands for back where it is. Returns the row.
    pub put: fn(&mut World, u64) -> std::result::Result<u32, String>,
    /// Sends one row to a goal: crowd, row, goal.
    pub goal_row: fn(&mut World, u64, u32, u32) -> std::result::Result<(), String>,
    /// Sets one row's tag and its two numbers: crowd, row, tag, numbers.
    pub set_data: CrowdSetDataFn,
    /// Sends one row to a target of its own (package NAV-8, decision 0821): crowd, row,
    /// target.
    pub send: fn(&mut World, u64, u32, CrowdTarget) -> std::result::Result<(), String>,
    /// Rows near each of some rows (package NAV-9, decision 0823): crowd, rows, radius in
    /// metres, most per row. Nearest first.
    pub near: CrowdNearFn,
    /// A row's look (package ANI-12, decision 0824): crowd, row, look.
    pub look: fn(&mut World, u64, u32, CrowdRowLook) -> std::result::Result<(), String>,
    /// A row's body (package ANI-13, decision 0832): crowd, row, index in the `BodyTable` (0
    /// none).
    pub body: fn(&mut World, u64, u32, u32) -> std::result::Result<(), String>,
    /// A row's pose (decision 0953): crowd, row, the clip it is drawn in and its facing; `None`
    /// takes it away.
    pub pose: fn(&mut World, u64, u32, Option<CrowdRowPose>) -> std::result::Result<(), String>,
    /// Adds one row at each point (decision 0827): crowd, points, goal, kind, tag. Returns the
    /// rows in the points' order; all or nothing.
    pub add_many: CrowdAddManyFn,
    /// Sends each row to its own target (decision 0827): crowd, rows, targets (one each).
    /// Returns how many; all or nothing.
    pub send_many: CrowdSendManyFn,
    /// How fast one row walks, times its kind's speed (decision 0950): crowd, row, pace from 0
    /// to 10. Cheap enough to call for many rows a tick.
    pub pace: fn(&mut World, u64, u32, f32) -> std::result::Result<(), String>,
}

/// [`CrowdAccess::add_many`].
pub type CrowdAddManyFn =
    fn(&mut World, u64, &[[f32; 3]], u32, u32, u32) -> std::result::Result<Vec<u32>, String>;

/// [`CrowdAccess::send_many`].
pub type CrowdSendManyFn = fn(&mut World, u64, &[u32], &[CrowdTarget]) -> std::result::Result<u32, String>;

/// [`CrowdAccess::near`].
pub type CrowdNearFn = fn(&mut World, u64, &[u32], f32, u32) -> std::result::Result<Vec<Vec<u32>>, String>;

/// Where a crowd row with a destination of its own heads (package NAV-8, decision 0821),
/// beside the crowd's shared goals. Such a row's goal reads as [`CROWD_OWN_GOAL`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CrowdTarget {
    /// A world point.
    Point([f32; 3]),
    /// Another row of the same crowd, followed where it walks.
    Row(u32),
    /// An entity by scene id, followed by its `Transform`.
    Entity(u64),
}

/// The goal index a crowd row with a [`CrowdTarget`] of its own reads as.
pub const CROWD_OWN_GOAL: u32 = 65_535;

/// Scatter calls offered by the scatter module (package WLD-17, decision 0581) to code that
/// must not depend on it (scripts' `engine.scatter*` calls, agent operations). The module
/// inserts it when a scene has a scatter; not simulation state. Scatters and taken-out copies
/// are named by scene entity id, rows by their lasting id; points are world space. Edits work
/// only on a scatter with a `ScatterState`.
#[derive(Resource, Clone, Copy)]
pub struct ScatterAccess {
    /// Takes a row out as an entity (the stage's prefab when it names one, which needs the
    /// registry). Returns the entity's id.
    pub take: fn(&mut World, Option<&Registry>, u64, u64) -> std::result::Result<u64, String>,
    /// Takes many rows of one scatter out at once, updating each touched cell once.
    pub take_many: ScatterTakeManyFn,
    /// Makes the copy an entity stands for a row again where the entity is. Returns the row.
    pub put: fn(&mut World, u64) -> std::result::Result<u64, String>,
    /// Plants a new row. Returns its id.
    pub plant: fn(&mut World, u64, ScatterPlant) -> std::result::Result<u64, String>,
    /// Plants many rows of one scatter at once, updating each touched cell once.
    pub plant_many: ScatterPlantManyFn,
    /// For each point, whether any row stands within a radius of it across the ground:
    /// scatter (0: every scatter with a state), points, radius. Much cheaper than `near`
    /// when only that is asked.
    pub occupied: ScatterOccupiedFn,
    /// Moves the rows that pass a filter to a stage, at most `limit` of them (the last
    /// argument). Returns how many moved.
    pub set_stage: fn(&mut World, u64, ScatterFilter, u32, u64) -> std::result::Result<u64, String>,
    /// Sets the two numbers the game keeps on a row.
    pub set_data: fn(&mut World, u64, u64, [i32; 2]) -> std::result::Result<(), String>,
    /// Counts the rows that pass a filter.
    pub count: fn(&World, u64, ScatterFilter) -> std::result::Result<u64, String>,
    /// One row, or `None` when there is no such row.
    pub row: fn(&World, u64, u64) -> Option<ScatterRowView>,
    /// The rows nearest a point across the ground within a radius, nearest first, at most
    /// `limit` after skipping `skip`: scatter (0: every scatter with a state), point, radius,
    /// limit, skip.
    pub near: ScatterNearFn,
    /// The first copy along a ray (scatter 0: any), before anything solid the ray hook hits:
    /// origin, direction, maximum distance.
    pub ray: ScatterRayFn,
}

/// [`ScatterAccess::take_many`]: world, registry, scatter, rows. The result has one entry per
/// row, in order: the entity's id, or why that row was not taken (it is not there, or `take`
/// would have refused it). The other rows are taken all the same. A row listed again is not
/// there the second time. Rows, entity ids and state end as with that many `take` calls.
pub type ScatterTakeManyFn = fn(
    &mut World,
    Option<&Registry>,
    u64,
    &[u64],
) -> std::result::Result<Vec<std::result::Result<u64, String>>, String>;
/// [`ScatterAccess::plant_many`]: world, scatter, rows, spacing. The result has one entry per
/// row, in order: its id, or `None` when `spacing` is above 0 and a row of this scatter,
/// one planted earlier in the same call included, stands within that many metres across the
/// ground. With no row skipped this ends with the rows, ids and copies that many `plant` calls
/// give. A bad row is an error and nothing is planted.
pub type ScatterPlantManyFn =
    fn(&mut World, u64, &[ScatterPlant], f32) -> std::result::Result<Vec<Option<u64>>, String>;
/// [`ScatterAccess::occupied`]: world, scatter, points, radius.
pub type ScatterOccupiedFn = fn(&World, u64, &[[f32; 3]], f32) -> Vec<bool>;
/// [`ScatterAccess::near`]: world, scatter, point, radius, limit, skip.
pub type ScatterNearFn = fn(&World, u64, [f32; 3], f32, usize, usize) -> Vec<ScatterRowView>;
/// [`ScatterAccess::ray`]: world, scatter, origin, direction, maximum distance.
pub type ScatterRayFn = fn(&World, u64, [f32; 3], [f32; 3], f32) -> Option<ScatterRowView>;

/// What [`ScatterAccess::plant`] places: an item index, a stage, a world point (the copy
/// stands on the scatter's surface below it when there is one), a turn about +Y in degrees
/// and a size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScatterPlant {
    pub item: u32,
    pub stage: u32,
    pub at: [f32; 3],
    pub turn_degrees: f32,
    pub scale: f32,
}

/// Which scatter rows a call applies to: every condition given must hold.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ScatterFilter {
    pub item: Option<u32>,
    pub stage: Option<u32>,
    /// Within a radius across the ground: world x, z and radius.
    pub near: Option<[f32; 3]>,
    /// Cells `from..to` by index only.
    pub cells: Option<[u32; 2]>,
}

/// A scatter row as games see it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct ScatterRowView {
    pub scatter: u64,
    pub row: u64,
    pub item: u32,
    pub stage: u32,
    /// Passes the row has aged at its stage.
    pub age: u32,
    /// The two numbers the game keeps on the row.
    pub data: [i32; 2],
    /// Base point, turn about +Y in degrees, size (the stage's included).
    pub position: [f32; 3],
    pub turn_degrees: f32,
    pub scale: f32,
    pub cell: u32,
    /// From the point or the ray's origin, in metres (0 for [`ScatterAccess::row`]).
    pub distance: f32,
}

/// Route queries offered by the navigation module (package NAV-2, decision 0488) to code that
/// must not depend on it (scripts' `engine.navPath` and `engine.navReachable`). The module
/// inserts it in its `init`; not simulation state.
#[derive(Resource, Clone, Copy)]
pub struct NavAccess {
    pub path: NavPathFn,
}

/// [`NavAccess::path`]: world, surface or area entity id, world `from` and `to`, metres of
/// clearance beyond the area's. `Ok(None)`: this tick's queries are used up, or the surface is
/// not baked yet; ask again next tick. `Err`: no such surface.
pub type NavPathFn =
    fn(&mut World, u64, [f32; 3], [f32; 3], f32) -> std::result::Result<Option<NavRoute>, String>;

/// A route as [`NavAccess::path`] gives it: corners in world space on the ground, the goal
/// last when `complete`; otherwise the route ends as close as it gets.
#[derive(Debug, Clone, PartialEq)]
pub struct NavRoute {
    pub corners: Vec<[f32; 3]>,
    pub complete: bool,
}

/// [`CrowdAccess::set_data`]: world, crowd, row, tag, the row's two numbers.
pub type CrowdSetDataFn = fn(&mut World, u64, u32, u32, [f32; 2]) -> std::result::Result<(), String>;

/// [`CrowdAccess::add`]: world, crowd, point, goal, kind, tag.
pub type CrowdAddFn = fn(&mut World, u64, [f32; 3], u32, u32, u32) -> std::result::Result<u32, String>;

/// Which crowd rows a call applies to: every condition given must hold.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CrowdFilter {
    pub goal: Option<u32>,
    pub kind: Option<u32>,
    pub tag: Option<u32>,
    /// Within a sphere: world x, y, z and radius.
    pub near: Option<[f32; 4]>,
}

/// How a crowd row's drawn copy looks beside its kind's tint (package ANI-12, decision 0824):
/// the values `CrowdCopy` carries, kept for the row by the crowd and given to its copy each
/// frame. What they mean (which parts, which patches) is the drawing entity's `CrowdLooks`.
/// The default is a row with no look of its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrowdRowLook {
    /// Second colour, red, green, blue and strength, each 0 to 1.
    pub second: [f32; 4],
    /// How much of the copy shows, 0 to 1.
    pub fade: f32,
    /// Patch number (1 is the first; 0 none) and the place it goes, each at most 255.
    pub patch: u32,
    pub patch_place: u32,
    /// Hide mask over `CrowdLooks::hide_parts`.
    pub hide: u32,
}

impl Default for CrowdRowLook {
    fn default() -> Self {
        Self {
            second: [1.0, 1.0, 1.0, 0.0],
            fade: 1.0,
            patch: 0,
            patch_place: 0,
            hide: 0,
        }
    }
}

/// How a crowd row is drawn while it holds a pose (decision 0953), such as lying asleep: one
/// clip of its draw entity's bake, whatever the row does, facing one way.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CrowdRowPose {
    /// Clip, by its index in the bake (`anim_bake_crowd` lists them in order).
    pub clip: u32,
    /// Turn about the row's up in degrees, as `CrowdCopy::yaw_degrees`.
    pub yaw_degrees: f32,
}

/// A crowd row as games see it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrowdRowView {
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    /// `waiting`, `moving`, `arrived`, `blocked` or `out`.
    pub status: &'static str,
    pub goal: u32,
    pub kind: u32,
    pub tag: u32,
    pub data: [f32; 2],
    pub band: u32,
    /// Times its kind's speed (decision 0950).
    pub pace: f32,
}

/// [`TileAccess::get`]: world, map entity, layer, column, row.
pub type TileGetFn = fn(&World, Entity, usize, i64, i64) -> Option<char>;
/// [`TileAccess::set`]: world, map entity, layer, column, row, character.
pub type TileSetFn = fn(&mut World, Entity, usize, i64, i64, char) -> std::result::Result<(), String>;

/// A shape for a script's overlap or sweep query, in metres. The names are those of the
/// `observe_overlap` and `observe_shape_cast` operations; capsules and cylinders lie along Y.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum QueryShape {
    Ball { radius: f32 },
    Cuboid { half_extents: [f32; 3] },
    Capsule { half_height: f32, radius: f32 },
    Cylinder { half_height: f32, radius: f32 },
}

/// Which colliders a shape query or a ray-all query sees (scene entities only).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct QueryFilter {
    /// Skip this entity's collider (the asker itself).
    pub exclude: Option<u64>,
    pub skip_sensors: bool,
    /// Only colliders on one of these layers (`CollisionLayers.member` bits); 0 = every layer.
    pub layers: u32,
}

/// Where a shape sits: position and quaternion x, y, z, w.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
}

/// Entities overlapping a shape, ordered by id. Offered by physics, like [`RayCaster`].
#[derive(Resource, Clone, Copy)]
pub struct OverlapQuery(pub OverlapFn);
pub type OverlapFn = fn(&World, QueryShape, Pose, QueryFilter) -> std::result::Result<Vec<u64>, String>;

/// The first hit of a shape swept from a pose along a direction up to a distance.
#[derive(Resource, Clone, Copy)]
pub struct ShapeCastQuery(pub ShapeCastFn);
pub type ShapeCastFn =
    fn(&World, QueryShape, Pose, [f32; 3], f32, QueryFilter) -> std::result::Result<Option<RayHit>, String>;

/// Present while the scene has physics, saying whether it runs in 2D (the XY plane). Set by
/// the physics module in its `init`, for modules that must not depend on it: navigation lays a
/// flat area in XY in 2D and probes it with [`ShapeCastQuery`] and [`OverlapQuery`] (decision
/// 0486). Not simulation state.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhysicsPlane {
    pub two_d: bool,
}

/// Every collider along a ray, nearest first (ties by id).
#[derive(Resource, Clone, Copy)]
pub struct RayAllQuery(pub RayAllFn);
pub type RayAllFn = fn(&World, [f32; 3], [f32; 3], f32, QueryFilter) -> Vec<RayHit>;

/// The nearest collider along a ray with the same sight as [`RayAllQuery`]: scripts' `raycast`
/// uses it so a solid tile stops the ray (decision 0446).
#[derive(Resource, Clone, Copy)]
pub struct RayFirstQuery(pub RayFirstFn);
pub type RayFirstFn = fn(&World, [f32; 3], [f32; 3], f32, QueryFilter) -> Option<RayHit>;

/// Something that happened during a tick (a collision, a jump, a sound). Not simulation
/// state: it is a record for observation and tests, and is not part of the state hash.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[deny(missing_docs)]
pub struct EngineEvent {
    /// The tick it happened in.
    pub tick: u64,
    /// What happened, a short lower-case word such as `collision`.
    pub kind: String,
    /// The entity it happened to (scene id), if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity: Option<u64>,
    /// A second entity involved (scene id), if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other: Option<u64>,
    /// Extra values of this kind of event; null when none.
    #[serde(skip_serializing_if = "serde_json::Value::is_null")]
    pub detail: serde_json::Value,
}

/// Recent events, oldest first. Bounded so long runs keep steady memory (decision 0032): a
/// ring of at most `EventLog::KEEP` events; each push past that drops the oldest event and
/// counts it in `dropped`. The trim depends only on the event count, so it is
/// deterministic. Readers that keep a position use absolute positions: event `i` of
/// `events` has absolute position `dropped + i`.
#[derive(Resource, Debug, Clone, Default)]
#[deny(missing_docs)]
pub struct EventLog {
    /// The kept events, oldest first.
    pub events: VecDeque<EngineEvent>,
    /// Events removed from the front so far.
    pub dropped: u64,
}

impl EventLog {
    /// Events kept. Far more than one tick produces; about 10 MB of typical events.
    pub const KEEP: usize = 16_384;

    /// Records an event, dropping the oldest one when the log is full.
    pub fn push(
        &mut self,
        tick: u64,
        kind: &str,
        entity: Option<u64>,
        other: Option<u64>,
        detail: serde_json::Value,
    ) {
        if self.events.len() >= Self::KEEP {
            self.events.pop_front();
            self.dropped += 1;
        }
        self.events.push_back(EngineEvent {
            tick,
            kind: kind.into(),
            entity,
            other,
            detail,
        });
    }

    /// Absolute position after the last event (events ever pushed).
    pub fn end(&self) -> u64 {
        self.dropped + self.events.len() as u64
    }

    /// Forgets events of tick `tick` and later, from the back: a world restored to `tick`
    /// never had them (decision 0367), so a reader of the previous tick does not see a
    /// future that was left. Positions of the events kept do not change.
    pub fn rewind(&mut self, tick: u64) {
        while self.events.back().is_some_and(|e| e.tick >= tick) {
            self.events.pop_back();
        }
    }

    /// Events from absolute position `from` on (all held events if `from` was dropped).
    pub fn since(&self, from: u64) -> impl Iterator<Item = &EngineEvent> {
        let skip = from.saturating_sub(self.dropped).min(self.events.len() as u64) as usize;
        self.events.range(skip..)
    }

    /// Events of one tick, found from the end (cheap for the current or last tick).
    pub fn of_tick(&self, tick: u64) -> impl Iterator<Item = &EngineEvent> {
        let start = self
            .events
            .iter()
            .rposition(|e| e.tick < tick)
            .map_or(0, |i| i + 1);
        self.events.range(start..).filter(move |e| e.tick == tick)
    }
}

/// The key in [`SimSnapshot::modules`] that is no module (decision 0888): the scene folder the
/// state was taken in, relative to the folder the simulation started in, as UTF-8 words
/// joined by `/` (`../b`). Present only when the two differ; without it a restore uses the
/// start folder, as a fresh simulation always did.
pub const SCENE_FOLDER: &str = "core.scene_folder";

/// A complete, restorable copy of a simulation's state.
#[derive(Debug, Clone)]
#[deny(missing_docs)]
pub struct SimSnapshot {
    /// Canonical scene text of the world (components and registered resources).
    pub scene: String,
    /// The tick the copy was taken at.
    pub tick: u64,
    /// The random generator's state.
    pub rng: u64,
    /// Per-module runtime state, keyed by module name, and the scene folder under
    /// [`SCENE_FOLDER`].
    pub modules: BTreeMap<&'static str, Vec<u8>>,
}

/// A registry with the built-in types plus every module's types.
pub fn registry_with(modules: &[Box<dyn Module>]) -> Registry {
    let mut r = crate::default_registry();
    for m in modules {
        m.register(&mut r);
    }
    r
}

#[cfg(test)]
mod event_log_tests {
    use super::EventLog;

    #[test]
    fn the_event_log_is_bounded_and_positions_stay_absolute() {
        let mut log = EventLog::default();
        let n = 5 * EventLog::KEEP as u64 + 17;
        for i in 0..n {
            log.push(i / 4, "e", Some(i), None, serde_json::Value::Null);
            assert!(log.events.len() <= EventLog::KEEP);
        }
        assert_eq!(log.end(), n);
        assert_eq!(log.dropped + log.events.len() as u64, n);
        // Absolute positions: the last three events, and an old position falls back to all.
        let tail: Vec<u64> = log.since(n - 3).map(|e| e.entity.unwrap()).collect();
        assert_eq!(tail, [n - 3, n - 2, n - 1]);
        assert_eq!(log.since(0).count(), log.events.len());
        assert_eq!(log.since(n + 10).count(), 0);
        // One tick's events, found from the end.
        let last_tick = (n - 1) / 4;
        let ids: Vec<u64> = log.of_tick(last_tick).map(|e| e.entity.unwrap()).collect();
        assert_eq!(ids, ((last_tick * 4)..n).collect::<Vec<_>>());
    }
}
