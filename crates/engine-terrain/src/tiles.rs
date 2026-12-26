//! Terrain in tiles (package WLD-9, decisions 0375 and 0376): a world of ground far larger
//! than one image, loaded tile by tile with the cells of the world cells module (WLD-11),
//! edited while the game runs, saved tile by tile.
//!
//! - [`TerrainTiles`] on an entity is the whole tiled ground: the tile grid, a folder of
//!   tile files (or none), a noise recipe for tiles without a file, the layers, and two
//!   lists the module writes: the tiles loaded now and the edits of every edited tile.
//! - A tile is `tile_cells` cells square, a whole number of chunks, and its side is a whole
//!   multiple of 8 m, so the coarse grids of other modules (fluids) line up with it. Each
//!   tile is a [`Grid`] of its own; neighbours share their border vertices, and every edit
//!   writes a shared vertex into both tiles, so tiles always meet.
//! - Which tiles are loaded: with `follow_cells`, every tile that a live or arriving world
//!   cell overlaps (`CellAccess::loaded`), worked out in the fixed step, so every machine
//!   loads the same tiles in the same tick. Without it, all tiles (a small world).
//! - Edits go through the same integer strokes as one terrain ([`Grid::edit`]) on a window
//!   copied out of the tiles it covers. A stroke that reaches a tile that is not loaded is
//!   refused with [`codes::TILE_UNLOADED`] and changes nothing.
//! - State: `TerrainTiles.edited` holds the edit strings of every edited tile (loaded or
//!   not), so the state hash covers edited tiles only, and `loaded` the loaded set. A save
//!   writes each edited tile as its own part ([`PARTS`]), so a save after one dig writes one
//!   tile.
//! - Drawing and collision as one terrain: chunk meshes at four detail levels with skirts,
//!   one height field body per chunk. Colliders follow an edit in the same tick; draw meshes
//!   are built at most [`MESH_CAP`] chunks a tick, the rest wait in a queue (a waiting chunk
//!   keeps its old meshes).
//!
//! Ownership in C terms: the component owns the scene data (heap strings). The module's
//! `TerrainWorld` owns one [`TileSet`] per tiled entity, which owns a map of loaded tiles;
//! each tile owns its grid (four flat arrays) and the edit strings it last wrote. Meshes go
//! into `GameMeshes` as shared `Arc`s the renderer and physics read; the tile keeps only
//! their names. Readers borrow the set through the ground seam's plain function pointers.

use crate::grid::{CHUNK, Grid};
use crate::{KEY_BIT, MAX_LAYERS, TerrainLayer, TerrainNoise, TerrainWorld, codec, codes, mesh};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::Diagnostic;
use engine_core::ground::{GroundEdit, GroundRect, to_mm};
use engine_core::mesh::{GameMesh, GameMeshes};
use engine_core::module::EventLog;
use engine_core::parts::{Part, PartFns, PartMigrate};
use engine_core::scene::{Scene, SceneId};
use engine_core::shader::ShaderMaterial;
use engine_core::spatial::{BulkDraw, BulkDrawContext, Hidden, Vec3};
use engine_physics::components::{BodyKind, ColliderShape};
use engine_physics::{GameBody, Physics};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The tile file format's version (the two bytes after [`MAGIC`]).
pub const TILE_FORMAT: u16 = 1;
/// First bytes of every tile file.
pub const MAGIC: &[u8; 6] = b"SYTILE";
/// Most tiles a world may load at once without `follow_cells`.
pub const MAX_ALL_TILES: u64 = 64;
/// Most tiles loaded at once: 64 cells' worth of a large anchor. Bounds memory whatever the
/// cells ask for.
pub const MAX_LOADED: usize = 1024;
/// Tiles one tiled terrain loads per tick while following cells; the rest load in the next
/// ticks (cells arrive `lead` ticks before they go live, so the ground is there in time).
/// Keeps an anchor crossing a border from loading a whole row of tiles in one tick.
pub const LOAD_CAP: usize = 2;
/// Chunk meshes (all four levels of one chunk) built per tick across all tiled terrains.
pub const MESH_CAP: usize = 32;
/// Most cells along one tile side.
pub const MAX_TILE_CELLS: u32 = 1024;
/// Every tile side is a whole multiple of this many millimetres (8 m: the coarse fluid cell).
pub const SIDE_UNIT_MM: i64 = 8000;

/// Ground answered over tiles that are not loaded (package WLD-19, decision 0652): this many
/// samples along a tile side, at the centres of cells of `tile_cells / COARSE` cells (always
/// an even count, so every centre is a vertex of the full tile and its sample is exact).
pub const COARSE: usize = 16;
/// Most tiles whose coarse heights one tiled ground keeps: 4,096 x 256 samples x 8 bytes,
/// 8 MiB. Past it the oldest are dropped and made again when read (they are a pure function
/// of the component, so nothing read changes).
pub const MAX_COARSE: usize = 4096;

/// Ground in tiles on one entity. Tile (0, 0) has its corner at the entity's position;
/// tile columns run along +X and rows along +Z. Only the position of the `Transform` is
/// used, as for [`crate::Terrain`].
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct TerrainTiles {
    /// Folder of tile files `<x>_<z>.tile`, relative to the scene (or absolute). A tile
    /// without a file is made from `noise` (flat at 0 with no noise). Empty: no files.
    pub folder: String,
    /// Tiles along X and Z: the size of the world.
    pub tiles_x: u32,
    pub tiles_z: u32,
    /// Cells along one tile side: a multiple of 64 (one chunk), at most 1024.
    pub tile_cells: u32,
    /// Cell side in millimetres (10 to 100000). `tile_cells * cell_mm` is a multiple of
    /// 8000 (8 m).
    pub cell_mm: u32,
    /// One height step in millimetres (1 to 1000).
    pub step_mm: u32,
    /// Noise for tiles without a file, at world positions, so tiles meet.
    pub noise: TerrainNoise,
    /// Up to four layers, as for [`crate::Terrain`].
    pub layers: Vec<TerrainLayer>,
    /// True: tiles load with the world cells of WLD-11 (needs the `WorldCells` resource).
    /// False: every tile is loaded (at most 64).
    pub follow_cells: bool,
    /// The tiles loaded now, in (x, z) order. Written by the module.
    pub loaded: Vec<TileKey>,
    /// Edits of every edited tile, in (x, z) order. Written by the module; leave it empty
    /// and edit with `terrain_edit`.
    pub edited: Vec<TileEdits>,
}

/// A tile's column and row.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct TileKey {
    pub x: u32,
    pub z: u32,
}

/// The edits of one tile: one string per edited block, as `Terrain.edits` holds them.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct TileEdits {
    pub x: u32,
    pub z: u32,
    pub blocks: Vec<String>,
}

/// What the module built for one tiled entity. Not simulation state: rebuilt from the
/// component at load and after a restore.
pub(crate) struct TileSet {
    pub(crate) entity: Entity,
    look: u64,
    origin_mm: [i64; 3],
    origin: [f32; 3],
    spec: Spec,
    tiles: BTreeMap<(u32, u32), Tile>,
    /// Tiles that could not be read: not tried again until the component changes.
    failed: BTreeSet<(u32, u32)>,
    shader: ShaderMaterial,
    numbers: Vec<Vec<i64>>,
    off: bool,
    /// Chunk meshes waiting to be built: (tile x, tile z, chunk).
    queue: BTreeSet<(u32, u32, usize)>,
    /// The cells the loaded set was last worked out from, and their side.
    seen: Vec<(i32, i32)>,
    seen_cell_m: f32,
    /// A missing `WorldCells` was reported.
    warned: bool,
    /// Wanted tiles were left for the next tick by [`LOAD_CAP`].
    behind: bool,
    /// Coarse heights of tiles that are not loaded, made when first read (WLD-19). Behind a
    /// mutex because the seam reads through `&World`; what it holds never changes an answer.
    coarse: Mutex<CoarseCache>,
}

/// Coarse heights per tile key, oldest first in `order`. Owned by its [`TileSet`].
#[derive(Default)]
pub(crate) struct CoarseCache {
    map: BTreeMap<(u32, u32), Arc<[i64]>>,
    order: VecDeque<(u32, u32)>,
}

/// The fields of the component that shape the grids, checked.
pub(crate) struct Spec {
    tiles_x: u32,
    tiles_z: u32,
    tile_cells: usize,
    cell_mm: i64,
    step_mm: i64,
    noise: TerrainNoise,
    /// Resolved folder, or `None`.
    folder: Option<PathBuf>,
    follow: bool,
    /// On the entity that has `RoundWorld`: the sphere (decision 0606).
    round: Option<crate::round::Round>,
    /// A `WorldRecipe` beside the tiles (WLD-18): tiles without a file are made from it.
    recipe: Option<Arc<crate::recipe::Prepared>>,
}

impl Spec {
    fn tile_mm(&self) -> i64 {
        self.tile_cells as i64 * self.cell_mm
    }

    fn chunks(&self) -> usize {
        self.tile_cells / CHUNK
    }

    fn per_tile(&self) -> usize {
        self.chunks() * self.chunks()
    }
}

struct Tile {
    grid: Grid,
    /// The edit strings last written for this tile, by block.
    encoded: BTreeMap<usize, String>,
    /// Content hash per chunk (the ground seam's versions).
    versions: Vec<u64>,
    /// Edits applied since the tile loaded: the tile's version.
    edits: u64,
    /// Chunks whose collider and version must be rebuilt at the next refresh.
    dirty: BTreeSet<usize>,
    bodies: BTreeMap<usize, u64>,
    /// Mesh names per chunk and level, made once per load.
    names: Vec<[Arc<str>; mesh::LEVELS]>,
    /// Whether a chunk's draw meshes exist.
    drawn: Vec<bool>,
}

/// Counts for operations and tests.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct TilesInfo {
    pub tiles_x: u32,
    pub tiles_z: u32,
    pub tile_m: f64,
    pub loaded: usize,
    pub edited_tiles: usize,
    pub bodies: usize,
    /// Chunk meshes waiting to be built.
    pub waiting_meshes: usize,
    /// Lowest and highest ground of the loaded tiles in metres (world); 0 with none loaded.
    pub low_m: f64,
    pub high_m: f64,
    /// On a round world: tiles loaded per face (decision 0606).
    pub loaded_per_face: Option<[usize; 6]>,
    /// Tiles whose coarse heights are kept for reads over unloaded ground (WLD-19), and the
    /// most kept ([`MAX_COARSE`]).
    pub coarse_tiles: usize,
    pub coarse_max: usize,
    /// Loaded tiles in (x, z) order, at most 64: column, row, edits since load, content hash.
    pub tiles: Vec<TileInfo>,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct TileInfo {
    pub x: u32,
    pub z: u32,
    pub version: u64,
    pub hash: String,
}

/// FNV-1a over every field but `loaded` and `edited`, plus position and whether it is off.
fn look_hash(t: &TerrainTiles, p: [f32; 3], off: bool) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: &[u8]| {
        for x in b {
            h ^= u64::from(*x);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    eat(t.folder.as_bytes());
    let n = t.noise;
    for v in [
        t.tiles_x,
        t.tiles_z,
        t.tile_cells,
        t.cell_mm,
        t.step_mm,
        u32::from(t.follow_cells),
        u32::from(off),
        n.kind,
        n.seed,
        n.octaves,
        n.wavelength_m.to_bits(),
        n.amplitude_m.to_bits(),
    ] {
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
    for f in p {
        eat(&f.to_bits().to_le_bytes());
    }
    h | 1
}

pub(crate) fn check(
    t: &TerrainTiles,
    id: u64,
    dir: &Path,
    rw: Option<&engine_core::round::RoundWorld>,
    p: [f32; 3],
    recipe: Option<Arc<crate::recipe::Prepared>>,
) -> Result<Spec, String> {
    if t.tiles_x == 0 || t.tiles_z == 0 || t.tiles_x > 65_536 || t.tiles_z > 65_536 {
        return Err(format!(
            "tiles_x and tiles_z are {} and {}; each must be 1 to 65536",
            t.tiles_x, t.tiles_z
        ));
    }
    if t.tile_cells == 0 || !(t.tile_cells as usize).is_multiple_of(CHUNK) || t.tile_cells > MAX_TILE_CELLS {
        return Err(format!(
            "tile_cells is {}; it must be a multiple of 64, at most {MAX_TILE_CELLS}",
            t.tile_cells
        ));
    }
    if !(10..=100_000).contains(&t.cell_mm) {
        return Err(format!("cell_mm is {}; it must be 10 to 100000", t.cell_mm));
    }
    let side = i64::from(t.tile_cells) * i64::from(t.cell_mm);
    if side % SIDE_UNIT_MM != 0 {
        return Err(format!(
            "a tile side of {} mm is not a whole multiple of 8 m; change tile_cells or cell_mm",
            side
        ));
    }
    if !(1..=1000).contains(&t.step_mm) {
        return Err(format!("step_mm is {}; it must be 1 to 1000", t.step_mm));
    }
    if t.layers.len() > MAX_LAYERS {
        return Err(format!("{} layers; a terrain has at most 4", t.layers.len()));
    }
    if t.noise.octaves > engine_core::noise::MAX_OCTAVES {
        return Err(format!("noise octaves is {}; at most 16", t.noise.octaves));
    }
    let chunks = u64::from(t.tile_cells) / CHUNK as u64;
    let all = u64::from(t.tiles_x) * u64::from(t.tiles_z);
    // Body keys hold the chunk's number across the world in 24 bits (see `KEY_BIT`).
    if all * chunks * chunks >= 1 << 24 || id >= 1 << 38 {
        return Err(format!(
            "{all} tiles of {} chunks is more than the 16,777,216 chunks a tiled terrain may have",
            chunks * chunks
        ));
    }
    let round = match rw {
        Some(rw) => Some(crate::round::check(t, rw, p)?),
        None => None,
    };
    if let Some(r) = &recipe {
        check_recipe(t, r, rw)?;
    }
    if !t.follow_cells && all > MAX_ALL_TILES {
        return Err(format!(
            "{all} tiles all loaded at once; at most {MAX_ALL_TILES} without follow_cells"
        ));
    }
    let folder = if t.folder.is_empty() {
        None
    } else {
        let p = Path::new(&t.folder);
        Some(if p.is_absolute() {
            p.to_path_buf()
        } else {
            dir.join(p)
        })
    };
    Ok(Spec {
        tiles_x: t.tiles_x,
        tiles_z: t.tiles_z,
        tile_cells: t.tile_cells as usize,
        cell_mm: i64::from(t.cell_mm),
        step_mm: i64::from(t.step_mm),
        noise: t.noise,
        folder,
        follow: t.follow_cells,
        round,
        recipe,
    })
}

/// A recipe's world must be the tiles' world: flat and the same size, or round and the same
/// radius.
fn check_recipe(
    t: &TerrainTiles,
    r: &crate::recipe::Prepared,
    rw: Option<&engine_core::round::RoundWorld>,
) -> Result<(), String> {
    let w = &r.recipe.world;
    match (w.size_m, w.radius_m, rw) {
        (Some(s), None, None) => {
            let tile_m = f64::from(t.tile_cells) * f64::from(t.cell_mm) / 1000.0;
            let have = [f64::from(t.tiles_x) * tile_m, f64::from(t.tiles_z) * tile_m];
            if (have[0] - s[0]).abs() > 0.5 || (have[1] - s[1]).abs() > 0.5 {
                return Err(format!(
                    "the world recipe's size_m is {s:?} but the tiles cover {have:?} m; make them the same"
                ));
            }
            Ok(())
        }
        (None, Some(radius), Some(rw)) if (f64::from(rw.radius_m) - radius).abs() <= 0.5 => Ok(()),
        (None, Some(radius), Some(rw)) => Err(format!(
            "the world recipe's radius_m is {radius} but RoundWorld.radius_m is {}",
            rw.radius_m
        )),
        (None, Some(_), None) => Err("a round world recipe needs a RoundWorld on the entity".into()),
        _ => Err("a flat world recipe (size_m) cannot make a round world's tiles".into()),
    }
}

/// The file of tile `(x, z)` in a folder.
pub fn tile_path(folder: &Path, x: u32, z: u32) -> PathBuf {
    folder.join(format!("{x}_{z}.tile"))
}

/// A tile file: [`MAGIC`], the format version (u16), vertices along one side (u32), then
/// the heights (u16 each) and the four weights (u8 each) of every vertex, rows along +Z of
/// vertices along +X, little-endian.
pub fn encode_tile(side: usize, heights: &[u16], weights: &[[u8; 4]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + heights.len() * 6);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&TILE_FORMAT.to_le_bytes());
    out.extend_from_slice(&(side as u32).to_le_bytes());
    for h in heights {
        out.extend_from_slice(&h.to_le_bytes());
    }
    for w in weights {
        out.extend_from_slice(w);
    }
    out
}

/// Reads a tile file of `side` vertices a side.
pub fn decode_tile(bytes: &[u8], side: usize) -> Result<(Vec<u16>, Vec<[u8; 4]>), String> {
    let n = check_tile(bytes, side)?;
    let (h, w) = bytes[12..].split_at(n * 2);
    let heights = h
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    let weights = w
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| crate::grid::normalise(*c))
        .collect();
    Ok((heights, weights))
}

/// The vertex count of a tile file's bytes, once its header and length are checked.
fn check_tile(bytes: &[u8], side: usize) -> Result<usize, String> {
    if bytes.len() < 12 || &bytes[..6] != MAGIC {
        return Err("not a tile file (it must start with SYTILE)".into());
    }
    let version = u16::from_le_bytes([bytes[6], bytes[7]]);
    if version != TILE_FORMAT {
        return Err(format!("tile format {version}; this engine reads {TILE_FORMAT}"));
    }
    let s = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    if s != side {
        return Err(format!("{s} vertices a side; the terrain's tiles have {side}"));
    }
    let n = side * side;
    if bytes.len() != 12 + n * 6 {
        return Err(format!(
            "{} bytes; a tile of {side} a side has {}",
            bytes.len(),
            12 + n * 6
        ));
    }
    Ok(n)
}

/// Heights a noise recipe gives one tile, at world vertex positions.
fn noise_heights(spec: &Spec, x: u32, z: u32) -> Vec<u16> {
    if let Some(r) = &spec.round {
        return crate::round::noise_heights(r, &spec.noise, spec.tile_cells, spec.step_mm, (x, z));
    }
    let side = spec.tile_cells + 1;
    let cell = spec.cell_mm as f64 / 1000.0;
    let Some(fbm) = Fbm::new(&spec.noise, cell, spec.step_mm) else {
        return vec![0; side * side];
    };
    let (gx, gz) = (x as usize * spec.tile_cells, z as usize * spec.tile_cells);
    let mut out = Vec::with_capacity(side * side);
    for j in 0..side {
        for i in 0..side {
            out.push(fbm.flat(cell, gx + i, gz + j));
        }
    }
    out
}

/// A terrain noise recipe made ready to sample: what every vertex of a ground shares.
pub(crate) struct Fbm {
    kind: engine_core::noise::Kind,
    seed: u32,
    /// Metres; never under a cell, so a vertex never samples finer than the ground.
    wave: f64,
    /// Height steps the full noise range spans.
    amp_steps: f64,
    octaves: f64,
}

impl Fbm {
    /// `None` when the recipe adds nothing (no amplitude).
    pub(crate) fn new(noise: &TerrainNoise, cell_m: f64, step_mm: i64) -> Option<Fbm> {
        (noise.amplitude_m > 0.0).then(|| Fbm {
            kind: engine_core::noise::Kind::from_number(f64::from(noise.kind)),
            seed: noise.seed,
            wave: f64::from(noise.wavelength_m).max(cell_m),
            amp_steps: f64::from(noise.amplitude_m) * 1000.0 / step_mm as f64,
            octaves: f64::from(noise.octaves.max(1)),
        })
    }

    /// Noise in -1..1 as height steps.
    fn steps(&self, v: f64) -> u16 {
        ((v + 1.0) * 0.5 * self.amp_steps).round().clamp(0.0, 65535.0) as u16
    }

    /// One terrain's noise (`add_noise`) at world vertex (`gx`, `gz`) of cells of `cell_m`.
    pub(crate) fn flat(&self, cell_m: f64, gx: usize, gz: usize) -> u16 {
        let (x, z) = (gx as f64 * cell_m / self.wave, gz as f64 * cell_m / self.wave);
        self.steps(engine_core::noise::fbm2(
            self.kind,
            self.seed,
            x,
            z,
            self.octaves,
            2.0,
            0.5,
        ))
    }

    /// Three-dimensional noise at point `p` (metres from the planet's centre).
    pub(crate) fn sphere(&self, p: [f64; 3]) -> u16 {
        let p = p.map(|v| v / self.wave);
        self.steps(engine_core::noise::fbm3(
            self.kind,
            self.seed,
            p,
            self.octaves,
            2.0,
            0.5,
        ))
    }
}

/// Coarse heights of tile `key` (mm, from the tile's corner height), [`COARSE`] samples a
/// side at the centres of its coarse cells, row by row: exactly the loaded tile's heights at
/// those points. Plain noise is sampled at those vertices alone; a file, a recipe or edits
/// make the whole tile's grid first. A pure function of the component and the files.
fn coarse_samples(spec: &Spec, key: (u32, u32), edits: &[String]) -> Result<Vec<i64>, String> {
    let d = spec.tile_cells / COARSE;
    let at = |n: usize| n * d + d / 2;
    let file = tile_file(spec, key)?;
    let mut out = Vec::with_capacity(COARSE * COARSE);
    if edits.is_empty() && spec.recipe.is_none() && file.is_none() {
        let cell = spec.cell_mm as f64 / 1000.0;
        let round_cell = spec.round.as_ref().map_or(cell, |r| r.cell_m);
        let Some(fbm) = Fbm::new(&spec.noise, round_cell, spec.step_mm) else {
            return Ok(vec![0; COARSE * COARSE]);
        };
        let (gx, gz) = (key.0 as usize * spec.tile_cells, key.1 as usize * spec.tile_cells);
        for j in 0..COARSE {
            for i in 0..COARSE {
                let steps = match &spec.round {
                    Some(r) => crate::round::noise_at(r, &fbm, spec.tile_cells, key, at(i), at(j)),
                    None => fbm.flat(cell, gx + at(i), gz + at(j)),
                };
                out.push(i64::from(steps) * spec.step_mm);
            }
        }
        return Ok(out);
    }
    // A file and no edits: only the heights at the sample points are read from the bytes
    // (decision 0898), the same numbers `tile_grid` would give there; decoding the whole
    // tile, weights and all, cost most of a wide coarse field's load.
    if edits.is_empty()
        && let Some((path, bytes)) = &file
    {
        let side = spec.tile_cells + 1;
        check_tile(bytes, side).map_err(|e| format!("{}: {e}", path.display()))?;
        for j in 0..COARSE {
            for i in 0..COARSE {
                let k = 12 + 2 * (at(j) * side + at(i));
                out.push(i64::from(u16::from_le_bytes([bytes[k], bytes[k + 1]])) * spec.step_mm);
            }
        }
        return Ok(out);
    }
    let (grid, _) = grid_from(spec, key, edits, file)?;
    for j in 0..COARSE {
        for i in 0..COARSE {
            out.push(grid.mm(at(i), at(j)));
        }
    }
    Ok(out)
}

/// Height in mm at a world point for a read of cells of `cell_mm` at least a tile's coarse
/// step (WLD-19): `None` off every tiled ground, when the cells are finer than a coarse
/// cell, or when the tile cannot be read. Interpolated between the coarse samples round the
/// point (exact at their centres). A loaded tile gives its live heights at the sample
/// points, which are the samples a tile not loaded is answered from (made on first read and
/// kept): a coarse reader gets the same ground whether the tile is loaded or not, so tiles
/// streaming in and out round an anchor never move a coarse sea (a load used to change a
/// cell's ground from the tile's point height to the coarse one and set the water going).
pub(crate) fn coarse_mm_at(
    world: &World,
    tw: &TerrainWorld,
    x_mm: i64,
    z_mm: i64,
    cell_mm: i64,
    last: &mut LastCoarse,
) -> Option<i64> {
    tw.tiles.iter().find_map(|(&set_id, set)| {
        if set.off {
            return None;
        }
        let spec = &set.spec;
        let side = spec.tile_mm();
        let step = side / COARSE as i64;
        if cell_mm < step {
            return None;
        }
        let (px, pz) = (x_mm - set.origin_mm[0], z_mm - set.origin_mm[2]);
        if px < 0 || pz < 0 || px > i64::from(spec.tiles_x) * side || pz > i64::from(spec.tiles_z) * side {
            return None;
        }
        let tx = (px / side).min(i64::from(spec.tiles_x) - 1);
        let tz = (pz / side).min(i64::from(spec.tiles_z) - 1);
        let key = (tx as u32, tz as u32);
        let d = spec.tile_cells / COARSE;
        // Live heights of a loaded tile (edits made since it loaded included), else the kept
        // samples: the same numbers for the same tile.
        let samples = match set.tiles.get(&key) {
            Some(t) => Samples::Live(&t.grid),
            None => match last {
                Some((s, k, v)) if *s == set_id && *k == key => Samples::Kept(Arc::clone(v)), // a count bump
                _ => {
                    let v = coarse_of(world, set, key)?;
                    *last = Some((set_id, key, Arc::clone(&v))); // the reader's share
                    Samples::Kept(v)
                }
            },
        };
        let h = |i: i64, j: i64| match &samples {
            Samples::Live(g) => g.mm(i as usize * d + d / 2, j as usize * d + d / 2),
            Samples::Kept(v) => v[(j * COARSE as i64 + i) as usize],
        };
        let (lx, lz) = (px - tx * side - step / 2, pz - tz * side - step / 2);
        let last = COARSE as i64 - 1;
        let (i0, j0) = (
            lx.div_euclid(step).clamp(0, last),
            lz.div_euclid(step).clamp(0, last),
        );
        let (i1, j1) = ((i0 + 1).min(last), (j0 + 1).min(last));
        let (fx, fz) = ((lx - i0 * step).clamp(0, step), (lz - j0 * step).clamp(0, step));
        let top = h(i0, j0) * (step - fx) + h(i1, j0) * fx;
        let bottom = h(i0, j1) * (step - fx) + h(i1, j1) * fx;
        Some((top * (step - fz) + bottom * fz).div_euclid(step * step) + set.origin_mm[1])
    })
}

/// The kept samples a read of many points last used, by tile set and tile (decision 0898):
/// points in a row fall on one tile many times over, and fetching its samples from the shared
/// cache took a lock each time.
pub(crate) type LastCoarse = Option<(u64, (u32, u32), Arc<[i64]>)>;

/// Makes, on the job pool, the coarse samples of every tile not loaded and not kept that a
/// read of `read` answered at `cell_mm` may ask for, and keeps them (decision 0898): on a
/// wide field's first read they were made one tile after another. Flat tile sets only (a
/// round set's tiles are found per point, as before). Samples are a pure function of the
/// component, its files and edits, so the answers are the same whichever thread made them.
pub(crate) fn warm_coarse(
    world: &World,
    tw: &TerrainWorld,
    read: &engine_core::ground::GroundRead,
    cell_mm: i64,
) {
    let c = read.cell_mm.max(1);
    for set in tw.tiles.values() {
        let spec = &set.spec;
        if set.off || spec.round.is_some() {
            continue;
        }
        let side = spec.tile_mm();
        if cell_mm < side / COARSE as i64 {
            continue;
        }
        // Tiles under the read's cell centres, clamped to the set.
        let range = |lo_mm: i64, n: usize, o: i64, tiles: u32| {
            let a = (lo_mm + c / 2 - o).div_euclid(side);
            let b = (lo_mm + (n.max(1) as i64 - 1) * c + c / 2 - o).div_euclid(side);
            let last = i64::from(tiles) - 1;
            (a.max(0), b.min(last))
        };
        let (x0, x1) = range(read.x_mm, read.columns, set.origin_mm[0], spec.tiles_x);
        let (z0, z1) = range(read.z_mm, read.rows, set.origin_mm[2], spec.tiles_z);
        if x0 > x1 || z0 > z1 {
            continue;
        }
        let todo: Vec<(u32, u32)> = {
            let Ok(kept) = set.coarse.lock() else {
                continue;
            };
            (z0..=z1)
                .flat_map(|z| (x0..=x1).map(move |x| (x as u32, z as u32)))
                .filter(|k| !set.tiles.contains_key(k) && !kept.map.contains_key(k))
                .take(MAX_COARSE)
                .collect()
        };
        if todo.len() < 2 {
            continue;
        }
        let edited = world
            .get::<TerrainTiles>(set.entity)
            .map(|t| t.edited.as_slice())
            .unwrap_or(&[]);
        let made: Vec<Option<Arc<[i64]>>> =
            engine_jobs::Jobs::shared().map_chunks_heavy(todo.len(), 1, |r| {
                let key = todo[r.start];
                coarse_samples(spec, key, edits_of(edited, key))
                    .ok()
                    .map(Arc::from)
            });
        // Kept in tile order, as one reader after another would have kept them.
        if let Ok(mut kept) = set.coarse.lock() {
            for (key, v) in todo.into_iter().zip(made) {
                let Some(v) = v else { continue };
                if kept.map.len() >= MAX_COARSE
                    && let Some(old) = kept.order.pop_front()
                {
                    kept.map.remove(&old);
                }
                kept.map.insert(key, v);
                kept.order.push_back(key);
            }
        }
    }
}

/// Where a tile's coarse samples are read from.
enum Samples<'a> {
    /// A loaded tile's grid, at the sample points.
    Live(&'a Grid),
    /// Made from the component and files (a tile not loaded).
    Kept(Arc<[i64]>),
}

/// The coarse samples of `key`, from the cache or made now (and kept, the oldest dropped
/// past [`MAX_COARSE`]). `None` when the tile cannot be read (its file is damaged).
fn coarse_of(world: &World, set: &TileSet, key: (u32, u32)) -> Option<Arc<[i64]>> {
    if let Ok(c) = set.coarse.lock()
        && let Some(v) = c.map.get(&key)
    {
        return Some(Arc::clone(v)); // a count bump: the samples stay shared
    }
    let edits = world
        .get::<TerrainTiles>(set.entity)
        .map(|t| edits_of(&t.edited, key))
        .unwrap_or(&[]);
    let made: Arc<[i64]> = coarse_samples(&set.spec, key, edits).ok()?.into();
    // A poisoned lock only loses the keeping, never an answer.
    if let Ok(mut c) = set.coarse.lock() {
        if c.map.len() >= MAX_COARSE
            && let Some(old) = c.order.pop_front()
        {
            c.map.remove(&old);
        }
        c.map.insert(key, Arc::clone(&made)); // the cache's share of the samples
        c.order.push_back(key);
    }
    Some(made)
}

/// Heights and layer weights a world recipe gives one tile (WLD-18).
fn recipe_tile(spec: &Spec, r: &crate::recipe::Prepared, key: (u32, u32)) -> (Vec<u16>, Vec<[u8; 4]>) {
    let side = spec.tile_cells + 1;
    let cell_m = spec.cell_mm as f64 / 1000.0;
    match &spec.round {
        None => {
            let tile_m = spec.tile_mm() as f64 / 1000.0;
            r.flat_tile(
                f64::from(key.0) * tile_m,
                f64::from(key.1) * tile_m,
                cell_m,
                side,
                spec.step_mm,
            )
        }
        Some(round) => {
            let (f, i0, j0) = round.tile_origin(key, spec.tile_cells);
            let mut dirs = Vec::with_capacity(side * side);
            for j in 0..side as i64 {
                for i in 0..side as i64 {
                    dirs.push(round.vertex_dir(f, i0 + i, j0 + j));
                }
            }
            r.round_vertices(&dirs, round.cell_m, spec.step_mm)
        }
    }
}

/// Everything a tile load makes off the world: the grid with its edits, the edit mirror,
/// the chunk versions and collider grids. A pure function of the inputs, so the pool may
/// build tiles in any order.
struct Built {
    key: (u32, u32),
    grid: Grid,
    encoded: BTreeMap<usize, String>,
    versions: Vec<u64>,
    colliders: Vec<GameMesh>,
}

/// A tile's file and its path (kept for errors), or `None` when the ground has no folder or
/// the folder no such file. One look at the disk (decision 0961).
fn tile_file(spec: &Spec, key: (u32, u32)) -> Result<Option<(PathBuf, Vec<u8>)>, String> {
    let Some(folder) = &spec.folder else {
        return Ok(None);
    };
    let path = tile_path(folder, key.0, key.1);
    match engine_host::files::read_if_there(&path) {
        Ok(bytes) => Ok(bytes.map(|b| (path, b))),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// A tile's grid: its file, else the recipe or the noise, with the edit strings applied, and
/// the module's mirror of those strings by block.
pub(crate) fn tile_grid(
    spec: &Spec,
    key: (u32, u32),
    edits: &[String],
) -> Result<(Grid, BTreeMap<usize, String>), String> {
    grid_from(spec, key, edits, tile_file(spec, key)?)
}

/// [`tile_grid`] with the tile's file already read.
fn grid_from(
    spec: &Spec,
    key: (u32, u32),
    edits: &[String],
    file: Option<(PathBuf, Vec<u8>)>,
) -> Result<(Grid, BTreeMap<usize, String>), String> {
    let side = spec.tile_cells + 1;
    let (heights, weights) = match file {
        Some((p, bytes)) => decode_tile(&bytes, side).map_err(|e| format!("{}: {e}", p.display()))?,
        None => match &spec.recipe {
            Some(r) => recipe_tile(spec, r, key),
            None => (
                noise_heights(spec, key.0, key.1),
                vec![[255, 0, 0, 0]; side * side],
            ),
        },
    };
    let mut grid = Grid {
        columns: spec.tile_cells,
        rows: spec.tile_cells,
        cell_mm: spec.cell_mm,
        step_mm: spec.step_mm,
        base_heights: heights.clone(), // the source stays beside the edited copy
        heights,
        base_weights: weights.clone(), // likewise
        weights,
    };
    let mut encoded = BTreeMap::new();
    for text in edits {
        let b = codec::decode(&mut grid, text).map_err(|e| format!("tile {}, {}: {e}", key.0, key.1))?;
        encoded.insert(b, text.clone()); // the module's mirror of the component's strings
    }
    if encoded.len() != edits.len() {
        return Err(format!(
            "tile {}, {}: two edit strings name the same block",
            key.0, key.1
        ));
    }
    Ok((grid, encoded))
}

fn build_tile(spec: &Spec, key: (u32, u32), edits: &[String]) -> Result<Built, String> {
    let (grid, encoded) = tile_grid(spec, key, edits)?;
    let n = spec.chunks();
    let mut versions = Vec::with_capacity(n * n);
    let mut colliders = Vec::with_capacity(n * n);
    for cz in 0..n {
        for cx in 0..n {
            versions.push(grid.chunk_version(cx, cz));
            colliders.push(collider_of(spec, &grid, key, cx, cz));
        }
    }
    Ok(Built {
        key,
        grid,
        encoded,
        versions,
        colliders,
    })
}

/// A chunk's collider data: the height grid on flat ground, the bent triangle mesh on a
/// round world.
fn collider_of(spec: &Spec, grid: &Grid, key: (u32, u32), cx: usize, cz: usize) -> GameMesh {
    match &spec.round {
        Some(r) => crate::round::collider(grid, r, key, spec.tile_cells, cx, cz),
        None => mesh::collider_grid(grid, cx, cz),
    }
}

#[allow(clippy::too_many_arguments)]
fn new_set(
    t: &TerrainTiles,
    id: u64,
    entity: Entity,
    p: [f32; 3],
    off: bool,
    look: u64,
    dir: &Path,
    rw: Option<&engine_core::round::RoundWorld>,
    recipe: Option<Arc<crate::recipe::Prepared>>,
) -> Result<TileSet, String> {
    let spec = check(t, id, dir, rw, p, recipe)?;
    let origin_mm = [
        to_mm(f64::from(p[0])),
        to_mm(f64::from(p[1])),
        to_mm(f64::from(p[2])),
    ];
    Ok(TileSet {
        entity,
        look,
        origin_mm,
        origin: origin_mm.map(|v| (v as f64 / 1000.0) as f32),
        spec,
        tiles: BTreeMap::new(),
        failed: BTreeSet::new(),
        shader: crate::shader_of_layers(&t.layers),
        numbers: t.layers.iter().map(|l| l.numbers.clone()).collect(),
        off,
        queue: BTreeSet::new(),
        seen: Vec::new(),
        seen_cell_m: 0.0,
        warned: false,
        behind: false,
        coarse: Mutex::new(CoarseCache::default()),
    })
}

fn mesh_name(id: u64, k: (u32, u32), c: usize, l: usize) -> String {
    format!("terrain/{id}/{}_{}/{c}/{l}", k.0, k.1)
}

fn collider_name(id: u64, k: (u32, u32), c: usize) -> String {
    format!("terrain/{id}/{}_{}/{c}/c", k.0, k.1)
}

fn body_key(id: u64, spec: &Spec, k: (u32, u32), c: usize) -> u64 {
    let tile = u64::from(k.1) * u64::from(spec.tiles_x) + u64::from(k.0);
    KEY_BIT | (id << 24) | (tile * spec.per_tile() as u64 + c as u64)
}

/// The world rectangle of a tile.
fn tile_rect(set: &TileSet, k: (u32, u32)) -> GroundRect {
    let s = set.spec.tile_mm();
    GroundRect {
        x_mm: set.origin_mm[0] + i64::from(k.0) * s,
        z_mm: set.origin_mm[2] + i64::from(k.1) * s,
        width_mm: s,
        depth_mm: s,
    }
}

/// Frees what a loaded tile holds outside the set: meshes, collider grids and bodies.
fn unload_tile(world: &mut World, id: u64, set: &mut TileSet, k: (u32, u32)) {
    let Some(tile) = set.tiles.remove(&k) else {
        return;
    };
    // Edited while loaded: coarse heights made before are stale.
    if let Ok(c) = set.coarse.get_mut() {
        c.map.remove(&k);
        c.order.retain(|o| *o != k);
    }
    let pending: Vec<(u32, u32, usize)> = set
        .queue
        .range((k.0, k.1, 0)..=(k.0, k.1, usize::MAX))
        .copied()
        .collect();
    for p in pending {
        set.queue.remove(&p);
    }
    if let Some(mut meshes) = world.get_resource_mut::<GameMeshes>() {
        for (c, names) in tile.names.iter().enumerate() {
            if tile.drawn[c] {
                for n in names {
                    meshes.remove(n.strip_prefix("mesh:").unwrap_or_default());
                }
            }
            meshes.remove(&collider_name(id, k, c));
        }
    }
    if world.contains_resource::<Physics>() {
        for b in tile.bodies.values() {
            engine_physics::remove_body(world, *b);
        }
    }
}

/// Adds a built tile: its collider grids and bodies now, its draw meshes to the queue.
fn add_tile(world: &mut World, id: u64, set: &mut TileSet, b: Built) -> Result<(), String> {
    let k = b.key;
    let n = set.spec.per_tile();
    let names = (0..n)
        .map(|c| std::array::from_fn(|l| Arc::from(format!("mesh:{}", mesh_name(id, k, c, l)))))
        .collect();
    let mut tile = Tile {
        grid: b.grid,
        encoded: b.encoded,
        versions: b.versions,
        edits: 0,
        dirty: BTreeSet::new(),
        bodies: BTreeMap::new(),
        names,
        drawn: vec![false; n],
    };
    {
        let mut meshes = world.get_resource_or_insert_with(GameMeshes::default);
        for (c, m) in b.colliders.into_iter().enumerate() {
            meshes.set_shared(&collider_name(id, k, c), Arc::new(m));
        }
    }
    for c in 0..n {
        set.queue.insert((k.0, k.1, c));
    }
    if world.contains_resource::<Physics>() && !set.off {
        for c in 0..n {
            add_body(world, id, set, k, &mut tile, c)?;
        }
    }
    set.tiles.insert(k, tile);
    Ok(())
}

fn add_body(
    world: &mut World,
    id: u64,
    set: &TileSet,
    k: (u32, u32),
    tile: &mut Tile,
    c: usize,
) -> Result<(), String> {
    let nc = set.spec.chunks();
    let (corner, w, d) = mesh::chunk_span(&tile.grid, c % nc, c / nc);
    let cell = set.spec.cell_mm as f64 / 1000.0;
    let s = set.spec.tile_mm() as f64 / 1000.0;
    // The tile's corner from the set's corner in f64, so a far tile keeps its millimetres.
    let tx = f64::from(k.0) * s + f64::from(corner[0]);
    let tz = f64::from(k.1) * s + f64::from(corner[1]);
    let key = body_key(id, &set.spec, k, c);
    if let Some(r) = &set.spec.round {
        // A round world (decision 0606): the bent chunk as a triangle mesh at its anchor.
        let at = r.chunk_anchor(k, set.spec.tile_cells, c % nc, c / nc);
        let body = GameBody {
            kind: BodyKind::Fixed,
            shape: ColliderShape::TriMesh {
                model: format!("mesh:{}", collider_name(id, k, c)),
            },
            position: at.map(|v| v as f32),
            ..GameBody::default()
        };
        engine_physics::add_body(world, key, &body)?;
        tile.bodies.insert(c, key);
        return Ok(());
    }
    let body = GameBody {
        kind: BodyKind::Fixed,
        shape: ColliderShape::HeightField {
            heights: format!("mesh:{}", collider_name(id, k, c)),
            size: Vec3::new((w as f64 * cell) as f32, 1.0, (d as f64 * cell) as f32),
        },
        position: [
            (f64::from(set.origin[0]) + tx + w as f64 * cell * 0.5) as f32,
            set.origin[1],
            (f64::from(set.origin[2]) + tz + d as f64 * cell * 0.5) as f32,
        ],
        ..GameBody::default()
    };
    engine_physics::add_body(world, key, &body)?;
    tile.bodies.insert(c, key);
    Ok(())
}

/// The edit strings of tile `k` in the component's list.
fn edits_of(list: &[TileEdits], k: (u32, u32)) -> &[String] {
    list.iter()
        .find(|e| (e.x, e.z) == k)
        .map_or(&[], |e| e.blocks.as_slice())
}

/// Tiles a cell list asks for: every tile a cell overlaps, in (x, z) order.
fn tiles_of_cells(set: &TileSet, cells: &[(i32, i32)], cell_m: f32) -> BTreeSet<(u32, u32)> {
    if let Some(r) = &set.spec.round {
        return round_tiles_of_cells(set, r, cells, cell_m);
    }
    let mut out = BTreeSet::new();
    let cmm = to_mm(f64::from(cell_m)).max(1);
    let tmm = set.spec.tile_mm();
    let range = |c: i32, o: i64, n: u32| -> Option<(u32, u32)> {
        let lo = (i64::from(c) * cmm - o).div_euclid(tmm);
        let hi = ((i64::from(c) + 1) * cmm - 1 - o).div_euclid(tmm);
        let (lo, hi) = (lo.max(0), hi.min(i64::from(n) - 1));
        (lo <= hi).then_some((lo as u32, hi as u32))
    };
    for &(cx, cz) in cells {
        let (Some((x0, x1)), Some((z0, z1))) = (
            range(cx, set.origin_mm[0], set.spec.tiles_x),
            range(cz, set.origin_mm[2], set.spec.tiles_z),
        ) else {
            continue;
        };
        for x in x0..=x1 {
            for z in z0..=z1 {
                out.insert((x, z));
            }
        }
    }
    out
}

/// [`tiles_of_cells`] on a round world: both strips are cut per face, so a cell of face `f`
/// asks for tiles of face `f` only.
fn round_tiles_of_cells(
    set: &TileSet,
    r: &crate::round::Round,
    cells: &[(i32, i32)],
    cell_m: f32,
) -> BTreeSet<(u32, u32)> {
    let mut out = BTreeSet::new();
    let cmm = to_mm(f64::from(cell_m)).max(1);
    let tmm = set.spec.tile_mm();
    let face_mm = i64::from(r.n) * tmm;
    // Cells along a face side: the face side over the cell side, rounded.
    let per_face = ((face_mm + cmm / 2) / cmm).max(1);
    let n = i64::from(r.n);
    for &(cx, cz) in cells {
        let (cx, cz) = (i64::from(cx), i64::from(cz));
        let Some((f, i)) = engine_core::round::strip_face(cx, per_face) else {
            continue;
        };
        let span = |c: i64| -> Option<(i64, i64)> {
            let lo = (c * cmm).div_euclid(tmm).max(0);
            let hi = ((c + 1) * cmm - 1).div_euclid(tmm).min(n - 1);
            (lo <= hi).then_some((lo, hi))
        };
        let (Some((x0, x1)), Some((z0, z1))) = (span(i), span(cz)) else {
            continue;
        };
        for x in x0..=x1 {
            for z in z0..=z1 {
                out.insert(((f as i64 * n + x) as u32, z as u32));
            }
        }
    }
    out
}

/// A tile load (true) or unload (false) of the tiled terrain with a scene id.
pub(crate) type Move = (u64, bool, (u32, u32));

/// What one refresh of the tiled terrains reports to the tick: errors, and tile loads and
/// unloads for the event log.
#[derive(Default)]
pub(crate) struct Report {
    pub errors: Vec<Diagnostic>,
    /// (scene id, loaded or not, tile).
    pub moves: Vec<Move>,
}

/// A tiled entity as a refresh finds it: entity, scene id, position, off, its round world.
/// ... and the hash of its `WorldRecipe` file name (0 without one).
type Found = (
    Entity,
    u64,
    [f32; 3],
    bool,
    Option<engine_core::round::RoundWorld>,
    u64,
);

/// Brings every tiled terrain up to date: builds a set again when its fields changed, loads
/// and unloads tiles (by cells only when `ticking`, so a load happens in the fixed step),
/// rebuilds touched colliders, and builds up to [`MESH_CAP`] waiting chunk meshes.
/// What [`refresh`] reads of each tile set's entity.
pub(crate) type TileSetQuery = QueryState<(
    Entity,
    &'static SceneId,
    &'static TerrainTiles,
    Option<&'static engine_core::spatial::Transform>,
    Has<engine_core::active::Off>,
    Option<&'static engine_core::round::RoundWorld>,
    Option<&'static crate::recipe::WorldRecipe>,
)>;

pub(crate) fn refresh(
    world: &mut World,
    tw: &mut TerrainWorld,
    dir: &Path,
    this_run: bevy_ecs::change_detection::Tick,
    ticking: bool,
    report: &mut Report,
    q: &mut TileSetQuery,
) {
    let mut list: Vec<Found> = q
        .iter(world)
        .map(|(e, id, _, t, off, rw, wr)| {
            let p = t.map_or([0.0; 3], |t| [t.translation.x, t.translation.y, t.translation.z]);
            let recipe = wr.map_or(0, |w| crate::recipe::hash_bytes(w.file.as_bytes()) | 4);
            (e, id.0, p, off, rw.copied(), recipe)
        })
        .collect();
    list.sort_by_key(|t| t.1);
    let gone: Vec<u64> = tw
        .tiles
        .keys()
        .filter(|id| !list.iter().any(|l| l.1 == **id))
        .copied()
        .collect();
    for id in gone {
        drop_set(world, tw, id);
    }
    for (e, id, p, off, rw, recipe_look) in list {
        let changed = match tw.last {
            None => true,
            Some(last) => world
                .entity(e)
                .get_change_ticks::<TerrainTiles>()
                .is_none_or(|c| c.is_changed(last, this_run)),
        };
        let Some(look) = world
            .get::<TerrainTiles>(e)
            .map(|t| look_hash(t, p, off) ^ round_look(rw.as_ref()) ^ recipe_look)
        else {
            continue;
        };
        if tw.tiles.get(&id).is_none_or(|s| s.look != look) {
            drop_set(world, tw, id);
            if tw.recipe_failed.get(&id) == Some(&look) {
                continue;
            }
            tw.recipe_failed.remove(&id);
            let recipe = match crate::recipe_of(world, tw, e, id, dir) {
                Ok(r) => r,
                Err(msg) => {
                    tw.recipe_failed.insert(id, look);
                    report.errors.push(
                        Diagnostic::error(codes::RECIPE, msg)
                            .entity(id)
                            .component("WorldRecipe")
                            .fix("`world_recipe_check` names what is wrong with the file"),
                    );
                    continue;
                }
            };
            let Some(t) = world.get::<TerrainTiles>(e) else {
                continue;
            };
            let made = new_set(t, id, e, p, off, look, dir, rw.as_ref(), recipe).map(|set| {
                // At load: the tiles the component says were loaded (a restored world loads
                // what it had), or every tile of a small world.
                let first: BTreeSet<(u32, u32)> = if set.spec.follow {
                    t.loaded
                        .iter()
                        .filter(|k| k.x < set.spec.tiles_x && k.z < set.spec.tiles_z)
                        .map(|k| (k.x, k.z))
                        .collect()
                } else {
                    all_tiles(&set.spec)
                };
                (set, first)
            });
            match made {
                Ok((set, first)) => {
                    tw.tiles.insert(id, set);
                    let before = tw.changed.len();
                    load_unload(world, tw, id, &first, false, usize::MAX, report);
                    if !tw.started {
                        tw.changed.truncate(before);
                    }
                }
                Err(msg) => {
                    report.errors.push(
                        Diagnostic::error(codes::TERRAIN, msg)
                            .entity(id)
                            .component("TerrainTiles")
                            .fix("`terrain_tiles_info` shows the tiled terrain; fix the field the message names"),
                    );
                    continue;
                }
            }
        } else if changed {
            // Changed by someone else than the module's own edits: reload the loaded tiles
            // whose edit strings differ from what the module last wrote.
            let stale: Vec<(u32, u32)> = match (world.get::<TerrainTiles>(e), tw.tiles.get(&id)) {
                (Some(t), Some(s)) => s
                    .tiles
                    .iter()
                    .filter(|(k, tile)| {
                        let list = edits_of(&t.edited, **k);
                        list.len() != tile.encoded.len()
                            || list.iter().zip(tile.encoded.values()).any(|(a, b)| a != b)
                    })
                    .map(|(k, _)| *k)
                    .collect(),
                _ => Vec::new(),
            };
            let mut keep = BTreeSet::new();
            if let Some(set) = tw.tiles.get_mut(&id) {
                set.failed.clear();
                keep = set.tiles.keys().copied().collect();
                for k in &stale {
                    unload_tile(world, id, set, *k);
                }
            }
            if !stale.is_empty() {
                load_unload(world, tw, id, &keep, true, usize::MAX, report);
            }
        }
        let follows = tw.tiles.get(&id).is_some_and(|s| s.spec.follow);
        if ticking && follows {
            follow_cells(world, tw, id, report);
        }
    }
    rebuild_dirty(world, tw, report);
    build_meshes(world, tw);
}

/// Makes every tiled ground build again at the next refresh (its recipe file changed).
pub(crate) fn forget_looks(tw: &mut TerrainWorld) {
    for set in tw.tiles.values_mut() {
        set.look = 0;
    }
    tw.recipe_failed.clear();
    tw.last = None;
}

/// What a `RoundWorld` beside the tiles adds to their look: 0 without one, so flat tiles
/// keep their look hash.
fn round_look(rw: Option<&engine_core::round::RoundWorld>) -> u64 {
    rw.map_or(0, |r| {
        (u64::from(r.radius_m.to_bits()) << 32 | u64::from(r.face_cells)).wrapping_mul(0x9e37_79b9_7f4a_7c15)
            | 2
    })
}

fn all_tiles(spec: &Spec) -> BTreeSet<(u32, u32)> {
    let mut out = BTreeSet::new();
    for x in 0..spec.tiles_x {
        for z in 0..spec.tiles_z {
            out.insert((x, z));
        }
    }
    out
}

/// Works out the tiles the world cells ask for and loads and unloads to match.
fn follow_cells(world: &mut World, tw: &mut TerrainWorld, id: u64, report: &mut Report) {
    let Some(access) = world.get_resource::<engine_core::cells::CellAccess>().copied() else {
        if let Some(set) = tw.tiles.get_mut(&id)
            && !set.warned
        {
            set.warned = true;
            report.errors.push(
                Diagnostic::error(
                    codes::TERRAIN,
                    "follow_cells is on and the scene has no WorldCells",
                )
                .entity(id)
                .component("TerrainTiles")
                .fix("add the WorldCells resource and a StreamAnchor, or set follow_cells to false"),
            );
        }
        return;
    };
    let mut cells = std::mem::take(&mut tw.scratch);
    cells.clear();
    let cell_m = (access.loaded)(world, &mut cells);
    let same = tw
        .tiles
        .get(&id)
        .is_some_and(|s| !s.behind && s.seen == cells && s.seen_cell_m == cell_m);
    if !same {
        let wanted = tw.tiles.get(&id).map(|s| tiles_of_cells(s, &cells, cell_m));
        if let Some(set) = tw.tiles.get_mut(&id) {
            set.seen.clone_from(&cells);
            set.seen_cell_m = cell_m;
        }
        if let Some(wanted) = wanted {
            load_unload(world, tw, id, &wanted, true, LOAD_CAP, report);
        }
    }
    tw.scratch = cells;
}

/// Loads the tiles of `wanted` that are not loaded and unloads the loaded ones it leaves
/// out; writes the loaded list into the component (when the set follows cells) and the
/// tiles' rectangles into the changed list.
fn load_unload(
    world: &mut World,
    tw: &mut TerrainWorld,
    id: u64,
    wanted: &BTreeSet<(u32, u32)>,
    log: bool,
    cap: usize,
    report: &mut Report,
) {
    let Some(mut set) = tw.tiles.remove(&id) else {
        return;
    };
    let leaving: Vec<(u32, u32)> = set
        .tiles
        .keys()
        .filter(|k| !wanted.contains(k))
        .copied()
        .collect();
    for k in &leaving {
        unload_tile(world, id, &mut set, *k);
        tw.changed.push(tile_rect(&set, *k));
        if log {
            report.moves.push((id, false, *k));
        }
    }
    let mut coming: Vec<(u32, u32)> = wanted
        .iter()
        .filter(|k| !set.tiles.contains_key(k) && !set.failed.contains(k))
        .copied()
        .collect();
    let room = MAX_LOADED.saturating_sub(set.tiles.len());
    if coming.len() > room {
        report.errors.push(
            Diagnostic::error(
                codes::TERRAIN,
                format!(
                    "the cells ask for {} more tiles; at most {MAX_LOADED} are loaded at once",
                    coming.len()
                ),
            )
            .entity(id)
            .component("TerrainTiles")
            .fix("make tiles larger or the anchors' reach smaller"),
        );
        coming.truncate(room);
    }
    set.behind = coming.len() > cap;
    coming.truncate(cap);
    if !coming.is_empty() {
        let edited = world
            .get::<TerrainTiles>(set.entity)
            .map(|t| {
                coming
                    .iter()
                    .map(|k| edits_of(&t.edited, *k).to_vec()) // each tile's strings, for the pool
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let spec = &set.spec;
        // Tiles are pure functions of their inputs: build them on the pool, add them in order.
        let built: Vec<Result<Built, String>> =
            engine_jobs::Jobs::shared().map_chunks_heavy(coming.len(), 1, |r| {
                let k = coming[r.start];
                build_tile(spec, k, edited.get(r.start).map_or(&[], Vec::as_slice))
            });
        for (k, b) in coming.iter().zip(built) {
            let r = b.and_then(|b| add_tile(world, id, &mut set, b));
            match r {
                Ok(()) => {
                    tw.changed.push(tile_rect(&set, *k));
                    if log {
                        report.moves.push((id, true, *k));
                    }
                }
                Err(msg) => {
                    set.failed.insert(*k);
                    report.errors.push(
                        Diagnostic::error(codes::TILE, msg)
                            .entity(id)
                            .component("TerrainTiles")
                            .fix("rewrite the tile file, or remove it to use the noise"),
                    );
                }
            }
        }
    }
    if set.spec.follow
        && let Some(mut t) = world.get_mut::<TerrainTiles>(set.entity)
    {
        let now = set.tiles.keys().map(|k| TileKey { x: k.0, z: k.1 });
        if !t.loaded.iter().copied().eq(now.clone()) {
            t.loaded = now.collect();
        }
    }
    tw.tiles.insert(id, set);
}

fn drop_set(world: &mut World, tw: &mut TerrainWorld, id: u64) {
    let Some(mut set) = tw.tiles.remove(&id) else {
        return;
    };
    let keys: Vec<(u32, u32)> = set.tiles.keys().copied().collect();
    for k in keys {
        unload_tile(world, id, &mut set, k);
    }
}

/// Colliders and versions of chunks that edits touched, before the next physics step.
fn rebuild_dirty(world: &mut World, tw: &mut TerrainWorld, report: &mut Report) {
    let physics = world.contains_resource::<Physics>();
    let ids: Vec<u64> = tw.tiles.keys().copied().collect();
    for id in ids {
        let Some(mut set) = tw.tiles.remove(&id) else {
            continue;
        };
        let keys: Vec<(u32, u32)> = set
            .tiles
            .iter()
            .filter(|(_, t)| !t.dirty.is_empty())
            .map(|(k, _)| *k)
            .collect();
        for k in keys {
            let Some(mut tile) = set.tiles.remove(&k) else {
                continue;
            };
            let nc = set.spec.chunks();
            let dirty = std::mem::take(&mut tile.dirty);
            for c in dirty {
                tile.versions[c] = tile.grid.chunk_version(c % nc, c / nc);
                let grid = collider_of(&set.spec, &tile.grid, k, c % nc, c / nc);
                world
                    .get_resource_or_insert_with(GameMeshes::default)
                    .set_shared(&collider_name(id, k, c), Arc::new(grid));
                set.queue.insert((k.0, k.1, c));
                if !physics || set.off {
                    continue;
                }
                if let Some(b) = tile.bodies.remove(&c) {
                    engine_physics::remove_body(world, b);
                }
                if let Err(msg) = add_body(world, id, &set, k, &mut tile, c) {
                    report.errors.push(
                        Diagnostic::error(codes::TERRAIN, msg)
                            .entity(id)
                            .component("TerrainTiles"),
                    );
                }
            }
            set.tiles.insert(k, tile);
        }
        tw.tiles.insert(id, set);
    }
}

/// Builds up to [`MESH_CAP`] waiting chunk meshes, in (terrain, tile, chunk) order.
fn build_meshes(world: &mut World, tw: &mut TerrainWorld) {
    let mut todo: Vec<(u64, (u32, u32), usize)> = Vec::new();
    for (id, set) in &tw.tiles {
        for &(x, z, c) in set.queue.iter().take(MESH_CAP - todo.len()) {
            todo.push((*id, (x, z), c));
        }
        if todo.len() >= MESH_CAP {
            break;
        }
    }
    if todo.is_empty() {
        return;
    }
    let sets = &tw.tiles;
    let built: Vec<Option<[GameMesh; mesh::LEVELS]>> =
        engine_jobs::Jobs::shared().map_chunks_heavy(todo.len(), 1, |r| {
            let (id, k, c) = todo[r.start];
            let set = sets.get(&id)?;
            let tile = set.tiles.get(&k)?;
            let nc = set.spec.chunks();
            Some(std::array::from_fn(|l| {
                let mut m = mesh::chunk_mesh(&tile.grid, c % nc, c / nc, l);
                if let Some(r) = &set.spec.round {
                    crate::round::bend(&mut m, r, k, set.spec.tile_cells, c % nc, c / nc);
                }
                m
            }))
        });
    let mut meshes = world.get_resource_or_insert_with(GameMeshes::default);
    for ((id, k, c), levels) in todo.into_iter().zip(built) {
        let Some(set) = tw.tiles.get_mut(&id) else {
            continue;
        };
        set.queue.remove(&(k.0, k.1, c));
        let (Some(levels), Some(tile)) = (levels, set.tiles.get_mut(&k)) else {
            continue;
        };
        for (l, m) in levels.into_iter().enumerate() {
            let name = tile.names[c][l].strip_prefix("mesh:").unwrap_or_default();
            // A chunk mesh is always valid (`mesh::chunk_mesh`); a refusal leaves the chunk
            // undrawn rather than stopping the tick.
            if meshes.set(name, m).is_ok() {
                tile.drawn[c] = true;
            }
        }
    }
}

/// The loaded tile under world point `(x_mm, z_mm)` and the point in mm from its corner.
fn tile_at(set: &TileSet, x_mm: i64, z_mm: i64) -> Option<(&Tile, i64, i64)> {
    if set.off {
        return None;
    }
    let s = set.spec.tile_mm();
    let (px, pz) = (x_mm - set.origin_mm[0], z_mm - set.origin_mm[2]);
    if px < 0 || pz < 0 || px > i64::from(set.spec.tiles_x) * s || pz > i64::from(set.spec.tiles_z) * s {
        return None;
    }
    let tx = (px / s).min(i64::from(set.spec.tiles_x) - 1);
    let tz = (pz / s).min(i64::from(set.spec.tiles_z) - 1);
    let tile = set.tiles.get(&(tx as u32, tz as u32))?;
    Some((tile, px - tx * s, pz - tz * s))
}

/// The shape of a tiled ground for its stores (WLD-16): `None` for an id without tiles.
pub(crate) fn shape(tw: &TerrainWorld, id: u64) -> Option<crate::GroundShape> {
    let set = tw.tiles.get(&id)?;
    let s = set.spec.tile_mm();
    Some(crate::GroundShape {
        origin_mm: set.origin_mm,
        cell_mm: set.spec.cell_mm,
        tile_mm: [s, s],
        tiles: [set.spec.tiles_x, set.spec.tiles_z],
        face_tiles: set.spec.round.as_ref().map(|_| set.spec.tiles_z),
        off: set.off,
    })
}

/// What a tiled ground's recipe needs to find the place of a tile's vertex (WLD-18).
pub(crate) struct RecipeView {
    pub prepared: Arc<crate::recipe::Prepared>,
    round: Option<crate::round::Round>,
    tile_cells: usize,
    pub cell_m: f64,
}

impl RecipeView {
    /// The recipe place of vertex `(i, j)` of tile `k`.
    pub fn place(&self, k: (u32, u32), i: usize, j: usize) -> [f64; 3] {
        match &self.round {
            None => [
                (k.0 as usize * self.tile_cells + i) as f64 * self.cell_m,
                0.0,
                (k.1 as usize * self.tile_cells + j) as f64 * self.cell_m,
            ],
            Some(r) => {
                let (f, i0, j0) = r.tile_origin(k, self.tile_cells);
                r.vertex_dir(f, i0 + i as i64, j0 + j as i64)
            }
        }
    }
}

/// The recipe of a tiled ground, when it has one.
pub(crate) fn recipe_view(tw: &TerrainWorld, id: u64) -> Option<RecipeView> {
    let spec = &tw.tiles.get(&id)?.spec;
    Some(RecipeView {
        prepared: Arc::clone(spec.recipe.as_ref()?),
        round: spec.round,
        tile_cells: spec.tile_cells,
        cell_m: spec.cell_mm as f64 / 1000.0,
    })
}

/// The first tiled ground (by scene id) whose recipe covers a world position, and the
/// position's recipe place.
fn recipe_at(tw: &TerrainWorld, pos: [f64; 3]) -> Option<(&TileSet, [f64; 3])> {
    tw.tiles.values().find_map(|set| {
        let r = set.spec.recipe.as_ref()?;
        let o = set.origin_mm.map(|v| v as f64 / 1000.0);
        let rel = [pos[0] - o[0], pos[1] - o[1], pos[2] - o[2]];
        match r.recipe.world.size_m {
            Some(s) => (rel[0] >= 0.0 && rel[2] >= 0.0 && rel[0] <= s[0] && rel[2] <= s[1])
                .then_some((set, [rel[0], 0.0, rel[2]])),
            None => {
                let l = (rel[0] * rel[0] + rel[1] * rel[1] + rel[2] * rel[2]).sqrt();
                (l > 0.0).then(|| (set, rel.map(|v| v / l)))
            }
        }
    })
}

/// The climate seam's `at` (WLD-18).
pub(crate) fn climate_at(world: &World, pos: [f64; 3]) -> Option<engine_core::climate::ClimateSample> {
    let tw = world.get_resource::<TerrainWorld>()?;
    let (set, p) = recipe_at(tw, pos)?;
    let r = set.spec.recipe.as_ref()?;
    let s = r.sample(p, set.spec.cell_mm as f64 / 1000.0);
    Some(engine_core::climate::ClimateSample {
        height_m: s.height_m,
        slope_deg: s.slope_deg,
        warm_c: s.warm_c,
        wet: s.wet,
        climate: s.climate,
        layer: s.layer,
    })
}

/// The climate seam's `keep` (WLD-18).
pub(crate) fn climate_keep(world: &World, rule: &str, pos: [f64; 3]) -> Option<bool> {
    let tw = world.get_resource::<TerrainWorld>()?;
    let (set, p) = recipe_at(tw, pos)?;
    set.spec
        .recipe
        .as_ref()?
        .scatter_keeps(rule, p, set.spec.cell_mm as f64 / 1000.0)
}

/// The grid of a loaded tile.
pub(crate) fn grid_of(tw: &TerrainWorld, id: u64, k: (u32, u32)) -> Option<&Grid> {
    tw.tiles.get(&id)?.tiles.get(&k).map(|t| &t.grid)
}

/// Appends the loaded tiles of a tiled ground, in key order.
pub(crate) fn loaded_of(tw: &TerrainWorld, id: u64, out: &mut Vec<(u32, u32)>) {
    if let Some(set) = tw.tiles.get(&id) {
        out.extend(set.tiles.keys().copied());
    }
}

/// Height in mm at a world point on any tiled terrain (first by id), with its origin.
pub(crate) fn mm_at(tw: &TerrainWorld, x_mm: i64, z_mm: i64) -> Option<i64> {
    tw.tiles.values().find_map(|set| {
        let (tile, px, pz) = tile_at(set, x_mm, z_mm)?;
        Some(tile.grid.mm_at(px, pz)? + set.origin_mm[1])
    })
}

pub(crate) fn weights_at_mm(tw: &TerrainWorld, x_mm: i64, z_mm: i64) -> Option<[u8; 4]> {
    tw.tiles.values().find_map(|set| {
        let (tile, px, pz) = tile_at(set, x_mm, z_mm)?;
        tile.grid.weights_at(px, pz)
    })
}

pub(crate) fn version_at(tw: &TerrainWorld, x_mm: i64, z_mm: i64) -> Option<u64> {
    tw.tiles.values().find_map(|set| {
        let (tile, px, pz) = tile_at(set, x_mm, z_mm)?;
        let c = tile.grid.cell_mm * CHUNK as i64;
        let nc = set.spec.chunks();
        let cx = ((px / c) as usize).min(nc - 1);
        let cz = ((pz / c) as usize).min(nc - 1);
        tile.versions.get(cz * nc + cx).copied()
    })
}

pub(crate) fn numbers_at(tw: &TerrainWorld, x_mm: i64, z_mm: i64, layer: usize) -> Option<&[i64]> {
    tw.tiles.values().find_map(|set| {
        tile_at(set, x_mm, z_mm)?;
        set.numbers.get(layer).map(Vec::as_slice)
    })
}

/// Height (metres) and normal at a world point in metres, on any tiled terrain.
pub(crate) fn height_normal(tw: &TerrainWorld, x: f64, z: f64) -> Option<(f64, [f64; 3])> {
    tw.tiles.values().find_map(|set| {
        let (tile, tile_px, tile_pz) = tile_at(set, to_mm(x), to_mm(z))?;
        let s = set.spec.tile_mm() as f64 / 1000.0;
        let o = set.origin_mm.map(|v| v as f64 / 1000.0);
        // Where that tile starts, from the same whole millimetres that chose it: a point less
        // than half a millimetre before a border belongs to the tile after it, and must not be
        // read at that tile's far side (decision 0777).
        let start = |mm: i64, origin: i64, within: i64| (mm - origin - within) as f64 / 1000.0;
        let px = x - o[0] - start(to_mm(x), set.origin_mm[0], tile_px);
        let pz = z - o[2] - start(to_mm(z), set.origin_mm[2], tile_pz);
        let (h, n) = tile.grid.at(px.clamp(0.0, s), pz.clamp(0.0, s))?;
        Some((h + o[1], n))
    })
}

/// The scene id of the tiled terrain under a world point.
pub(crate) fn covering(tw: &TerrainWorld, x_mm: i64, z_mm: i64) -> Option<Entity> {
    tw.tiles.values().find_map(|set| {
        let s = set.spec.tile_mm();
        let (px, pz) = (x_mm - set.origin_mm[0], z_mm - set.origin_mm[2]);
        let inside = !set.off
            && px >= 0
            && pz >= 0
            && px <= i64::from(set.spec.tiles_x) * s
            && pz <= i64::from(set.spec.tiles_z) * s;
        inside.then_some(set.entity)
    })
}

/// Applies one stroke to the tiled terrain on `entity`, across tiles: the tiles it reaches
/// must all be loaded. Touched chunks' colliders follow at the next refresh. Returns the
/// vertices changed (a vertex two tiles share counts once).
pub fn edit(world: &mut World, entity: Entity, e: &GroundEdit) -> Result<usize, String> {
    let id = world
        .get::<SceneId>(entity)
        .map(|s| s.0)
        .ok_or("the entity has no scene id")?;
    if world.get::<TerrainTiles>(entity).is_none() {
        return Err("the entity has no TerrainTiles".into());
    }
    let built = world
        .get_resource::<TerrainWorld>()
        .is_some_and(|tw| tw.tiles.contains_key(&id));
    if !built {
        let errors = crate::refresh(world);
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

/// Vertex window of a stroke, inclusive, with one vertex of margin (smoothing reads
/// neighbours), clipped to the world. `None` when the stroke misses the world.
fn window(spec: &Spec, cx: i64, cz: i64, radius: i64) -> Option<[usize; 4]> {
    let c = spec.cell_mm;
    let vx = i64::from(spec.tiles_x) * spec.tile_cells as i64;
    let vz = i64::from(spec.tiles_z) * spec.tile_cells as i64;
    let x0 = ((cx - radius).div_euclid(c) - 1).max(0);
    let x1 = ((cx + radius).div_euclid(c) + 1).min(vx);
    let z0 = ((cz - radius).div_euclid(c) - 1).max(0);
    let z1 = ((cz + radius).div_euclid(c) + 1).min(vz);
    (x0 <= x1 && z0 <= z1).then_some([x0 as usize, z0 as usize, x1 as usize, z1 as usize])
}

/// Tiles whose vertices meet the vertex range `a..=b` along one axis (a shared border
/// vertex belongs to both of its tiles).
fn tiles_along(a: usize, b: usize, tc: usize, n: u32) -> std::ops::RangeInclusive<u32> {
    let lo = a.div_ceil(tc).saturating_sub(1);
    let hi = (b / tc).min(n as usize - 1);
    lo as u32..=hi as u32
}

/// Tile columns `r` (inclusive) whose vertices meet the vertex range `a..=b`: [`tiles_along`]
/// kept inside one face's columns on a round world (the whole strip on flat ground).
fn tiles_in(a: usize, b: usize, tc: usize, r: (u32, u32)) -> std::ops::RangeInclusive<u32> {
    let lo = (a.div_ceil(tc).saturating_sub(1) as u32).max(r.0);
    let hi = ((b / tc) as u32).min(r.1);
    lo..=hi
}

/// One stroke over a vertex window: its centre in mm from the set's corner (on a round
/// world, in the strip, possibly past its face's edge), the window, and the tile columns it
/// may touch (a face's, on a round world).
struct Stroke {
    cx: i64,
    cz: i64,
    win: [usize; 4],
    tiles: (u32, u32),
}

/// The strokes one edit makes: one on flat ground; on a round world one per face the stroke
/// reaches, each kept inside its face's vertex columns.
fn strokes_of(spec: &Spec, cx: i64, cz: i64, radius: i64) -> Vec<Stroke> {
    let Some(r) = &spec.round else {
        return window(spec, cx, cz, radius)
            .map(|win| Stroke {
                cx,
                cz,
                win,
                tiles: (0, spec.tiles_x - 1),
            })
            .into_iter()
            .collect();
    };
    let face_mm = i64::from(r.n) * spec.tile_mm();
    let face = cx.div_euclid(face_mm).clamp(0, 5) as usize;
    let verts = r.cells as usize;
    crate::round::stroke_faces(r, face, cx - face as i64 * face_mm, cz, radius)
        .into_iter()
        .filter_map(|(g, s, t)| {
            let sx = g as i64 * face_mm + s;
            let [x0, z0, x1, z1] = window(spec, sx, t, radius)?;
            let (x0, x1) = (x0.max(g * verts), x1.min((g + 1) * verts));
            (x0 <= x1).then_some(Stroke {
                cx: sx,
                cz: t,
                win: [x0, z0, x1, z1],
                tiles: r.face_tiles(g),
            })
        })
        .collect()
}

/// Refuses a stroke that reaches a tile that is not loaded.
fn check_loaded(set: &TileSet, s: &Stroke) -> Result<(), String> {
    let tc = set.spec.tile_cells;
    let [x0, z0, x1, z1] = s.win;
    for tz in tiles_along(z0, z1, tc, set.spec.tiles_z) {
        for tx in tiles_in(x0, x1, tc, s.tiles) {
            if !set.tiles.contains_key(&(tx, tz)) {
                return Err(format!(
                    "{}: the stroke reaches tile {tx}, {tz}, which is not loaded; nothing changed",
                    codes::TILE_UNLOADED
                ));
            }
        }
    }
    Ok(())
}

/// After a tile's vertices in `local` changed: its version, the chunks to rebuild, and its
/// edit strings in the component.
fn sync_tile(comp: &mut TerrainTiles, tile: &mut Tile, k: (u32, u32), local: crate::grid::Touched) {
    tile.edits += 1;
    for ch in crate::chunks_near(&tile.grid, &local) {
        tile.dirty.insert(ch);
    }
    let blocks = codec::blocks_of(&tile.grid, local.x0, local.z0, local.x1, local.z1);
    let at = comp.edited.partition_point(|x| (x.x, x.z) < k);
    if comp.edited.get(at).is_none_or(|x| (x.x, x.z) != k) {
        comp.edited.insert(
            at,
            TileEdits {
                x: k.0,
                z: k.1,
                blocks: Vec::new(),
            },
        );
    }
    codec::sync(
        &tile.grid,
        &blocks,
        &mut comp.edited[at].blocks,
        &mut tile.encoded,
    );
    if comp.edited[at].blocks.is_empty() {
        comp.edited.remove(at);
    }
}

/// Copies a stroke's window out of the tiles into one grid, strokes it there and copies the
/// changes back. Returns the vertices changed and the touched rectangle in set vertices.
fn apply(
    set: &mut TileSet,
    comp: &mut Mut<TerrainTiles>,
    e: &GroundEdit,
    s: &Stroke,
    radius: i64,
) -> Result<(usize, Option<[usize; 4]>), String> {
    let tc = set.spec.tile_cells;
    let [x0, z0, x1, z1] = s.win;
    let (w, d) = (x1 - x0 + 1, z1 - z0 + 1);
    let mut g = Grid {
        columns: w - 1,
        rows: d - 1,
        cell_mm: set.spec.cell_mm,
        step_mm: set.spec.step_mm,
        heights: vec![0; w * d],
        weights: vec![[0; 4]; w * d],
        base_heights: Vec::new(),
        base_weights: Vec::new(),
    };
    for j in 0..d {
        for i in 0..w {
            let (gx, gz) = (x0 + i, z0 + j);
            let (tx, tz) = (
                (gx / tc).clamp(s.tiles.0 as usize, s.tiles.1 as usize),
                (gz / tc).min(set.spec.tiles_z as usize - 1),
            );
            let Some(tile) = set.tiles.get(&(tx as u32, tz as u32)) else {
                continue;
            };
            let v = (gz - tz * tc) * (tc + 1) + (gx - tx * tc);
            g.heights[j * w + i] = tile.grid.heights[v];
            g.weights[j * w + i] = tile.grid.weights[v];
        }
    }
    let before_h = g.heights.clone(); // compared after the stroke to find what changed
    let before_w = g.weights.clone();
    let c = set.spec.cell_mm;
    let (changed, touched) = g.edit(e, s.cx - x0 as i64 * c, s.cz - z0 as i64 * c, radius)?;
    let Some(t) = touched else {
        return Ok((0, None));
    };
    if changed == 0 {
        return Ok((0, None));
    }
    // The touched rectangle in set vertices.
    let (rx0, rz0, rx1, rz1) = (x0 + t.x0, z0 + t.z0, x0 + t.x1, z0 + t.z1);
    for tz in tiles_along(rz0, rz1, tc, set.spec.tiles_z) {
        for tx in tiles_in(rx0, rx1, tc, s.tiles) {
            let k = (tx, tz);
            let Some(tile) = set.tiles.get_mut(&k) else {
                continue;
            };
            let (bx, bz) = (tx as usize * tc, tz as usize * tc);
            let (lx0, lx1) = (rx0.max(bx) - bx, rx1.min(bx + tc) - bx);
            let (lz0, lz1) = (rz0.max(bz) - bz, rz1.min(bz + tc) - bz);
            let mut any = false;
            for lz in lz0..=lz1 {
                for lx in lx0..=lx1 {
                    let wi = (bz + lz - z0) * w + (bx + lx - x0);
                    if g.heights[wi] == before_h[wi] && g.weights[wi] == before_w[wi] {
                        continue;
                    }
                    let v = lz * (tc + 1) + lx;
                    tile.grid.heights[v] = g.heights[wi];
                    tile.grid.weights[v] = g.weights[wi];
                    any = true;
                }
            }
            if any {
                let local = crate::grid::Touched {
                    x0: lx0,
                    z0: lz0,
                    x1: lx1,
                    z1: lz1,
                };
                sync_tile(comp, tile, k, local);
            }
        }
    }
    Ok((changed, Some([rx0, rz0, rx1, rz1])))
}

/// The tiles holding vertex `(i, j)` of face `f` and the vertex in each (a vertex on a tile
/// border is in two or four tiles of the face).
fn face_vertex_tiles(
    spec: &Spec,
    r: &crate::round::Round,
    f: usize,
    i: i64,
    j: i64,
) -> Vec<((u32, u32), usize)> {
    let tc = spec.tile_cells as i64;
    let n = i64::from(r.n);
    let along = |v: i64| -> Vec<i64> {
        let t = (v / tc).min(n - 1);
        if v % tc == 0 && v > 0 && t == v / tc {
            vec![t - 1, t]
        } else {
            vec![t]
        }
    };
    let mut out = Vec::new();
    for tz in along(j) {
        for tx in along(i) {
            let k = ((f as i64 * n + tx) as u32, tz as u32);
            let v = ((j - tz * tc) * (tc + 1) + (i - tx * tc)) as usize;
            out.push((k, v));
        }
    }
    out
}

/// Round worlds: every vertex on a face edge inside the touched rectangles takes the height
/// and weights of its copy on the lowest face, in every tile that holds a copy, so faces
/// meet bit for bit after a stroke.
fn stitch(set: &mut TileSet, comp: &mut Mut<TerrainTiles>, touched: &[((u32, u32), [usize; 4])]) {
    let Some(r) = set.spec.round else {
        return;
    };
    let verts = r.cells;
    // Per tile: the local rectangle its stitched vertices span.
    let mut spans: BTreeMap<(u32, u32), [usize; 4]> = BTreeMap::new();
    let tc = set.spec.tile_cells;
    for (tiles, rect) in touched {
        let f = (tiles.0 / r.n) as usize;
        let base = f as i64 * verts;
        let face_rect = [
            rect[0] as i64 - base,
            rect[1] as i64,
            rect[2] as i64 - base,
            rect[3] as i64,
        ];
        for (copies, count) in crate::round::edge_vertices(&r, f, face_rect) {
            let copies = &copies[..count];
            let Some(&(cf, ci, cj)) = copies.iter().min_by_key(|c| c.0) else {
                continue;
            };
            let Some((h, w)) = face_vertex_tiles(&set.spec, &r, cf, ci, cj)
                .into_iter()
                .find_map(|(k, v)| set.tiles.get(&k).map(|t| (t.grid.heights[v], t.grid.weights[v])))
            else {
                continue;
            };
            for &(f2, i2, j2) in copies {
                for (k, v) in face_vertex_tiles(&set.spec, &r, f2, i2, j2) {
                    let Some(tile) = set.tiles.get_mut(&k) else {
                        continue;
                    };
                    if tile.grid.heights[v] == h && tile.grid.weights[v] == w {
                        continue;
                    }
                    tile.grid.heights[v] = h;
                    tile.grid.weights[v] = w;
                    let (lx, lz) = (v % (tc + 1), v / (tc + 1));
                    let e = spans.entry(k).or_insert([lx, lz, lx, lz]);
                    *e = [e[0].min(lx), e[1].min(lz), e[2].max(lx), e[3].max(lz)];
                }
            }
        }
    }
    for (k, [x0, z0, x1, z1]) in spans {
        if let Some(tile) = set.tiles.get_mut(&k) {
            sync_tile(comp, tile, k, crate::grid::Touched { x0, z0, x1, z1 });
        }
    }
}

fn edit_in(world: &mut World, tw: &mut TerrainWorld, id: u64, e: &GroundEdit) -> Result<usize, String> {
    let Some(set) = tw.tiles.get_mut(&id) else {
        return Err(format!("tiled terrain {id} could not be built"));
    };
    if !(e.x.is_finite() && e.z.is_finite() && e.radius.is_finite()) {
        return Err("the position and radius must be finite numbers".into());
    }
    let cx = to_mm(e.x) - set.origin_mm[0];
    let cz = to_mm(e.z) - set.origin_mm[2];
    let radius = to_mm(e.radius);
    if radius < 1 {
        return Err("the radius must be at least 1 mm".into());
    }
    // Refused before any stroke, so no face or tile is changed by half an edit.
    if radius > crate::grid::MAX_RADIUS_MM {
        return Err(format!(
            "the radius must be at most {} km",
            crate::grid::MAX_RADIUS_MM / 1_000_000
        ));
    }
    let strokes = strokes_of(&set.spec, cx, cz, radius);
    if strokes.is_empty() {
        return Ok(0);
    }
    for s in &strokes {
        check_loaded(set, s)?;
    }
    let Some(mut comp) = world.get_mut::<TerrainTiles>(set.entity) else {
        return Err("the tiled terrain's entity is gone".into());
    };
    let mut changed = 0;
    let mut touched = Vec::new();
    for s in &strokes {
        let (n, rect) = apply(set, &mut comp, e, s, radius)?;
        changed += n;
        if let Some(rect) = rect {
            touched.push((s.tiles, rect));
        }
    }
    stitch(set, &mut comp, &touched);
    let c = set.spec.cell_mm;
    for (_, [rx0, rz0, rx1, rz1]) in touched {
        tw.changed.push(GroundRect {
            x_mm: set.origin_mm[0] + rx0 as i64 * c,
            z_mm: set.origin_mm[2] + rz0 as i64 * c,
            width_mm: (rx1 - rx0) as i64 * c,
            depth_mm: (rz1 - rz0) as i64 * c,
        });
    }
    Ok(changed)
}

/// On a round world, whether a ground read's rectangle spans more than one face (refused
/// with `terrain.crosses_face`: the reader asks each face). False on flat ground.
/// The face side in mm of the round tile set, if the ground has one (the strip starts at X 0:
/// round tiles stand at the planet's centre).
pub(crate) fn round_face_mm(tw: &TerrainWorld) -> Option<i64> {
    tw.tiles.values().find_map(|set| {
        set.spec
            .round
            .as_ref()
            .map(|r| i64::from(r.n) * set.spec.tile_mm())
    })
}

pub(crate) fn crosses_face(tw: &TerrainWorld, read: &engine_core::ground::GroundRead) -> bool {
    tw.tiles.values().any(|set| {
        let Some(r) = &set.spec.round else {
            return false;
        };
        let face_mm = i64::from(r.n) * set.spec.tile_mm();
        let x0 = read.x_mm - set.origin_mm[0];
        let x1 = x0 + read.cell_mm.max(1) * read.columns as i64 - 1;
        x0.div_euclid(face_mm) != x1.div_euclid(face_mm) && x1 >= 0 && x0 < 6 * face_mm
    })
}

/// Loads, outside the fixed step, the tiles a stroke at `(x, z)` with `radius` reaches, so a
/// tool editing a scene file can sculpt a world that follows cells. Returns the tiles it
/// loaded. A running game never needs this: its tiles follow its cells.
pub fn load_around(world: &mut World, entity: Entity, x: f64, z: f64, radius: f64) -> Result<usize, String> {
    let id = world
        .get::<SceneId>(entity)
        .map(|s| s.0)
        .ok_or("the entity has no scene id")?;
    let errors = crate::refresh(world);
    if let Some(d) = errors.into_iter().find(|d| d.entity == Some(id)) {
        return Err(d.message);
    }
    let Some(mut tw) = world.remove_resource::<TerrainWorld>() else {
        return Err("the terrain module is not running".into());
    };
    let wanted = tw.tiles.get(&id).map(|set| {
        let (cx, cz) = (to_mm(x) - set.origin_mm[0], to_mm(z) - set.origin_mm[2]);
        let tc = set.spec.tile_cells;
        let mut out: BTreeSet<(u32, u32)> = set.tiles.keys().copied().collect();
        for s in strokes_of(&set.spec, cx, cz, to_mm(radius).max(1)) {
            let [x0, z0, x1, z1] = s.win;
            for tz in tiles_along(z0, z1, tc, set.spec.tiles_z) {
                for tx in tiles_in(x0, x1, tc, s.tiles) {
                    out.insert((tx, tz));
                }
            }
        }
        out
    });
    let before = tw.tiles.get(&id).map_or(0, |s| s.tiles.len());
    let mut report = Report::default();
    if let Some(wanted) = wanted {
        load_unload(world, &mut tw, id, &wanted, false, usize::MAX, &mut report);
    }
    let after = tw.tiles.get(&id).map_or(0, |s| s.tiles.len());
    world.insert_resource(tw);
    match report.errors.into_iter().next() {
        Some(d) => Err(d.message),
        None => Ok(after - before),
    }
}

/// What was built for the tiled terrain with scene id `id`.
pub fn info(world: &World, id: u64) -> Option<TilesInfo> {
    let tw = world.get_resource::<TerrainWorld>()?;
    let set = tw.tiles.get(&id)?;
    let edited = world
        .get::<TerrainTiles>(set.entity)
        .map_or(0, |t| t.edited.len());
    let lo = set
        .tiles
        .values()
        .filter_map(|t| t.grid.heights.iter().min())
        .min()
        .copied();
    let hi = set
        .tiles
        .values()
        .filter_map(|t| t.grid.heights.iter().max())
        .max()
        .copied();
    let m = |h: Option<u16>| {
        h.map_or(0.0, |h| {
            (i64::from(h) * set.spec.step_mm + set.origin_mm[1]) as f64 / 1000.0
        })
    };
    let loaded_per_face = set.spec.round.map(|r| {
        let mut per = [0usize; 6];
        for k in set.tiles.keys() {
            per[((k.0 / r.n) as usize).min(5)] += 1;
        }
        per
    });
    let coarse_tiles = set.coarse.lock().map_or(0, |c| c.map.len());
    Some(TilesInfo {
        coarse_tiles,
        coarse_max: MAX_COARSE,
        low_m: m(lo),
        high_m: m(hi),
        loaded_per_face,
        tiles_x: set.spec.tiles_x,
        tiles_z: set.spec.tiles_z,
        tile_m: set.spec.tile_mm() as f64 / 1000.0,
        loaded: set.tiles.len(),
        edited_tiles: edited,
        bodies: set.tiles.values().map(|t| t.bodies.len()).sum(),
        waiting_meshes: set.queue.len(),
        tiles: set
            .tiles
            .iter()
            .take(64)
            .map(|(k, t)| TileInfo {
                x: k.0,
                z: k.1,
                version: t.edits,
                hash: format!("{:016x}", tile_hash(&t.grid)),
            })
            .collect(),
    })
}

/// FNV-1a over a tile's heights and weights: its content hash.
fn tile_hash(g: &Grid) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: u8| {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for v in &g.heights {
        let [a, b] = v.to_le_bytes();
        eat(a);
        eat(b);
    }
    for w in &g.weights {
        for b in w {
            eat(*b);
        }
    }
    h
}

/// The bytes of loaded tile `(x, z)` in the tile file format: what a save, an unload and a
/// load must give back.
pub fn tile_bytes(world: &World, id: u64, x: u32, z: u32) -> Option<Vec<u8>> {
    let set = world.get_resource::<TerrainWorld>()?.tiles.get(&id)?;
    let t = set.tiles.get(&(x, z))?;
    Some(encode_tile(
        set.spec.tile_cells + 1,
        &t.grid.heights,
        &t.grid.weights,
    ))
}

/// The bulk draw hook's part for tiled terrains: one copy per drawn chunk of every loaded
/// tile, at the detail level its distance from the eye asks for (rings of falling detail
/// round the view, the same rings across tiles).
pub(crate) fn draw(world: &World, tw: &TerrainWorld, ctx: &BulkDrawContext, out: &mut Vec<BulkDraw>) {
    for set in tw.tiles.values() {
        if set.off || world.get::<Hidden>(set.entity).is_some() {
            continue;
        }
        let nc = set.spec.chunks();
        let cell = set.spec.cell_mm as f64 / 1000.0;
        let side = (cell * CHUNK as f64) as f32;
        let s = set.spec.tile_mm() as f64 / 1000.0;
        for (k, tile) in &set.tiles {
            for (c, names) in tile.names.iter().enumerate() {
                if !tile.drawn[c] {
                    continue;
                }
                let (corner, w, d) = mesh::chunk_span(&tile.grid, c % nc, c / nc);
                if let Some(r) = &set.spec.round {
                    out.push(round_draw(r, &set.spec, *k, c, w, side, ctx, names, &set.shader));
                    continue;
                }
                let at = [
                    (f64::from(set.origin[0]) + f64::from(k.0) * s + f64::from(corner[0])) as f32,
                    set.origin[1],
                    (f64::from(set.origin[2]) + f64::from(k.1) * s + f64::from(corner[1])) as f32,
                ];
                let level = match ctx.eye {
                    Some(eye) => {
                        let mid = [
                            at[0] + (w as f64 * cell * 0.5) as f32,
                            at[2] + (d as f64 * cell * 0.5) as f32,
                        ];
                        let (dx, dz) = (eye[0] - mid[0], eye[2] - mid[1]);
                        crate::level_for((dx * dx + dz * dz).sqrt(), side)
                    }
                    None => 0,
                };
                out.push(BulkDraw {
                    asset: names[level].to_string(),
                    material: None,
                    transforms: vec![[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, at[0], at[1], at[2]]],
                    shader: Some(set.shader.clone()), // the frame owns its draws
                    palettes: Vec::new(),
                    values: Vec::new(),
                    no_shadows: false,
                });
            }
        }
    }
}

/// One chunk's draw on a round world: placed at its anchor, its detail level from the eye's
/// straight-line distance to the chunk's middle on the sphere.
#[allow(clippy::too_many_arguments)]
fn round_draw(
    r: &crate::round::Round,
    spec: &Spec,
    k: (u32, u32),
    c: usize,
    w: usize,
    side: f32,
    ctx: &BulkDrawContext,
    names: &[Arc<str>; mesh::LEVELS],
    shader: &ShaderMaterial,
) -> BulkDraw {
    let nc = spec.chunks();
    let at = r.chunk_anchor(k, spec.tile_cells, c % nc, c / nc);
    let level = match ctx.eye {
        Some(eye) => {
            let (f, i0, j0) = r.tile_origin(k, spec.tile_cells);
            let half = w as f64 * 0.5;
            let mid = r.sphere.point_at(
                f,
                ((i0 + ((c % nc) * CHUNK) as i64) as f64 + half) * r.cell_m,
                ((j0 + ((c / nc) * CHUNK) as i64) as f64 + half) * r.cell_m,
                0.0,
            );
            let d2: f64 = (0..3).map(|i| (f64::from(eye[i]) - mid[i]).powi(2)).sum();
            crate::level_for(libm::sqrt(d2) as f32, side)
        }
        None => 0,
    };
    let at = at.map(|v| v as f32);
    BulkDraw {
        asset: names[level].to_string(),
        material: None,
        transforms: vec![[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, at[0], at[1], at[2]]],
        shader: Some(shader.clone()), // the frame owns its draws
        palettes: Vec::new(),
        values: Vec::new(),
        no_shadows: false,
    }
}

/// Pushes tile loads and unloads into the event log (`terrain_tile_loaded`,
/// `terrain_tile_unloaded`, with the tile's column and row).
pub(crate) fn log_moves(world: &mut World, moves: &[Move]) {
    if moves.is_empty() {
        return;
    }
    let tick = world
        .get_resource::<engine_core::builtin::SimClock>()
        .map_or(0, |c| c.tick);
    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
        for (id, on, k) in moves {
            let name = if *on {
                "terrain_tile_loaded"
            } else {
                "terrain_tile_unloaded"
            };
            log.push(
                tick,
                name,
                Some(*id),
                None,
                serde_json::json!({ "x": k.0, "z": k.1 }),
            );
        }
    }
}

/// The terrain module's part functions: each edited tile's strings are the part
/// `<entity>_<x>_<z>`, so a save after one dig writes one tile (decision 0376).
pub const PARTS: PartFns = PartFns {
    name: "terrain",
    split,
    join,
};

fn part_key(id: u64, tile: &Value) -> Option<String> {
    let x = tile.get("x")?.as_u64()?;
    let z = tile.get("z")?.as_u64()?;
    Some(format!("{id}_{x}_{z}"))
}

fn edited_lists(scene: &mut Scene) -> impl Iterator<Item = (u64, &mut Vec<Value>)> {
    scene.entities.iter_mut().filter_map(|e| {
        let list = e
            .components
            .get_mut("TerrainTiles")?
            .get_mut("edited")?
            .as_array_mut()?;
        Some((e.id, list))
    })
}

/// Moves each edited tile's strings into a part, leaving an empty list in the scene.
fn split(scene: &mut Scene, out: &mut Vec<Part>) {
    for (id, list) in edited_lists(scene) {
        for tile in list.iter_mut() {
            let Some(key) = part_key(id, tile) else {
                continue;
            };
            let Some(Value::Array(blocks)) = tile.get_mut("blocks") else {
                continue;
            };
            if blocks.is_empty() {
                continue;
            }
            let mut bytes = Vec::new();
            for b in blocks.iter() {
                if let Some(s) = b.as_str() {
                    if !bytes.is_empty() {
                        bytes.push(b'\n');
                    }
                    bytes.extend_from_slice(s.as_bytes());
                }
            }
            blocks.clear();
            out.push(Part {
                key,
                version: 0,
                bytes,
            });
        }
    }
}

/// Puts each part's strings back into its tile. Edit strings have no version of their own:
/// they are the same at every save version.
fn join(scene: &mut Scene, parts: Vec<Part>, _migrate: &PartMigrate) -> engine_core::Result<()> {
    // The map's key is a copy of the part's short key; the bytes move, never copied.
    let mut by_key: BTreeMap<String, Part> = parts.into_iter().map(|p| (p.key.clone(), p)).collect();
    for (id, list) in edited_lists(scene) {
        for tile in list.iter_mut() {
            let Some(k) = part_key(id, tile) else {
                continue;
            };
            let Some(part) = by_key.remove(&k) else {
                continue;
            };
            let text = String::from_utf8(part.bytes)
                .map_err(|_| Diagnostic::error(codes::PART, format!("terrain part `{k}` is not UTF-8")))?;
            let blocks: Vec<Value> = text.split('\n').map(|s| Value::String(s.to_owned())).collect();
            if let Some(slot) = tile.get_mut("blocks") {
                *slot = Value::Array(blocks);
            }
        }
    }
    if let Some(k) = by_key.keys().next() {
        return Err(Diagnostic::error(
            codes::PART,
            format!("terrain part `{k}` names no edited tile in the save"),
        )
        .fix("the save is damaged; load its backup or another slot")
        .into());
    }
    Ok(())
}

/// Most tile grids [`FarGround`] keeps at once; older ones are dropped and rebuilt if asked
/// again, so a bake of any world size holds a bounded amount.
pub const FAR_TILES_KEPT: usize = 64;

/// Ground heights and colours read from a tiled terrain's own data (its tile files, else its
/// recipe or noise, with the edits the component holds), without loading it into a world:
/// what far stand-ins (WLD-13, decision 0448) are baked from. Presentation only.
///
/// Ownership: the sampler owns its checked settings and up to [`FAR_TILES_KEPT`] tile grids
/// (heap arrays of `u16` and `[u8; 4]`), dropped oldest first.
pub struct FarGround {
    spec: Spec,
    origin_mm: [i64; 3],
    colours: Vec<[f32; 4]>,
    edited: BTreeMap<(u32, u32), Vec<String>>,
    kept: BTreeMap<(u32, u32), Grid>,
    order: std::collections::VecDeque<(u32, u32)>,
}

impl FarGround {
    /// A sampler for the tiles `t` of an entity at `p`, in a scene whose folder is `dir`.
    /// `recipe` is the text of the entity's `WorldRecipe` file, when it has one. `rw`: the
    /// entity's `RoundWorld`, whose ground is read per face with [`FarGround::on_face`].
    pub fn new(
        t: &TerrainTiles,
        p: [f32; 3],
        dir: &Path,
        recipe: Option<&str>,
        rw: Option<&engine_core::round::RoundWorld>,
    ) -> Result<FarGround, String> {
        let prepared = match recipe {
            Some(text) => Some(Arc::new(crate::recipe::Prepared::new(
                text,
                &engine_jobs::Jobs::shared(),
            )?)),
            None => None,
        };
        let spec = check(t, 0, dir, rw, p, prepared)?;
        let colours = (0..MAX_LAYERS)
            .map(|i| {
                t.layers
                    .get(i)
                    .map_or([1.0; 4], |l| [l.color.r, l.color.g, l.color.b, 1.0])
            })
            .collect();
        Ok(FarGround {
            spec,
            origin_mm: p.map(|v| to_mm(f64::from(v))),
            colours,
            edited: t
                .edited
                .iter()
                .map(|e| ((e.x, e.z), e.blocks.clone())) // copied once: the sampler outlives the borrow
                .collect(),
            kept: BTreeMap::new(),
            order: std::collections::VecDeque::new(),
        })
    }

    /// Ground at world point (x, z) in metres: height in metres and the layer colours mixed by
    /// weight (linear RGBA). `None` off the terrain or when its tile cannot be read.
    pub fn sample(&mut self, x: f64, z: f64) -> Option<(f32, [f32; 4])> {
        let tile = self.spec.tile_mm();
        let (px, pz) = (to_mm(x) - self.origin_mm[0], to_mm(z) - self.origin_mm[2]);
        let (w, d) = (
            i64::from(self.spec.tiles_x) * tile,
            i64::from(self.spec.tiles_z) * tile,
        );
        if px < 0 || pz < 0 || px > w || pz > d {
            return None;
        }
        let key = (
            (px / tile).min(i64::from(self.spec.tiles_x) - 1) as u32,
            (pz / tile).min(i64::from(self.spec.tiles_z) - 1) as u32,
        );
        self.in_tile(key, px - i64::from(key.0) * tile, pz - i64::from(key.1) * tile)
    }

    /// Round world (decision 0756): height above the sphere and colour at face `face`, at
    /// `(u, v)` as fractions of the face's side. A point on the face's high edge is read from
    /// that face's last tile, never from the next face in the strip. `None` on flat ground.
    pub fn on_face(&mut self, face: usize, u: f64, v: f64) -> Option<(f32, [f32; 4])> {
        let r = self.spec.round?;
        if face >= engine_core::round::FACES || !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
            return None;
        }
        let tile = self.spec.tile_mm();
        let n = i64::from(r.n);
        let side = n * tile;
        let (s, t) = ((u * side as f64).round() as i64, (v * side as f64).round() as i64);
        let (kx, kz) = ((s / tile).min(n - 1), (t / tile).min(n - 1));
        let key = ((face as i64 * n + kx) as u32, kz as u32);
        self.in_tile(key, s - kx * tile, t - kz * tile)
    }

    /// Ground at `(lx, lz)` millimetres inside tile `key`.
    fn in_tile(&mut self, key: (u32, u32), lx: i64, lz: i64) -> Option<(f32, [f32; 4])> {
        if !self.kept.contains_key(&key) {
            let edits = self.edited.get(&key).map_or(&[][..], Vec::as_slice);
            let (grid, _) = tile_grid(&self.spec, key, edits).ok()?;
            if self.order.len() >= FAR_TILES_KEPT
                && let Some(old) = self.order.pop_front()
            {
                self.kept.remove(&old);
            }
            self.kept.insert(key, grid);
            self.order.push_back(key);
        }
        let grid = self.kept.get(&key)?;
        let h = grid.mm_at(lx, lz)? + self.origin_mm[1];
        let wt = grid.weights_at(lx, lz)?;
        let mut c = [0.0f32; 4];
        for (k, weight) in wt.iter().enumerate() {
            let f = f32::from(*weight) / 255.0;
            for (ci, v) in c.iter_mut().enumerate() {
                *v += f * self.colours[k][ci];
            }
        }
        c[3] = 1.0;
        Some(((h as f64 / 1000.0) as f32, c))
    }

    /// The terrain's extent on the XZ plane in metres: (min x, min z, max x, max z).
    pub fn extent(&self) -> [f64; 4] {
        let tile = self.spec.tile_mm() as f64 / 1000.0;
        let (x0, z0) = (
            self.origin_mm[0] as f64 / 1000.0,
            self.origin_mm[2] as f64 / 1000.0,
        );
        [
            x0,
            z0,
            x0 + f64::from(self.spec.tiles_x) * tile,
            z0 + f64::from(self.spec.tiles_z) * tile,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(tiles: u32, tc: usize) -> Spec {
        Spec {
            tiles_x: tiles,
            tiles_z: tiles,
            tile_cells: tc,
            cell_mm: 1000,
            step_mm: 10,
            noise: TerrainNoise {
                kind: 1,
                seed: 3,
                wavelength_m: 50.0,
                amplitude_m: 8.0,
                octaves: 3,
            },
            folder: None,
            follow: true,
            round: None,
            recipe: None,
        }
    }

    #[test]
    fn tile_files_round_trip_and_are_checked() {
        let h: Vec<u16> = (0..9).map(|i| i * 100).collect();
        let w = vec![[255, 0, 0, 0]; 9];
        let bytes = encode_tile(3, &h, &w);
        assert_eq!(bytes.len(), 12 + 9 * 6);
        let (h2, w2) = decode_tile(&bytes, 3).unwrap();
        assert_eq!((h2, w2), (h, w));
        assert!(decode_tile(&bytes, 4).is_err());
        assert!(decode_tile(&bytes[..20], 3).is_err());
        assert!(decode_tile(b"NOTILE000000", 3).is_err());
    }

    #[test]
    fn neighbouring_noise_tiles_share_their_border() {
        let s = spec(2, 64);
        let a = noise_heights(&s, 0, 0);
        let b = noise_heights(&s, 1, 0);
        let side = 65;
        for z in 0..side {
            assert_eq!(a[z * side + 64], b[z * side]);
        }
        assert!(a.iter().any(|&h| h != a[0]));
    }

    #[test]
    fn windows_and_tiles_along_an_axis() {
        let s = spec(4, 64);
        // A stroke of 3 m at 64 m: vertices 60 to 68 plus a margin.
        assert_eq!(window(&s, 64_000, 10_000, 3000), Some([60, 6, 68, 14]));
        assert_eq!(tiles_along(60, 68, 64, 4), 0..=1);
        assert_eq!(tiles_along(64, 64, 64, 4), 0..=1);
        assert_eq!(tiles_along(65, 70, 64, 4), 1..=1);
        assert_eq!(tiles_along(0, 3, 64, 4), 0..=0);
        assert_eq!(tiles_along(250, 256, 64, 4), 3..=3);
        assert_eq!(window(&s, -50_000, 0, 1000), None);
    }
}
