//! Terrain (decisions 0428 to 0430, package WLD-3): ground from a height image or a noise
//! recipe, up to four painted layers, edited while a game runs.
//!
//! - [`Terrain`] on an entity is the whole terrain: sizes, the height source, layers and the
//!   edits made so far (one string per edited block, written by the module).
//! - Heights are whole steps of `step_mm` millimetres (`u16`), so every edit gives the same
//!   bytes on every machine ([`grid`]). Edits come from the `terrain_edit` operation, from
//!   scripts (`engine.terrainEdit`), from Rust ([`edit`]) and through the ground seam.
//! - Drawing: chunks of [`grid::CHUNK`] cells, each a game mesh per detail level with a skirt
//!   ([`mesh`]); a bulk draw hook picks the level by distance and the renderer culls chunks
//!   as it culls any copy. One built-in game shader blends the layers.
//! - Collision: one fixed height field body per chunk. An edit rebuilds only the chunks it
//!   touched, their meshes and their colliders, before the next physics step.
//! - The ground seam (`engine_core::ground`): heights and weights of a rectangle in whole
//!   millimetres, a version per chunk, the rectangles changed this tick, the game's numbers
//!   per layer. Fluids and navigation read it without depending on this crate.
//!
//! Ownership: the scene data lives in the component. The module's [`TerrainWorld`] resource
//! owns the integer grid of every terrain, the encoded edit strings it last wrote and the
//! body keys; meshes go into `GameMeshes` as shared `Arc`s.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod codec;
pub mod grid;
pub mod mesh;
pub mod recipe;
mod round;
pub mod stores;
pub mod tiles;

pub use stores::{GroundStore, GroundStores, StoreLedger, StoreStart, StoreTile};
pub use tiles::{TerrainTiles, TileEdits, TileKey};

use bevy_ecs::change_detection::Tick;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::active::Off;
use engine_core::ground::{GroundAccess, GroundEdit, GroundRead, GroundRect, NO_GROUND, to_mm};
use engine_core::mesh::GameMeshes;
use engine_core::module::{EventLog, SceneDir};
use engine_core::scene::SceneId;
use engine_core::shader::{GameShaders, ShaderMaterial};
use engine_core::spatial::{BulkDraw, BulkDrawContext, BulkDrawHooks, Color, Hidden, Transform, Vec3};
use engine_core::{Diagnostic, Errors, Module, Registry, Result};
use engine_physics::components::{BodyKind, ColliderShape};
use engine_physics::{GameBody, Physics};
use grid::{CHUNK, Grid, MAX_VERTICES};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Stable error codes.
pub mod codes {
    /// A terrain's fields are out of range.
    pub const TERRAIN: &str = "terrain.terrain";
    /// The height or splat image cannot be read.
    pub const IMAGE: &str = "terrain.image";
    /// An edit string cannot be read.
    pub const EDITS: &str = "terrain.edits";
    /// A tile file cannot be read (WLD-9).
    pub const TILE: &str = "terrain.tile";
    /// A stroke reaches a tile that is not loaded; nothing changed (WLD-9).
    pub const TILE_UNLOADED: &str = "terrain.tile_unloaded";
    /// A save's terrain part does not fit the tiles it was saved with.
    pub const PART: &str = "terrain.part";
    /// A ground read on a round world spans two faces; read each face (WLD-15, decision
    /// 0606).
    pub const CROSSES_FACE: &str = "terrain.crosses_face";
    /// A ground store's definition is out of range (WLD-16).
    pub const STORE: &str = "terrain.store";
    /// A ground store's saved amounts cannot be read.
    pub const STORE_AMOUNTS: &str = "terrain.store_amounts";
    /// A world recipe cannot be read, or does not fit its tiles (WLD-18).
    pub const RECIPE: &str = "terrain.recipe";
}

/// Game body keys with this bit set belong to terrains. Bits 24..62 hold the terrain's
/// scene id, 0..24 the chunk (for tiles: the chunk's number across the whole world).
pub const KEY_BIT: u64 = 1 << 62;
/// The name of the built-in layer shader in `GameShaders`.
pub const SHADER: &str = "engine/terrain";
/// Most layers.
pub const MAX_LAYERS: usize = 4;

/// Ground on one entity. Its corner (cell 0, 0) is at the entity's position; columns run
/// along +X and rows along +Z. Only the position of the `Transform` is used: a terrain is
/// never turned or scaled, so its millimetres are world millimetres.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Terrain {
    /// Greyscale PNG relative to the scene (16 bits keep every step; black 0, white 65535
    /// steps), resampled to the vertex grid by nearest pixel. Empty: flat at 0.
    pub heights: String,
    /// Noise added on top of the image.
    pub noise: TerrainNoise,
    /// Cells along X and Z (vertices are one more each way).
    pub columns: u32,
    pub rows: u32,
    /// Cell side in millimetres (10 to 100000).
    pub cell_mm: u32,
    /// One height step in millimetres (1 to 1000): 65535 steps is the tallest ground.
    pub step_mm: u32,
    /// Up to four layers, blended by the weights.
    pub layers: Vec<TerrainLayer>,
    /// RGBA PNG of layer weights (red layer 0 ... alpha layer 3), resampled like `heights`.
    /// Empty: layer 0 everywhere.
    pub splat: String,
    /// Edits made since the scene was made, one string per edited block. Written by the
    /// module; leave it empty and edit with `terrain_edit`.
    pub edits: Vec<String>,
}

/// Layered noise added to the heights (`engine_core::noise::fbm2`). `amplitude_m` 0 is off.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct TerrainNoise {
    /// 0 value, 1 gradient, 2 simplex.
    pub kind: u32,
    pub seed: u32,
    /// Size of the largest hills in metres.
    pub wavelength_m: f32,
    /// Height from the lowest to the highest point the noise adds, in metres.
    pub amplitude_m: f32,
    /// Octaves, 1 to 16 (0 counts as 1).
    pub octaves: u32,
}

/// One layer: a tiling colour image times a colour, and the game's own numbers.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct TerrainLayer {
    /// PNG relative to the scene, or a `builtin:` image; empty is white.
    pub texture: String,
    /// Linear colour the texture is multiplied by.
    pub color: Color,
    pub roughness: f32,
    /// Metres one repeat of the texture covers.
    pub tiling_m: f32,
    /// Numbers the game gives this layer (soaking, friction, worth): stored and handed back
    /// through the ground seam, never read by the engine.
    pub numbers: Vec<i64>,
}

pub struct TerrainModule;

/// What the module built from the terrains. Not simulation state: it is rebuilt from the
/// components at load and after a restore.
#[derive(Resource, Default)]
pub struct TerrainWorld {
    terrains: BTreeMap<u64, State>,
    /// Tiled terrains by scene id (WLD-9).
    tiles: BTreeMap<u64, tiles::TileSet>,
    /// Reused list of loaded cells, so following cells allocates nothing per tick.
    scratch: Vec<(i32, i32)>,
    /// Ground rectangles changed, numbered (decision 0897): readers of the per-tick list get
    /// what came since the end of the last tick, numbered readers what came since they read.
    changed: engine_core::ground::GroundLog,
    last: Option<Tick>,
    /// The first refresh after a load or a restore is done. The tiles that refresh loads are
    /// not a change of the ground: readers read it whole after a load and kept what they read
    /// in a restore, and a restore that told them otherwise would part from the run it copies.
    started: bool,
    /// Prepared world recipes (WLD-18), bounded.
    recipes: recipe::RecipeCache,
    /// Tiled grounds whose recipe failed, with the look it failed at: not read again until
    /// the look changes.
    recipe_failed: BTreeMap<u64, u64>,
}

struct State {
    entity: Entity,
    look: u64,
    /// World millimetres of the corner (x, y, z) and the same in metres for drawing.
    origin_mm: [i64; 3],
    origin: [f32; 3],
    grid: Grid,
    /// The edit strings last written into the component, by block.
    encoded: BTreeMap<usize, String>,
    versions: Vec<u64>,
    /// Chunks whose meshes and collider must be rebuilt at the next refresh.
    dirty: BTreeSet<usize>,
    /// Body key per chunk that has one.
    bodies: BTreeMap<usize, u64>,
    /// Mesh names per chunk and level, made once.
    names: Vec<[Arc<str>; mesh::LEVELS]>,
    shader: ShaderMaterial,
    numbers: Vec<Vec<i64>>,
    off: bool,
}

/// Counts for operations and tests.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct TerrainInfo {
    pub columns: usize,
    pub rows: usize,
    pub chunks: usize,
    pub edited_blocks: usize,
    pub bodies: usize,
    /// Lowest and highest ground in metres (world).
    pub low_m: f64,
    pub high_m: f64,
}

impl Module for TerrainModule {
    fn name(&self) -> &'static str {
        "terrain"
    }

    fn register(&self, r: &mut Registry) {
        r.register_component::<Terrain>();
        r.register_component::<TerrainTiles>();
        r.register_component::<GroundStores>();
        r.register_component::<recipe::WorldRecipe>();
        // Edited tiles are written as save parts (decision 0376), and so are the ground
        // stores' tiles (decision 0579).
        r.add_parts(tiles::PARTS);
        r.add_parts(stores::PARTS);
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        // After scripts (edits made this tick) and before physics (they collide this tick).
        // Tiles load in the same pass, after world cells chose this tick's cells.
        schedule.add_systems(terrain_tick.in_set(engine_core::sets::LogicSet::Terrain));
        schedule.add_systems(terrain_end.in_set(engine_core::sets::EndSet::Terrain));
    }

    fn reload_on_edit(&self) -> &'static [&'static str] {
        &["Terrain", "TerrainTiles", "GroundStores", "WorldRecipe"]
    }

    fn init(&self, world: &mut World) -> Result<()> {
        world.remove_resource::<TerrainWorld>();
        world.remove_resource::<engine_core::climate::ClimateAccess>();
        if !any_terrain(world) {
            return Ok(());
        }
        install(world);
        let errors = refresh(world);
        stores::install(world);
        stores::sync(world);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Errors(errors))
        }
    }

    // On a restore `init` builds the grid from the component (whose edit strings are the
    // snapshot's) with the same body keys, and the physics snapshot then puts back the bodies
    // exactly as they were, contacts included. The snapshot data is only the numbered change
    // log (decision 0897), and only while it keeps changes that readers may not have read:
    // a change made after a reader's read is still owed to it after a restore.
    fn save(&self, world: &World) -> Option<Vec<u8>> {
        let tw = world.get_resource::<TerrainWorld>()?;
        tw.changed.has_kept().then(|| tw.changed.to_bytes())
    }

    fn load(&self, world: &mut World, bytes: &[u8]) -> Result<()> {
        let Some(log) = engine_core::ground::GroundLog::from_bytes(bytes) else {
            return Err(Errors(vec![Diagnostic::error(
                codes::TERRAIN,
                "the terrain's saved change log is damaged",
            )]));
        };
        if let Some(mut tw) = world.get_resource_mut::<TerrainWorld>() {
            tw.changed = log;
        }
        Ok(())
    }

    fn reload_assets(&self, world: &mut World, changed: &engine_core::reload::AssetChanges) -> Result<()> {
        let touched = {
            let mut q = world.query::<&Terrain>();
            q.iter(world).any(|t| {
                changed.touches(&t.heights)
                    || changed.touches(&t.splat)
                    || t.layers.iter().any(|l| changed.touches(&l.texture))
            })
        };
        let recipe_touched = {
            let mut q = world.query::<&recipe::WorldRecipe>();
            q.iter(world).any(|r| changed.touches(&r.file))
        };
        if !touched && !recipe_touched {
            return Ok(());
        }
        if let Some(mut tw) = world.get_resource_mut::<TerrainWorld>() {
            for s in tw.terrains.values_mut() {
                s.look = 0;
            }
            if recipe_touched {
                tiles::forget_looks(&mut tw);
            }
            tw.last = None;
        }
        let errors = refresh(world);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Errors(errors))
        }
    }
}

fn install(world: &mut World) {
    BulkDrawHooks::add(world, draw);
    GameShaders::set_in(world, SHADER, SHADER_SOURCE);
    world.insert_resource(GroundAccess {
        heights: seam_heights,
        weights: seam_weights,
        version: seam_version,
        changed: seam_changed,
        numbers: seam_numbers,
        height_at: seam_height_at,
        edit: seam_edit,
        coarse_heights: seam_coarse_heights,
    });
    world.insert_resource(engine_core::ground::GroundFaces {
        face_mm: seam_face_mm,
    });
    world.insert_resource(engine_core::ground::GroundChanges {
        since: seam_changes_since,
    });
    world.insert_resource(engine_core::climate::ClimateAccess {
        at: tiles::climate_at,
        keep: tiles::climate_keep,
    });
    if !world.contains_resource::<TerrainWorld>() {
        world.insert_resource(TerrainWorld::default());
    }
}

fn any_terrain(world: &mut World) -> bool {
    world
        .try_query::<&Terrain>()
        .is_some_and(|mut q| q.iter(world).next().is_some())
        || world
            .try_query::<&TerrainTiles>()
            .is_some_and(|mut q| q.iter(world).next().is_some())
}

/// `present` is kept by the system between ticks: building a query each tick (as
/// `any_terrain` does) allocates its archetype lists, about a dozen allocations a tick in a
/// scene that has no terrain at all.
/// Entities with either kind of ground.
type AnyGround = Or<(With<Terrain>, With<TerrainTiles>)>;

/// What a refresh reads of each terrain's entity.
type TerrainQuery = QueryState<(
    Entity,
    &'static SceneId,
    &'static Terrain,
    Option<&'static Transform>,
    Has<Off>,
)>;

/// The queries a terrain refresh reads, kept between ticks in `terrain_tick`'s `Local`:
/// building a query walks every archetype, which cost more than the rest of an idle tick.
/// The schedule is rebuilt whenever the sim swaps its world, so these belong to the world
/// they read.
struct RefreshQueries {
    terrains: TerrainQuery,
    tiles: tiles::TileSetQuery,
}

impl FromWorld for RefreshQueries {
    fn from_world(world: &mut World) -> Self {
        Self {
            terrains: world.query(),
            tiles: world.query(),
        }
    }
}

fn terrain_tick(world: &mut World, present: &mut QueryState<(), AnyGround>, mut q: Local<RefreshQueries>) {
    if !world.contains_resource::<TerrainWorld>() && present.iter(world).next().is_none() {
        return;
    }
    let (errors, moves) = refresh_with(world, true, &mut q);
    tiles::log_moves(world, &moves);
    // Stores follow the tiles loaded this tick (WLD-16).
    stores::sync(world);
    if errors.is_empty() {
        return;
    }
    let tick = world
        .get_resource::<engine_core::builtin::SimClock>()
        .map_or(0, |c| c.tick);
    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
        for d in errors {
            log.push(
                tick,
                "terrain_error",
                d.entity,
                None,
                serde_json::json!({ "code": d.code, "message": d.message }),
            );
        }
    }
}

fn terrain_end(world: &mut World) {
    if let Some(mut tw) = world.get_resource_mut::<TerrainWorld>() {
        tw.changed.end_tick();
    }
    stores::end(world);
}

/// Brings grids, meshes and colliders up to date with every terrain: a terrain whose fields
/// changed (other than by the module's own edits) is built again whole; chunks that edits
/// touched are rebuilt alone. Cheap when nothing changed. Returns a diagnostic per terrain
/// that cannot be built (it is then not drawn and has no colliders).
pub fn refresh(world: &mut World) -> Vec<Diagnostic> {
    let mut q = RefreshQueries::from_world(world);
    refresh_with(world, false, &mut q).0
}

/// [`refresh`]; `ticking` also loads and unloads tiles by world cells (only in the fixed
/// step, so every machine does it in the same tick) and returns the tile moves to log.
fn refresh_with(
    world: &mut World,
    ticking: bool,
    q: &mut RefreshQueries,
) -> (Vec<Diagnostic>, Vec<tiles::Move>) {
    if !world.contains_resource::<TerrainWorld>() {
        install(world);
    }
    let Some(mut tw) = world.remove_resource::<TerrainWorld>() else {
        return (Vec::new(), Vec::new());
    };
    let this_run = world.read_change_tick();
    let dir = world
        .get_resource::<SceneDir>()
        .map(|d| d.0.clone())
        .unwrap_or_default();
    let mut errors = Vec::new();
    let mut list: Vec<(Entity, u64, Transform, bool)> = q
        .terrains
        .iter(world)
        .map(|(e, id, _, t, off)| (e, id.0, t.copied().unwrap_or_default(), off))
        .collect();
    list.sort_by_key(|t| t.1);
    let mut seen = Vec::with_capacity(list.len());
    for (e, id, t, off) in list {
        seen.push(id);
        let changed = match tw.last {
            None => true,
            Some(last) => world
                .entity(e)
                .get_change_ticks::<Terrain>()
                .is_none_or(|c| c.is_changed(last, this_run)),
        };
        let Some(terrain) = world.get::<Terrain>(e) else {
            continue;
        };
        let look = look_hash(terrain, &t, off);
        if let Some(s) = tw.terrains.get_mut(&id) {
            s.entity = e;
            let same_edits = terrain.edits.len() == s.encoded.len()
                && terrain.edits.iter().zip(s.encoded.values()).all(|(a, b)| a == b);
            if s.look == look && (!changed || same_edits) {
                continue;
            }
        }
        match build(terrain, id, e, &t, off, look, &dir) {
            Ok(state) => {
                drop_terrain(world, &mut tw, id);
                tw.terrains.insert(id, state);
            }
            Err((code, msg)) => {
                drop_terrain(world, &mut tw, id);
                errors.push(
                    Diagnostic::error(code, msg).entity(id).component("Terrain").fix(
                        "`terrain_sample` with `info` shows the terrain; fix the field the message names",
                    ),
                );
            }
        }
    }
    let gone: Vec<u64> = tw
        .terrains
        .keys()
        .filter(|id| !seen.contains(id))
        .copied()
        .collect();
    for id in gone {
        drop_terrain(world, &mut tw, id);
    }
    let physics = world.contains_resource::<Physics>();
    let ids: Vec<u64> = tw.terrains.keys().copied().collect();
    for id in ids {
        let Some(s) = tw.terrains.get_mut(&id) else {
            continue;
        };
        if s.dirty.is_empty() {
            continue;
        }
        let dirty: Vec<usize> = std::mem::take(&mut s.dirty).into_iter().collect();
        if let Err(msg) = build_chunks(world, id, s, &dirty, physics) {
            errors.push(
                Diagnostic::error(codes::TERRAIN, msg)
                    .entity(id)
                    .component("Terrain"),
            );
        }
    }
    let mut report = tiles::Report::default();
    tiles::refresh(world, &mut tw, &dir, this_run, ticking, &mut report, &mut q.tiles);
    errors.extend(report.errors);
    tw.last = Some(world.increment_change_tick());
    tw.started = true;
    world.insert_resource(tw);
    (errors, report.moves)
}

/// Removes what was built for a terrain: meshes and bodies.
fn drop_terrain(world: &mut World, tw: &mut TerrainWorld, id: u64) {
    let Some(s) = tw.terrains.remove(&id) else {
        return;
    };
    if let Some(mut meshes) = world.get_resource_mut::<GameMeshes>() {
        for (c, names) in s.names.iter().enumerate() {
            for n in names {
                meshes.remove(n.strip_prefix("mesh:").unwrap_or_default());
            }
            meshes.remove(&collider_name(id, c));
        }
    }
    if world.contains_resource::<Physics>() {
        for k in s.bodies.values() {
            engine_physics::remove_body(world, *k);
        }
    }
}

fn collider_name(id: u64, chunk: usize) -> String {
    format!("terrain/{id}/{chunk}/c")
}

type BuildError = (&'static str, String);

/// Checks a terrain's fields and builds its grid from the image, the noise, the splat and
/// the edits. Every chunk starts dirty.
fn build(
    t: &Terrain,
    id: u64,
    entity: Entity,
    tr: &Transform,
    off: bool,
    look: u64,
    dir: &std::path::Path,
) -> std::result::Result<State, BuildError> {
    let bad = |m: String| (codes::TERRAIN, m);
    if t.columns == 0 || t.rows == 0 {
        return Err(bad("a terrain needs at least one column and one row".into()));
    }
    let (vx, vz) = (t.columns as usize + 1, t.rows as usize + 1);
    if (vx as u64) * (vz as u64) > MAX_VERTICES {
        return Err(bad(format!(
            "{} x {} cells is more than the 4096 x 4096 a terrain may have (tiles are WLD-9)",
            t.columns, t.rows
        )));
    }
    if !(10..=100_000).contains(&t.cell_mm) {
        return Err(bad(format!("cell_mm is {}; it must be 10 to 100000", t.cell_mm)));
    }
    if !(1..=1000).contains(&t.step_mm) {
        return Err(bad(format!("step_mm is {}; it must be 1 to 1000", t.step_mm)));
    }
    if t.layers.len() > MAX_LAYERS {
        return Err(bad(format!("{} layers; a terrain has at most 4", t.layers.len())));
    }
    if t.noise.octaves > engine_core::noise::MAX_OCTAVES {
        return Err(bad(format!("noise octaves is {}; at most 16", t.noise.octaves)));
    }
    let n = vx * vz;
    let mut heights = if t.heights.is_empty() {
        vec![0u16; n]
    } else {
        let img = engine_assets::load_heights(&t.heights, dir)
            .map_err(|e| (codes::IMAGE, format!("heights: {e}")))?;
        let (w, h) = (img.width as usize, img.height as usize);
        if w == 0 || h == 0 {
            return Err((codes::IMAGE, format!("heights: `{}` is empty", t.heights)));
        }
        let mut out = Vec::with_capacity(n);
        for z in 0..vz {
            let pz = z * h / vz;
            for x in 0..vx {
                let px = x * w / vx;
                let v = img.values[pz * w + px];
                out.push((v * 65535.0).round().clamp(0.0, 65535.0) as u16);
            }
        }
        out
    };
    if t.noise.amplitude_m > 0.0 {
        add_noise(&mut heights, vx, t);
    }
    let weights = if t.splat.is_empty() {
        vec![[255, 0, 0, 0]; n]
    } else {
        let img =
            engine_assets::load_image(&t.splat, dir).map_err(|e| (codes::IMAGE, format!("splat: {e}")))?;
        let (w, h) = (img.width as usize, img.height as usize);
        if w == 0 || h == 0 {
            return Err((codes::IMAGE, format!("splat: `{}` is empty", t.splat)));
        }
        let mut out = Vec::with_capacity(n);
        for z in 0..vz {
            let pz = z * h / vz;
            for x in 0..vx {
                let i = (pz * w + x * w / vx) * 4;
                let p = [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2], img.rgba[i + 3]];
                out.push(grid::normalise(p));
            }
        }
        out
    };
    let mut grid = Grid {
        columns: t.columns as usize,
        rows: t.rows as usize,
        cell_mm: i64::from(t.cell_mm),
        step_mm: i64::from(t.step_mm),
        base_heights: heights.clone(), // the source stays beside the edited copy
        heights,
        base_weights: weights.clone(), // likewise
        weights,
    };
    let mut encoded = BTreeMap::new();
    for text in &t.edits {
        let b = codec::decode(&mut grid, text).map_err(|e| (codes::EDITS, e))?;
        encoded.insert(b, text.clone()); // the module's mirror of the component's strings
    }
    if encoded.len() != t.edits.len() {
        return Err((codes::EDITS, "two edit strings name the same block".into()));
    }
    let chunks = grid.chunks_x() * grid.chunks_z();
    let names = (0..chunks)
        .map(|c| std::array::from_fn(|l| Arc::from(format!("mesh:terrain/{id}/{c}/{l}"))))
        .collect();
    let p = tr.translation;
    let origin_mm = [
        to_mm(f64::from(p.x)),
        to_mm(f64::from(p.y)),
        to_mm(f64::from(p.z)),
    ];
    let origin = origin_mm.map(|v| (v as f64 / 1000.0) as f32);
    Ok(State {
        entity,
        look,
        origin_mm,
        origin,
        versions: vec![0; chunks],
        dirty: (0..chunks).collect(),
        bodies: BTreeMap::new(),
        names,
        shader: shader_of_layers(&t.layers),
        numbers: t.layers.iter().map(|l| l.numbers.clone()).collect(),
        encoded,
        grid,
        off,
    })
}

/// Adds the noise recipe to the heights, row by row on the job pool (each vertex is a pure
/// function of its position, so the thread count never changes the result).
fn add_noise(heights: &mut [u16], vx: usize, t: &Terrain) {
    let nz = t.noise;
    let kind = engine_core::noise::Kind::from_number(f64::from(nz.kind));
    let cell = f64::from(t.cell_mm) / 1000.0;
    let wave = f64::from(nz.wavelength_m).max(cell);
    let amp_steps = f64::from(nz.amplitude_m) * 1000.0 / f64::from(t.step_mm);
    let octaves = f64::from(nz.octaves.max(1));
    engine_jobs::Jobs::shared().for_each_chunk_mut(heights, vx, |z, row| {
        for (x, h) in row.iter_mut().enumerate() {
            let v = engine_core::noise::fbm2(
                kind,
                nz.seed,
                x as f64 * cell / wave,
                z as f64 * cell / wave,
                octaves,
                2.0,
                0.5,
            );
            let add = ((v + 1.0) * 0.5 * amp_steps).round();
            *h = (f64::from(*h) + add).clamp(0.0, 65535.0) as u16;
        }
    });
}

/// The shader material every chunk of a terrain draws with: textures as `tex0` to `tex3`;
/// params tiling (4), roughness (4), colour as 0xRRGGBB integers (4).
pub(crate) fn shader_of_layers(layers: &[TerrainLayer]) -> ShaderMaterial {
    let mut params = vec![1.0f32; 4];
    params.extend([0.9f32; 4]);
    params.extend([16_777_215.0f32; 4]);
    for (k, l) in layers.iter().enumerate() {
        params[k] = l.tiling_m.max(0.01);
        params[4 + k] = l.roughness.clamp(0.0, 1.0);
        let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        params[8 + k] = ((c(l.color.r) << 16) | (c(l.color.g) << 8) | c(l.color.b)) as f32;
    }
    ShaderMaterial {
        shader: SHADER.to_string(),
        params,
        textures: (0..MAX_LAYERS)
            .map(|k| layers.get(k).map(|l| l.texture.clone()).unwrap_or_default())
            .map(|s| {
                if s.is_empty() {
                    "builtin:white".to_string()
                } else {
                    s
                }
            })
            .collect(),
    }
}

/// Rebuilds the meshes, colliders and versions of `chunks` (in order).
fn build_chunks(
    world: &mut World,
    id: u64,
    s: &mut State,
    chunks: &[usize],
    physics: bool,
) -> std::result::Result<(), String> {
    let ncx = s.grid.chunks_x();
    let grid = &s.grid;
    // Meshes are pure functions of the grid: build them on the pool, store them in order.
    let built: Vec<(
        usize,
        [engine_core::mesh::GameMesh; mesh::LEVELS],
        engine_core::mesh::GameMesh,
        u64,
    )> = engine_jobs::Jobs::shared().map_chunks_heavy(chunks.len(), 1, |r| {
        let c = chunks[r.start];
        let (cx, cz) = (c % ncx, c / ncx);
        let levels = std::array::from_fn(|l| mesh::chunk_mesh(grid, cx, cz, l));
        (
            c,
            levels,
            mesh::collider_grid(grid, cx, cz),
            grid.chunk_version(cx, cz),
        )
    });
    let done: Vec<usize> = built.iter().map(|b| b.0).collect();
    {
        let mut meshes = world.get_resource_or_insert_with(GameMeshes::default);
        for (c, levels, collider, version) in built {
            for (l, m) in levels.into_iter().enumerate() {
                let name = s.names[c][l].strip_prefix("mesh:").unwrap_or_default();
                meshes.set(name, m).map_err(|e| format!("chunk {c}: {e}"))?;
            }
            meshes.set_shared(&collider_name(id, c), Arc::new(collider));
            s.versions[c] = version;
        }
    }
    if !physics {
        return Ok(());
    }
    for c in &done {
        if let Some(k) = s.bodies.remove(c) {
            engine_physics::remove_body(world, k);
        }
        if s.off || id >= 1 << 38 {
            continue;
        }
        let (cx, cz) = (c % ncx, c / ncx);
        let (corner, w, d) = mesh::chunk_span(&s.grid, cx, cz);
        let cell = s.grid.cell_mm as f32 / 1000.0;
        let key = KEY_BIT | (id << 24) | *c as u64;
        let body = GameBody {
            kind: BodyKind::Fixed,
            shape: ColliderShape::HeightField {
                heights: format!("mesh:{}", collider_name(id, *c)),
                size: Vec3::new(w as f32 * cell, 1.0, d as f32 * cell),
            },
            position: [
                s.origin[0] + corner[0] + w as f32 * cell * 0.5,
                s.origin[1],
                s.origin[2] + corner[1] + d as f32 * cell * 0.5,
            ],
            ..GameBody::default()
        };
        engine_physics::add_body(world, key, &body)?;
        s.bodies.insert(*c, key);
    }
    Ok(())
}

/// The ground that vertices `[x0, z0, x1, z1]` (inclusive) shape: a vertex bends every cell it
/// is a corner of, so the rectangle reaches one cell past them on each side (decision 0983).
fn vertices_rect(origin_mm: &[i64; 3], cell: i64, [x0, z0, x1, z1]: [usize; 4]) -> GroundRect {
    GroundRect {
        x_mm: origin_mm[0] + (x0 as i64 - 1) * cell,
        z_mm: origin_mm[2] + (z0 as i64 - 1) * cell,
        width_mm: (x1 as i64 - x0 as i64 + 2) * cell,
        depth_mm: (z1 as i64 - z0 as i64 + 2) * cell,
    }
}

/// FNV-1a over every field but the edits, plus the position and whether it is off.
fn look_hash(t: &Terrain, tr: &Transform, off: bool) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: &[u8]| {
        for x in b {
            h ^= u64::from(*x);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    eat(t.heights.as_bytes());
    eat(t.splat.as_bytes());
    let n = t.noise;
    for v in [
        n.kind,
        n.seed,
        n.octaves,
        n.wavelength_m.to_bits(),
        n.amplitude_m.to_bits(),
    ] {
        eat(&v.to_le_bytes());
    }
    for v in [t.columns, t.rows, t.cell_mm, t.step_mm, u32::from(off)] {
        eat(&v.to_le_bytes());
    }
    for l in &t.layers {
        eat(l.texture.as_bytes());
        for f in [
            l.color.r,
            l.color.g,
            l.color.b,
            l.color.a,
            l.roughness,
            l.tiling_m,
        ] {
            eat(&f.to_bits().to_le_bytes());
        }
        for v in &l.numbers {
            eat(&v.to_le_bytes());
        }
    }
    let p = tr.translation;
    for f in [p.x, p.y, p.z] {
        eat(&f.to_bits().to_le_bytes());
    }
    h | 1
}

/// Chunks whose meshes a vertex rectangle reaches (normals read up to 8 vertices away).
pub(crate) fn chunks_near(g: &Grid, t: &grid::Touched) -> Vec<usize> {
    let reach = 1 << (mesh::LEVELS - 1);
    let last_x = g.chunks_x() - 1;
    let last_z = g.chunks_z() - 1;
    let cx0 = (t.x0.saturating_sub(reach + 1) / CHUNK).min(last_x);
    let cx1 = ((t.x1 + reach) / CHUNK).min(last_x);
    let cz0 = (t.z0.saturating_sub(reach + 1) / CHUNK).min(last_z);
    let cz1 = ((t.z1 + reach) / CHUNK).min(last_z);
    let mut out = Vec::new();
    for cz in cz0..=cz1 {
        for cx in cx0..=cx1 {
            out.push(cz * g.chunks_x() + cx);
        }
    }
    out
}

/// Applies one stroke to the terrain on entity `entity`: heights or weights change now, the
/// component's edit strings are rewritten for the blocks touched, and the touched chunks'
/// meshes and colliders follow at the next refresh (before the next physics step). Returns
/// the vertices changed.
pub fn edit(world: &mut World, entity: Entity, e: &GroundEdit) -> std::result::Result<usize, String> {
    let id = world
        .get::<SceneId>(entity)
        .map(|s| s.0)
        .ok_or("the entity has no scene id")?;
    if world.get::<Terrain>(entity).is_none() {
        return Err("the entity has no Terrain".into());
    }
    let built = world
        .get_resource::<TerrainWorld>()
        .is_some_and(|tw| tw.terrains.contains_key(&id));
    if !built {
        let errors = refresh(world);
        if let Some(d) = errors.into_iter().find(|d| d.entity == Some(id)) {
            return Err(d.message);
        }
    }
    let Some(mut tw) = world.remove_resource::<TerrainWorld>() else {
        return Err("the terrain module is not running".into());
    };
    let r = edit_in(world, &mut tw, id, e);
    world.insert_resource(tw);
    r
}

fn edit_in(
    world: &mut World,
    tw: &mut TerrainWorld,
    id: u64,
    e: &GroundEdit,
) -> std::result::Result<usize, String> {
    let Some(s) = tw.terrains.get_mut(&id) else {
        return Err(format!("terrain {id} could not be built"));
    };
    if !(e.x.is_finite() && e.z.is_finite() && e.radius.is_finite()) {
        return Err("the position and radius must be finite numbers".into());
    }
    let cx = to_mm(e.x) - s.origin_mm[0];
    let cz = to_mm(e.z) - s.origin_mm[2];
    let radius = to_mm(e.radius);
    let (changed, touched) = s.grid.edit(e, cx, cz, radius)?;
    let Some(t) = touched else {
        return Ok(0);
    };
    if changed == 0 {
        return Ok(0);
    }
    for c in chunks_near(&s.grid, &t) {
        s.dirty.insert(c);
    }
    let cell = s.grid.cell_mm;
    tw.changed
        .push(vertices_rect(&s.origin_mm, cell, [t.x0, t.z0, t.x1, t.z1]));
    let Some(mut comp) = world.get_mut::<Terrain>(s.entity) else {
        return Err("the terrain's entity is gone".into());
    };
    let blocks = codec::blocks_of(&s.grid, t.x0, t.z0, t.x1, t.z1);
    codec::sync(&s.grid, &blocks, &mut comp.edits, &mut s.encoded);
    Ok(changed)
}

/// The terrain (scene id, state) that covers world point `(x_mm, z_mm)`: the first by id.
fn covering(tw: &TerrainWorld, x_mm: i64, z_mm: i64) -> Option<(u64, &State)> {
    tw.terrains.iter().map(|(id, s)| (*id, s)).find(|(_, s)| {
        let (px, pz) = (x_mm - s.origin_mm[0], z_mm - s.origin_mm[2]);
        !s.off
            && px >= 0
            && pz >= 0
            && px <= s.grid.columns as i64 * s.grid.cell_mm
            && pz <= s.grid.rows as i64 * s.grid.cell_mm
    })
}

/// What ground stores need of one ground entity (WLD-16): a plain terrain is one tile.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GroundShape {
    /// World millimetres of the corner.
    pub origin_mm: [i64; 3],
    /// The terrain's cell side.
    pub cell_mm: i64,
    /// A tile's side along X and Z.
    pub tile_mm: [i64; 2],
    /// Tiles along X and Z.
    pub tiles: [u32; 2],
    /// On a round world: tiles along a face's side (faces sit side by side along X).
    pub face_tiles: Option<u32>,
    pub off: bool,
}

/// The prepared recipe of a tiled ground's `WorldRecipe` (WLD-18), or `None` without one.
/// Writes the file's hash into the component, and logs `world_recipe_changed` when the
/// component held another: the world is now made from a different file than the one it was
/// saved with.
pub(crate) fn recipe_of(
    world: &mut World,
    tw: &mut TerrainWorld,
    e: Entity,
    id: u64,
    dir: &std::path::Path,
) -> std::result::Result<Option<Arc<recipe::Prepared>>, String> {
    let Some(wr) = world.get::<recipe::WorldRecipe>(e) else {
        return Ok(None);
    };
    let file = std::path::Path::new(&wr.file);
    let path = if file.is_absolute() {
        file.to_path_buf()
    } else {
        dir.join(file)
    };
    let old = wr.hash.clone(); // compared after the world is borrowed mutably below
    let bytes = engine_host::files::read(&path).map_err(|e| format!("world recipe {}: {e}", wr.file))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("world recipe {}: not UTF-8 text", wr.file))?;
    let prepared = tw
        .recipes
        .get(&text, &engine_jobs::Jobs::shared())
        .map_err(|m| format!("world recipe {}: {m}", wr.file))?;
    let now = recipe::hash_text(prepared.hash);
    if old != now {
        if !old.is_empty() {
            let tick = world
                .get_resource::<engine_core::builtin::SimClock>()
                .map_or(0, |c| c.tick);
            if let Some(mut log) = world.get_resource_mut::<EventLog>() {
                log.push(
                    tick,
                    "world_recipe_changed",
                    Some(id),
                    None,
                    serde_json::json!({ "was": old, "now": now }),
                );
            }
        }
        if let Some(mut wr) = world.get_mut::<recipe::WorldRecipe>(e) {
            wr.hash = now;
        }
    }
    Ok(Some(prepared))
}

/// The shape of the ground with scene id `id`, plain or tiled, once it is built.
pub(crate) fn ground_shape(tw: &TerrainWorld, id: u64) -> Option<GroundShape> {
    let Some(s) = tw.terrains.get(&id) else {
        return tiles::shape(tw, id);
    };
    let c = s.grid.cell_mm;
    Some(GroundShape {
        origin_mm: s.origin_mm,
        cell_mm: c,
        tile_mm: [s.grid.columns as i64 * c, s.grid.rows as i64 * c],
        tiles: [1, 1],
        face_tiles: None,
        off: s.off,
    })
}

/// The grid of tile `k` of the ground `id` while it is loaded (a plain terrain: tile 0, 0).
pub(crate) fn ground_grid(tw: &TerrainWorld, id: u64, k: (u32, u32)) -> Option<&Grid> {
    match tw.terrains.get(&id) {
        Some(s) => (k == (0, 0)).then_some(&s.grid),
        None => tiles::grid_of(tw, id, k),
    }
}

/// Appends the loaded tiles of the ground `id` in key order.
pub(crate) fn ground_loaded(tw: &TerrainWorld, id: u64, out: &mut Vec<(u32, u32)>) {
    if tw.terrains.contains_key(&id) {
        out.push((0, 0));
    } else {
        tiles::loaded_of(tw, id, out);
    }
}

/// Why the ground seam refuses a read, as a stable code: [`codes::CROSSES_FACE`] for a
/// rectangle that spans two faces of a round world. `None` when it answers.
pub fn read_refused(world: &World, read: &GroundRead) -> Option<&'static str> {
    let tw = world.get_resource::<TerrainWorld>()?;
    tiles::crosses_face(tw, read).then_some(codes::CROSSES_FACE)
}

fn seam_heights(world: &World, read: &GroundRead, out: &mut [i64]) -> usize {
    heights_for(world, read, read.cell_mm.max(1), out)
}

/// [`GroundAccess::coarse_heights`]: tiled ground answers every sample as it answers cells
/// `reader_mm` wide. A reader whose cells are as coarse as a tile's coarse step or more gets
/// coarse heights blended between their points, loaded or not, however finely it samples;
/// other readers what [`seam_heights`] gives (far views, navigation and fine fluid tiles keep
/// reading the loaded tiles' own heights).
fn seam_coarse_heights(world: &World, read: &GroundRead, reader_mm: i64, out: &mut [i64]) -> usize {
    heights_for(world, read, reader_mm.max(read.cell_mm).max(1), out)
}

/// Heights of `read` with tiled ground answered from its coarse heights for cells `coarse_mm`
/// wide (WLD-19) where those are coarse enough.
fn heights_for(world: &World, read: &GroundRead, coarse_mm: i64, out: &mut [i64]) -> usize {
    let n = read.len().min(out.len());
    out[..n].fill(NO_GROUND);
    let Some(tw) = world.get_resource::<TerrainWorld>() else {
        return 0;
    };
    if tiles::crosses_face(tw, read) {
        return 0;
    }
    let mut on = 0;
    let c = read.cell_mm.max(1);
    // Tiles the read finds unread are read together first, and points in a row reuse their
    // tile's samples (decision 0898).
    tiles::warm_coarse(world, tw, read, coarse_mm);
    let mut last: tiles::LastCoarse = None;
    for j in 0..read.rows {
        for i in 0..read.columns {
            let k = j * read.columns + i;
            if k >= n {
                return on;
            }
            let x = read.x_mm + i as i64 * c + c / 2;
            let z = read.z_mm + j as i64 * c + c / 2;
            let h = match covering(tw, x, z) {
                Some((_, s)) => s
                    .grid
                    .mm_at(x - s.origin_mm[0], z - s.origin_mm[2])
                    .map(|h| h + s.origin_mm[1]),
                // Cells as coarse as a tile's coarse step or more are answered from its coarse
                // heights, loaded or not, so streaming never changes them (WLD-19, decision
                // 0652); finer cells from loaded tiles only.
                None => tiles::coarse_mm_at(world, tw, x, z, coarse_mm, &mut last)
                    .or_else(|| tiles::mm_at(tw, x, z)),
            };
            if let Some(h) = h {
                out[k] = h;
                on += 1;
            }
        }
    }
    on
}

fn seam_face_mm(world: &World) -> Option<i64> {
    tiles::round_face_mm(world.get_resource::<TerrainWorld>()?)
}

fn seam_weights(world: &World, read: &GroundRead, out: &mut [[u8; 4]]) -> usize {
    let n = read.len().min(out.len());
    out[..n].fill([0; 4]);
    let Some(tw) = world.get_resource::<TerrainWorld>() else {
        return 0;
    };
    if tiles::crosses_face(tw, read) {
        return 0;
    }
    let mut on = 0;
    let c = read.cell_mm.max(1);
    for j in 0..read.rows {
        for i in 0..read.columns {
            let k = j * read.columns + i;
            if k >= n {
                return on;
            }
            let x = read.x_mm + i as i64 * c + c / 2;
            let z = read.z_mm + j as i64 * c + c / 2;
            let w = match covering(tw, x, z) {
                Some((_, s)) => s.grid.weights_at(x - s.origin_mm[0], z - s.origin_mm[2]),
                None => tiles::weights_at_mm(tw, x, z),
            };
            if let Some(w) = w {
                out[k] = w;
                on += 1;
            }
        }
    }
    on
}

fn seam_version(world: &World, x_mm: i64, z_mm: i64) -> u64 {
    let Some(tw) = world.get_resource::<TerrainWorld>() else {
        return 0;
    };
    let Some((_, s)) = covering(tw, x_mm, z_mm) else {
        return tiles::version_at(tw, x_mm, z_mm).unwrap_or(0);
    };
    let c = s.grid.cell_mm * CHUNK as i64;
    let cx = (((x_mm - s.origin_mm[0]) / c) as usize).min(s.grid.chunks_x() - 1);
    let cz = (((z_mm - s.origin_mm[2]) / c) as usize).min(s.grid.chunks_z() - 1);
    s.versions.get(cz * s.grid.chunks_x() + cx).copied().unwrap_or(0)
}

fn seam_changes_since(world: &World, from: Option<u64>, out: &mut Vec<GroundRect>) -> u64 {
    world
        .get_resource::<TerrainWorld>()
        .map_or(0, |tw| tw.changed.since(from, out))
}

fn seam_changed(world: &World, out: &mut Vec<GroundRect>) {
    if let Some(tw) = world.get_resource::<TerrainWorld>() {
        tw.changed.this_tick(out);
    }
}

fn seam_numbers(world: &World, x_mm: i64, z_mm: i64, layer: usize, out: &mut Vec<i64>) {
    let Some(tw) = world.get_resource::<TerrainWorld>() else {
        return;
    };
    let n = match covering(tw, x_mm, z_mm) {
        Some((_, s)) => s.numbers.get(layer).map(Vec::as_slice),
        None => tiles::numbers_at(tw, x_mm, z_mm, layer),
    };
    if let Some(n) = n {
        out.extend_from_slice(n);
    }
}

fn seam_height_at(world: &World, x: f64, z: f64) -> Option<(f64, [f64; 3])> {
    let tw = world.get_resource::<TerrainWorld>()?;
    let Some((_, s)) = covering(tw, to_mm(x), to_mm(z)) else {
        return tiles::height_normal(tw, x, z);
    };
    let o = s.origin_mm.map(|v| v as f64 / 1000.0);
    let (h, n) = s.grid.at(x - o[0], z - o[2])?;
    Some((h + o[1], n))
}

fn seam_edit(world: &mut World, e: &GroundEdit) -> std::result::Result<usize, String> {
    let (entity, tiled) = {
        let tw = world.get_resource::<TerrainWorld>().ok_or("no terrain")?;
        match covering(tw, to_mm(e.x), to_mm(e.z)) {
            Some((_, s)) => (s.entity, false),
            None => (
                tiles::covering(tw, to_mm(e.x), to_mm(e.z)).ok_or("no terrain under that point")?,
                true,
            ),
        }
    };
    if tiled {
        tiles::edit(world, entity, e)
    } else {
        edit(world, entity, e)
    }
}

/// Height (metres) and unit normal of the terrain on `entity` at world point `(x, z)`;
/// `None` outside it or before it was built.
pub fn height_at(world: &World, entity: Entity, x: f64, z: f64) -> Option<(f64, [f64; 3])> {
    let id = world.get::<SceneId>(entity)?.0;
    let s = world.get_resource::<TerrainWorld>()?.terrains.get(&id)?;
    let o = s.origin_mm.map(|v| v as f64 / 1000.0);
    let (h, n) = s.grid.at(x - o[0], z - o[2])?;
    Some((h + o[1], n))
}

/// Layer weights (summing to 255) at the vertex nearest world point `(x, z)`.
pub fn weights_at(world: &World, entity: Entity, x: f64, z: f64) -> Option<[u8; 4]> {
    let id = world.get::<SceneId>(entity)?.0;
    let s = world.get_resource::<TerrainWorld>()?.terrains.get(&id)?;
    s.grid
        .weights_at(to_mm(x) - s.origin_mm[0], to_mm(z) - s.origin_mm[2])
}

/// What was built for the terrain with scene id `id`.
pub fn info(world: &World, id: u64) -> Option<TerrainInfo> {
    let s = world.get_resource::<TerrainWorld>()?.terrains.get(&id)?;
    let lo = s.grid.heights.iter().min().copied().unwrap_or(0);
    let hi = s.grid.heights.iter().max().copied().unwrap_or(0);
    let m = |h: u16| (i64::from(h) * s.grid.step_mm + s.origin_mm[1]) as f64 / 1000.0;
    Some(TerrainInfo {
        columns: s.grid.columns,
        rows: s.grid.rows,
        chunks: s.versions.len(),
        edited_blocks: s.encoded.len(),
        bodies: s.bodies.len(),
        low_m: m(lo),
        high_m: m(hi),
    })
}

/// Chunk side in metres beyond which a chunk drops one detail level: level `l` is drawn
/// from `2^(l+1)` chunk sides away.
pub(crate) fn level_for(dist: f32, side: f32) -> usize {
    let mut l = 0;
    let mut edge = side * 2.0;
    while l + 1 < mesh::LEVELS && dist > edge {
        l += 1;
        edge *= 2.0;
    }
    l
}

/// The bulk draw hook: one copy per chunk at the detail level its distance from the eye
/// asks for. Copies an `Arc` name and the terrain's shader material per chunk; the renderer
/// culls chunks outside the views.
fn draw(world: &World, ctx: &BulkDrawContext, out: &mut Vec<BulkDraw>) {
    let Some(tw) = world.get_resource::<TerrainWorld>() else {
        return;
    };
    tiles::draw(world, tw, ctx, out);
    for s in tw.terrains.values() {
        if s.off || world.get::<Hidden>(s.entity).is_some() {
            continue;
        }
        let ncx = s.grid.chunks_x();
        let side = (s.grid.cell_mm as f32 / 1000.0) * CHUNK as f32;
        for (c, names) in s.names.iter().enumerate() {
            let (corner, w, d) = mesh::chunk_span(&s.grid, c % ncx, c / ncx);
            let at = [s.origin[0] + corner[0], s.origin[1], s.origin[2] + corner[1]];
            let level = match ctx.eye {
                Some(eye) => {
                    let cell = s.grid.cell_mm as f32 / 1000.0;
                    let mid = [at[0] + w as f32 * cell * 0.5, at[2] + d as f32 * cell * 0.5];
                    let (dx, dz) = (eye[0] - mid[0], eye[2] - mid[1]);
                    level_for((dx * dx + dz * dz).sqrt(), side)
                }
                None => 0,
            };
            out.push(BulkDraw {
                asset: names[level].to_string(),
                material: None,
                transforms: vec![[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, at[0], at[1], at[2]]],
                shader: Some(s.shader.clone()), // the frame owns its draws
                palettes: Vec::new(),
                values: Vec::new(),
                no_shadows: false,
            });
        }
    }
}

/// The layer shader: weights from the vertex colour, each layer's texture tiled by world
/// position and multiplied by its colour, roughness blended the same way.
pub const SHADER_SOURCE: &str = r#"
fn terrain_tint(v: f32) -> vec3<f32> {
    let u = u32(v);
    return vec3<f32>(f32((u >> 16u) & 255u), f32((u >> 8u) & 255u), f32(u & 255u)) / 255.0;
}

fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    let sum = max(i.color.x + i.color.y + i.color.z + i.color.w, 0.0001);
    let w = i.color / sum;
    let p = i.world_pos.xz;
    let t = max(game.params[0], vec4<f32>(0.01));
    let c0 = textureSample(tex0, game_samp, p / t.x).rgb * terrain_tint(game.params[2].x);
    let c1 = textureSample(tex1, game_samp, p / t.y).rgb * terrain_tint(game.params[2].y);
    let c2 = textureSample(tex2, game_samp, p / t.z).rgb * terrain_tint(game.params[2].z);
    let c3 = textureSample(tex3, game_samp, p / t.w).rgb * terrain_tint(game.params[2].w);
    let col = c0 * w.x + c1 * w.y + c2 * w.z + c3 * w.w;
    (*s).base_color = vec4<f32>(col, 1.0);
    (*s).roughness = dot(w, game.params[1]);
    (*s).metallic = 0.0;
}
"#;
