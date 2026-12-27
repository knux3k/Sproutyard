//! Grid maps in 3D (decisions 0436 and 0437, package WLD-7): a dungeon, a set of rooms or a
//! block world as one entity.
//!
//! - [`GridMap`] holds the level as text in the tile map's format: one character per cell,
//!   rows of text per layer, layers stacked upward. Its palette maps a character to a model
//!   or a prefab, a quarter turn, an offset and a size, and says whether the cell is solid.
//!   A 64 x 64 x 4 level is about 17 KB of scene text, and an edit names only its cells.
//! - Drawing: each chunk (every layer of a 16 x 16 column block) is turned into one bulk draw
//!   per model part (decision 0437), built when its cells change and handed to every frame.
//!   A `block` cell boxed in on all six sides by other `block` cells is not drawn.
//! - Collision: the solid cells of a chunk are merged into as few boxes as a greedy cover
//!   finds, each a fixed physics game body (decision 0311) whose key names the map, the chunk
//!   and the box. A solid cell collides as its whole cell, whatever its model looks like.
//! - Edits: the `gridmap_set`, `gridmap_fill` and `gridmap_get` operations and [`set_cell`]
//!   from Rust. Before the next physics step only the chunks whose cells changed are rebuilt
//!   (and, for drawing, the chunks beside a changed border cell).
//!
//! The component is scene data (saved, restored, in the state hash). What is built from it
//! (copies and game bodies) is derived; the module snapshot records which game bodies exist so
//! a restore removes exactly those.
//!
//! Ownership: rows live only in the component. The module's [`GridWorld`] resource owns the
//! built bulk draws per chunk and the body keys per chunk; the draw hook copies a chunk's
//! draws into the frame, which owns them from then on.

use crate::Fnv;
use crate::grid_build::{self, Affine, Lookup, Size};
use bevy_ecs::change_detection::Tick;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::active::Off;
use engine_core::module::{EventLog, PhysicsPlane};
use engine_core::prefab::PrefabCache;
use engine_core::scene::SceneId;
use engine_core::spatial::{
    BulkDraw, BulkDrawContext, BulkDrawHooks, Color, Hidden, Material, Transform, Vec3,
};
use engine_core::{Diagnostic, Errors, Module, Registry, Result};
use engine_physics::components::{BodyKind, ColliderShape};
use engine_physics::{GameBody, Physics};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Stable error codes.
pub mod codes {
    /// A grid map's fields are malformed (layers of different sizes, a bad palette entry, a
    /// prefab the scene does not load...).
    pub const MAP: &str = "gridmap.map";
    /// The module snapshot cannot be read.
    pub const SNAPSHOT: &str = "gridmap.snapshot";
}

/// Game body keys of grid maps have this bit set and bits 61 to 63 clear, so they never meet
/// the keys of tile maps (63), terrain (62) or scatters (61). Bits 36..60 hold the map's
/// scene id, 16..36 the chunk, 0..16 the box number.
pub const KEY_BIT: u64 = 1 << 60;
/// Maps whose scene id is at or above this get no colliders (it would not fit the key).
pub const MAX_COLLIDER_ID: u64 = 1 << 24;

/// A grid level on one entity. Cell (column 0, layer 0, row 0) has its lowest corner at the
/// entity's position; columns go along local +X, layers along +Y and rows along +Z, each
/// cell `cell_size` world units. Seen from above with -Z up the screen, the rows read as
/// written: row 0 is the far edge.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct GridMap {
    /// One cell in world units: x across columns, y per layer, z along rows.
    pub cell_size: Vec3,
    /// What each character means. Characters not listed are empty cells ('.' or ' ' by
    /// habit).
    pub palette: Vec<GridKind>,
    /// Layers bottom first, all the same size.
    pub layers: Vec<GridLayer>,
}

/// One palette entry: a character and what stands in its cells.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct GridKind {
    /// One printable ASCII character other than space.
    pub symbol: String,
    /// A model asset (as `Model.asset`: `primitive:cube`, a glTF path, `mesh:<name>`), or
    /// empty.
    pub model: String,
    /// A prefab file the scene's `PrefabSet` lists, or empty: every part of it with a `Model`
    /// is drawn, placed as in the file. Its colliders, scripts and other components are not
    /// used; `solid` decides how the cell collides.
    pub prefab: String,
    /// Quarter turns about +Y, 0 to 3, counter-clockwise seen from above.
    pub turn: u32,
    /// The cell collides as a whole box of `cell_size`. Neighbouring solid cells are merged.
    pub solid: bool,
    /// The model fills its cell: a copy with `block` cells on all six sides is not drawn.
    pub block: bool,
    /// Moves the model from the cell's centre, in the turned frame, in world units.
    pub offset: Vec3,
    /// Sizes the model; 1, 1, 1 is its own size.
    pub scale: Vec3,
    /// Linear colour for every copy (roughness 0.85, not metallic), replacing the model's own
    /// material. White keeps the model's own look, textures included.
    pub color: Color,
}

/// One layer of cells: rows of text, row 0 first.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct GridLayer {
    pub rows: Vec<String>,
}

pub struct GridMapModule;

/// What the module built from the grid maps. Not simulation state.
#[derive(Resource, Default)]
pub struct GridWorld {
    maps: BTreeMap<u64, MapState>,
    /// Built per (map, chunk): the chunk's bulk draws.
    draws: BTreeMap<ChunkKey, DrawChunk>,
    /// Built per (map, chunk): game bodies. Saved in snapshots.
    bodies: BTreeMap<ChunkKey, BodyChunk>,
    /// The change tick of the last refresh: maps changed after it are checked again.
    last: Option<Tick>,
    /// Chunks built so far: draws, then bodies (for tests and budgets).
    rebuilds: [u64; 2],
}

/// Map scene id, chunk index (row-major over the map's chunks).
type ChunkKey = (u64, u16);

struct MapState {
    /// Everything but the rows, as a hash: a change rebuilds every chunk of the map.
    look: u64,
    error: Option<String>,
    /// The parts each palette entry draws, by palette index.
    parts: Vec<Vec<Part>>,
}

/// One model drawn for a palette entry: the asset, its material and where it sits in the
/// cell (the entry's turn, offset and size, then its place in a prefab).
#[derive(Debug, Clone, PartialEq)]
struct Part {
    asset: String,
    material: Option<Material>,
    local: Affine,
}

struct DrawChunk {
    hash: u64,
    look: u64,
    entity: Entity,
    copies: usize,
    draws: Vec<BulkDraw>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct BodyChunk {
    hash: u64,
    look: u64,
    keys: Vec<u64>,
}

/// Counts of what a grid map holds after the last refresh (for operations and tests).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct GridInfo {
    pub width: usize,
    pub depth: usize,
    pub layers: usize,
    /// Chunks with at least one copy.
    pub chunks: usize,
    /// Copies drawn (boxed-in blocks left out).
    pub copies: usize,
    /// Bulk draws handed to a frame.
    pub draws: usize,
    /// Fixed boxes made from solid cells.
    pub boxes: usize,
    /// The map's problem, when it is not built.
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    bodies: Vec<(ChunkKey, BodyChunk)>,
}

impl Module for GridMapModule {
    fn name(&self) -> &'static str {
        "gridmap"
    }

    fn register(&self, r: &mut Registry) {
        r.register_component::<GridMap>();
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        // Logic runs after scripts and before physics: cells set this tick collide this tick.
        schedule.add_systems(gridmap_tick.in_set(engine_core::sets::LogicSet::GridMap));
    }

    /// A map that cannot be built is refused when the world is built (decision 0351).
    fn reload_on_edit(&self) -> &'static [&'static str] {
        &["GridMap"]
    }

    fn init(&self, world: &mut World) -> Result<()> {
        world.remove_resource::<GridWorld>();
        let any = world
            .try_query::<&GridMap>()
            .is_some_and(|mut q| q.iter(world).next().is_some());
        if !any {
            return Ok(());
        }
        let errors = refresh(world);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Errors(errors))
        }
    }

    fn save(&self, world: &World) -> Option<Vec<u8>> {
        let gw = world.get_resource::<GridWorld>()?;
        let saved = Saved {
            bodies: gw.bodies.iter().map(|(k, b)| (*k, b.clone())).collect(),
        };
        postcard::to_allocvec(&saved).ok()
    }

    /// The physics snapshot already holds the bodies as they were; take their keys so the
    /// next refresh removes exactly those when a chunk differs.
    fn load(&self, world: &mut World, bytes: &[u8]) -> Result<()> {
        let saved: Saved = postcard::from_bytes(bytes).map_err(|e| {
            Errors::from(Diagnostic::error(
                codes::SNAPSHOT,
                format!("cannot restore grid map state: {e}"),
            ))
        })?;
        let mut gw = world.remove_resource::<GridWorld>().unwrap_or_default();
        gw.bodies = saved.bodies.into_iter().collect();
        // Compare every map with what was saved at the next refresh.
        gw.last = None;
        world.insert_resource(gw);
        Ok(())
    }
}

/// `present` is kept by the system between ticks: building a query each tick allocates its
/// archetype lists in every scene, grid map or not.
fn gridmap_tick(world: &mut World, present: &mut QueryState<(), With<GridMap>>) {
    if world.contains_resource::<GridWorld>() || present.iter(world).next().is_some() {
        let errors = refresh(world);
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
                    "gridmap_error",
                    d.entity,
                    None,
                    serde_json::json!({ "code": d.code, "message": d.message }),
                );
            }
        }
    }
}

/// A map as the refresh reads it: entity, scene id, map, placement, switched off.
type MapRow<'w> = (Entity, u64, &'w GridMap, Transform, bool);

/// Brings drawing and colliders up to date with every grid map: chunks whose cells or whose
/// map's other fields changed are rebuilt, maps that are gone or switched off lose theirs.
/// Called by the module every tick (Stage::Logic) and after a load; cheap when nothing
/// changed (one change-tick check per map). Returns a diagnostic per map that cannot be
/// built (it is then not drawn and has no colliders).
pub fn refresh(world: &mut World) -> Vec<Diagnostic> {
    if !world.contains_resource::<GridWorld>() {
        BulkDrawHooks::add(world, draw);
        world.insert_resource(GridWorld::default());
    }
    let Some(mut gw) = world.remove_resource::<GridWorld>() else {
        return Vec::new();
    };
    let this_run = world.read_change_tick();
    let physics = world.contains_resource::<Physics>();
    let two_d = world.get_resource::<PhysicsPlane>().is_some_and(|p| p.two_d);
    let mut errors = Vec::new();
    // Phase 1, reading the world: what each changed map should have now.
    let mut seen: Vec<u64> = Vec::new();
    let mut adds: Vec<(u64, GameBody)> = Vec::new();
    let mut removes: Vec<u64> = Vec::new();
    let mut q = world.query::<(Entity, &SceneId, &GridMap, Option<&Transform>, Has<Off>)>();
    let mut maps: Vec<MapRow> = q
        .iter(world)
        .map(|(e, id, m, t, off)| (e, id.0, m, t.copied().unwrap_or_default(), off))
        .collect();
    maps.sort_by_key(|m| m.1);
    let prefabs = world.get_resource::<PrefabCache>();
    for (e, id, map, t, off) in maps {
        seen.push(id);
        let changed = match gw.last {
            None => true,
            Some(last) => world
                .entity(e)
                .get_change_ticks::<GridMap>()
                .is_none_or(|c| c.is_changed(last, this_run)),
        };
        let look = look_hash(map, &t, off, two_d);
        let known = gw.maps.get(&id).map(|s| s.look);
        if !changed && known == Some(look) {
            continue;
        }
        let built = grid_build::check(map).and_then(|size| {
            let parts = if known == Some(look) {
                gw.maps.get_mut(&id).map(|s| std::mem::take(&mut s.parts))
            } else {
                None
            };
            let parts = match parts {
                Some(p) => p,
                None => palette_parts(map, prefabs)?,
            };
            let colliders = physics && !two_d && id < MAX_COLLIDER_ID;
            let work = build_map(&mut gw, e, id, map, size, &t, off, colliders, look, &parts);
            Ok((work, parts))
        });
        match built {
            Ok((work, parts)) => {
                adds.extend(work.adds);
                removes.extend(work.removes);
                gw.maps.insert(
                    id,
                    MapState {
                        look,
                        error: None,
                        parts,
                    },
                );
            }
            Err(msg) => {
                // A broken map is drawn and collided as nothing until it is fixed.
                removes.extend(drop_map(&mut gw, id));
                gw.maps.insert(
                    id,
                    MapState {
                        look: 0,
                        error: Some(msg.clone()),
                        parts: Vec::new(),
                    },
                );
                errors.push(
                    Diagnostic::error(codes::MAP, msg)
                        .entity(id)
                        .component("GridMap")
                        .fix("`gridmap_get` shows the map; rows are text, one ASCII character per cell"),
                );
            }
        }
    }
    let gone: Vec<u64> = gw.maps.keys().filter(|id| !seen.contains(id)).copied().collect();
    for id in gone {
        gw.maps.remove(&id);
        removes.extend(drop_map(&mut gw, id));
    }
    // Bodies saved in a snapshot whose maps no longer exist.
    let stale: Vec<ChunkKey> = gw
        .bodies
        .keys()
        .filter(|k| !gw.maps.contains_key(&k.0))
        .copied()
        .collect();
    for k in stale {
        if let Some(b) = gw.bodies.remove(&k) {
            removes.extend(b.keys);
        }
    }
    // Phase 2, writing: physics game bodies, removals first, both in key order.
    if physics {
        for key in removes {
            engine_physics::remove_body(world, key);
        }
        let list: Vec<(u64, &GameBody)> = adds.iter().map(|(key, body)| (*key, body)).collect();
        for r in engine_physics::add_bodies(world, &list) {
            if let Err(msg) = r {
                errors.push(Diagnostic::error(codes::MAP, msg).component("GridMap"));
            }
        }
    }
    gw.last = Some(world.increment_change_tick());
    world.insert_resource(gw);
    errors
}

struct Work {
    adds: Vec<(u64, GameBody)>,
    removes: Vec<u64>,
}

/// The parts each palette entry draws. A prefab must be in the scene's `PrefabSet` (read at
/// load); its entities with a `Model` are placed by their `ChildOf` offsets below the root.
fn palette_parts(
    map: &GridMap,
    prefabs: Option<&PrefabCache>,
) -> std::result::Result<Vec<Vec<Part>>, String> {
    let mut out = Vec::with_capacity(map.palette.len());
    for (i, k) in map.palette.iter().enumerate() {
        let local = grid_build::kind_local(k);
        let white = k.color.r == 1.0 && k.color.g == 1.0 && k.color.b == 1.0 && k.color.a == 1.0;
        let tint = (!white).then_some(Material {
            base_color: k.color,
            metallic: 0.0,
            roughness: 0.85,
        });
        let mut parts = Vec::new();
        if !k.model.is_empty() {
            parts.push(Part {
                asset: k.model.clone(),
                material: tint,
                local,
            });
        } else if !k.prefab.is_empty() {
            let file = prefabs.and_then(|c| c.get(&k.prefab)).ok_or_else(|| {
                format!(
                    "palette entry {i}: prefab `{}` is not in the scene's PrefabSet (add it there so it is read at load and packaged)",
                    k.prefab
                )
            })?;
            for (asset, material, at) in prefab_parts(&file.entities) {
                parts.push(Part {
                    asset,
                    material: tint.or(material),
                    local: grid_build::mul(&local, &at),
                });
            }
        }
        out.push(parts);
    }
    Ok(out)
}

/// The models of a resolved prefab (root first) and where each sits relative to the root:
/// through its `ChildOf` offsets, or, without a parent, its `Transform` less the root's
/// position. The root's own turn and size are not used: the cell places the root.
fn prefab_parts(entities: &[engine_core::scene::SceneEntity]) -> Vec<(String, Option<Material>, Affine)> {
    let root = entities.first().map(|e| e.id);
    let root_at = entities
        .first()
        .and_then(|e| e.components.get("Transform"))
        .and_then(|t| vec3(t.get("translation")))
        .unwrap_or([0.0; 3]);
    let place = |e: &engine_core::scene::SceneEntity| -> Affine {
        let mut at = grid_build::IDENTITY;
        let mut cur = e;
        // Parents are followed up to 16 levels; prefab files are checked for cycles at load.
        for _ in 0..16 {
            if Some(cur.id) == root {
                return at;
            }
            match cur.components.get("ChildOf") {
                Some(c) => {
                    at = grid_build::mul(&trs(c), &at);
                    let parent = c.get("parent").and_then(Value::as_u64);
                    match entities.iter().find(|p| Some(p.id) == parent) {
                        Some(p) => cur = p,
                        None => return at,
                    }
                }
                None => {
                    let mut own = cur.components.get("Transform").map_or(grid_build::IDENTITY, trs);
                    for (o, r) in own[9..12].iter_mut().zip(root_at) {
                        *o -= r;
                    }
                    return grid_build::mul(&own, &at);
                }
            }
        }
        at
    };
    entities
        .iter()
        .filter_map(|e| {
            let asset = e.components.get("Model")?.get("asset")?.as_str()?.to_string();
            let material = e.components.get("Material").and_then(material);
            Some((asset, material, place(e)))
        })
        .collect()
}

fn num(v: Option<&Value>, key: &str) -> Option<f32> {
    v?.get(key)?.as_f64().map(|f| f as f32)
}

fn vec3(v: Option<&Value>) -> Option<[f32; 3]> {
    Some([num(v, "x")?, num(v, "y")?, num(v, "z")?])
}

/// Translation, rotation and scale fields of a `Transform` or `ChildOf` value.
fn trs(v: &Value) -> Affine {
    let t = vec3(v.get("translation")).unwrap_or([0.0; 3]);
    let r = v.get("rotation");
    let q = [num(r, "x"), num(r, "y"), num(r, "z"), num(r, "w")];
    let q = match q {
        [Some(x), Some(y), Some(z), Some(w)] => [x, y, z, w],
        _ => [0.0, 0.0, 0.0, 1.0],
    };
    let s = vec3(v.get("scale")).unwrap_or([1.0; 3]);
    grid_build::affine(t, q, s)
}

fn material(v: &Value) -> Option<Material> {
    let c = v.get("base_color");
    Some(Material {
        base_color: Color {
            r: num(c, "r")?,
            g: num(c, "g")?,
            b: num(c, "b")?,
            a: num(c, "a")?,
        },
        metallic: num(Some(v), "metallic")?,
        roughness: num(Some(v), "roughness")?,
    })
}

/// Rebuilds the chunks of one map that differ from what was built.
#[allow(clippy::too_many_arguments)]
fn build_map(
    gw: &mut GridWorld,
    entity: Entity,
    id: u64,
    map: &GridMap,
    size: Size,
    t: &Transform,
    off: bool,
    colliders: bool,
    look: u64,
    parts: &[Vec<Part>],
) -> Work {
    let mut work = Work {
        adds: Vec::new(),
        removes: Vec::new(),
    };
    if off {
        work.removes = drop_map(gw, id);
        return work;
    }
    let rotation = [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w];
    let scale = [t.scale.x, t.scale.y, t.scale.z];
    let translation = [t.translation.x, t.translation.y, t.translation.z];
    let at = grid_build::affine(translation, rotation, scale);
    let lookup = Lookup::new(&map.palette);
    // Only the part transforms are needed per copy; the parts' assets are read per chunk.
    let identity: Vec<Affine> = vec![grid_build::IDENTITY; map.palette.len()];
    let (nx, nz) = size.chunks();
    let count = nx * nz;
    // Chunks past the map's edge after it shrank.
    let range = (id, 0)..=(id, u16::MAX);
    let old: Vec<ChunkKey> = gw
        .draws
        .range(range.clone())
        .map(|(k, _)| *k)
        .filter(|k| k.1 as usize >= count)
        .collect();
    for k in old {
        gw.draws.remove(&k);
    }
    let old: Vec<ChunkKey> = gw
        .bodies
        .range(range)
        .map(|(k, _)| *k)
        .filter(|k| k.1 as usize >= count || !colliders)
        .collect();
    for k in old {
        if let Some(b) = gw.bodies.remove(&k) {
            work.removes.extend(b.keys);
        }
    }
    let cell = [map.cell_size.x, map.cell_size.y, map.cell_size.z];
    let abs_scale = scale.map(f32::abs);
    for cz in 0..nz {
        for cx in 0..nx {
            let chunk = cz * nx + cx;
            let key: ChunkKey = (id, chunk as u16);
            let hash = grid_build::chunk_hash(map, size, cx, cz, 0);
            // Hiding a boxed-in block reads the ring of cells round the chunk.
            let ring = grid_build::chunk_hash(map, size, cx, cz, 1);
            match gw.draws.get_mut(&key) {
                Some(d) if d.hash == ring && d.look == look => d.entity = entity,
                _ => {
                    let copies = grid_build::chunk_copies(map, &lookup, size, &at, &identity, cx, cz);
                    let draws = chunk_draws(parts, &copies);
                    gw.rebuilds[0] += 1;
                    gw.draws.insert(
                        key,
                        DrawChunk {
                            hash: ring,
                            look,
                            entity,
                            copies: copies.len(),
                            draws,
                        },
                    );
                }
            }
            if !colliders
                || gw
                    .bodies
                    .get(&key)
                    .is_some_and(|b| b.hash == hash && b.look == look)
            {
                continue;
            }
            if let Some(old) = gw.bodies.remove(&key) {
                work.removes.extend(old.keys);
            }
            let boxes = grid_build::chunk_boxes(map, &lookup, size, cx, cz);
            gw.rebuilds[1] += 1;
            let mut keys = Vec::with_capacity(boxes.len());
            for (n, b) in boxes.iter().enumerate() {
                let k = KEY_BIT | (id << 36) | ((chunk as u64) << 16) | n as u64;
                keys.push(k);
                let (centre, half) = grid_build::box_local(b, cell);
                let p = grid_build::mul(&at, &{
                    let mut m = grid_build::IDENTITY;
                    m[9..12].copy_from_slice(&centre);
                    m
                });
                work.adds.push((
                    k,
                    GameBody {
                        kind: BodyKind::Fixed,
                        shape: ColliderShape::Cuboid {
                            half_extents: Vec3::new(
                                half[0] * abs_scale[0],
                                half[1] * abs_scale[1],
                                half[2] * abs_scale[2],
                            ),
                        },
                        position: [p[9], p[10], p[11]],
                        rotation,
                        ..GameBody::default()
                    },
                ));
            }
            gw.bodies.insert(key, BodyChunk { hash, look, keys });
        }
    }
    work
}

/// One bulk draw per (palette entry, part) that has copies in the chunk, in palette order.
fn chunk_draws(parts: &[Vec<Part>], copies: &[(u16, Affine)]) -> Vec<BulkDraw> {
    let mut out = Vec::new();
    for (i, list) in parts.iter().enumerate() {
        let cells: Vec<&Affine> = copies
            .iter()
            .filter(|(k, _)| *k as usize == i)
            .map(|(_, m)| m)
            .collect();
        if cells.is_empty() {
            continue;
        }
        for p in list {
            out.push(BulkDraw {
                asset: p.asset.clone(),
                material: p.material,
                transforms: cells.iter().map(|m| grid_build::mul(m, &p.local)).collect(),
                ..BulkDraw::default()
            });
        }
    }
    out
}

/// Forgets everything built for a map; returns its body keys for removal.
fn drop_map(gw: &mut GridWorld, id: u64) -> Vec<u64> {
    let range = (id, 0)..=(id, u16::MAX);
    let keys: Vec<ChunkKey> = gw.draws.range(range.clone()).map(|(k, _)| *k).collect();
    for k in keys {
        gw.draws.remove(&k);
    }
    let keys: Vec<ChunkKey> = gw.bodies.range(range).map(|(k, _)| *k).collect();
    let mut out = Vec::new();
    for k in keys {
        if let Some(b) = gw.bodies.remove(&k) {
            out.extend(b.keys);
        }
    }
    out
}

/// FNV-1a over every field of a map except its rows, plus its placement and the physics mode.
fn look_hash(map: &GridMap, t: &Transform, off: bool, two_d: bool) -> u64 {
    let mut h = Fnv::default();
    let c = map.cell_size;
    for f in [c.x, c.y, c.z] {
        h.u32(f.to_bits());
    }
    for k in &map.palette {
        h.bytes(k.symbol.as_bytes());
        h.bytes(k.model.as_bytes());
        h.bytes(k.prefab.as_bytes());
        h.u32(k.turn);
        h.u32(u32::from(k.solid) | u32::from(k.block) << 1);
        let (o, s, col) = (k.offset, k.scale, k.color);
        for f in [o.x, o.y, o.z, s.x, s.y, s.z, col.r, col.g, col.b, col.a] {
            h.u32(f.to_bits());
        }
    }
    h.u32(map.layers.len() as u32);
    let tr = t.translation;
    let r = t.rotation;
    let s = t.scale;
    for f in [tr.x, tr.y, tr.z, r.x, r.y, r.z, r.w, s.x, s.y, s.z] {
        h.u32(f.to_bits());
    }
    h.u32(u32::from(off) | u32::from(two_d) << 1);
    // 0 means "never built"; keep real hashes away from it.
    h.0 | 1
}

/// The bulk draw hook: every built chunk of maps that are not hidden. Copies each chunk's
/// transforms into the frame (48 bytes a copy); the renderer culls copies outside the views.
fn draw(world: &World, _ctx: &BulkDrawContext, out: &mut Vec<BulkDraw>) {
    let Some(gw) = world.get_resource::<GridWorld>() else {
        return;
    };
    for d in gw.draws.values() {
        if d.draws.is_empty() || world.get::<Hidden>(d.entity).is_some() {
            continue;
        }
        out.extend(d.draws.iter().cloned());
    }
}

/// The character in a cell (column `x`, layer `layer`, row `z`), or `None` outside the map.
pub fn get_cell(world: &World, map: Entity, layer: usize, x: i64, z: i64) -> Option<char> {
    let m = world.get::<GridMap>(map)?;
    let row = m.layers.get(layer)?.rows.get(usize::try_from(z).ok()?)?;
    row.as_bytes().get(usize::try_from(x).ok()?).map(|b| *b as char)
}

/// Writes one cell. The map's drawing and colliders follow at the next refresh (before the
/// next physics step); only the cell's chunk is rebuilt, and for drawing the chunks that
/// touch it.
pub fn set_cell(
    world: &mut World,
    map: Entity,
    layer: usize,
    x: i64,
    z: i64,
    c: char,
) -> std::result::Result<(), String> {
    if !c.is_ascii() || !crate::build::cell_byte(c as u8) {
        return Err(format!("{c:?} is not one printable ASCII character"));
    }
    let Some(m) = world.get::<GridMap>(map) else {
        return Err("the entity has no GridMap".into());
    };
    let Some(l) = m.layers.get(layer) else {
        return Err(format!(
            "the map has {} layers; there is no layer {layer}",
            m.layers.len()
        ));
    };
    let (d, w) = (l.rows.len(), l.rows.first().map_or(0, String::len));
    let (Ok(xu), Ok(zu)) = (usize::try_from(x), usize::try_from(z)) else {
        return Err(format!("cell {x},{z} is outside the {w} x {d} map"));
    };
    if xu >= w
        || zu >= d
        || l.rows
            .get(zu)
            .is_none_or(|r| r.len() <= xu || !r.is_char_boundary(xu))
    {
        return Err(format!("cell {x},{z} is outside the {w} x {d} map"));
    }
    if l.rows.get(zu).and_then(|r| r.as_bytes().get(xu)) == Some(&(c as u8)) {
        // Unchanged: leave the component untouched so nothing is rebuilt.
        return Ok(());
    }
    let Some(mut m) = world.get_mut::<GridMap>(map) else {
        return Err("the entity has no GridMap".into());
    };
    if let Some(row) = m.layers.get_mut(layer).and_then(|l| l.rows.get_mut(zu)) {
        let mut buf = [0u8; 4];
        row.replace_range(xu..xu + 1, c.encode_utf8(&mut buf));
    }
    Ok(())
}

/// What the module built for the grid map on the entity with scene id `id` (after a refresh).
pub fn info(world: &mut World, id: u64) -> Option<GridInfo> {
    let mut q = world.query::<(&SceneId, &GridMap)>();
    let size = q
        .iter(world)
        .find(|(s, _)| s.0 == id)
        .and_then(|(_, m)| grid_build::check(m).ok())
        .unwrap_or_default();
    let gw = world.get_resource::<GridWorld>()?;
    let state = gw.maps.get(&id)?;
    let range = (id, 0)..=(id, u16::MAX);
    Some(GridInfo {
        width: size.width,
        depth: size.depth,
        layers: size.layers,
        chunks: gw
            .draws
            .range(range.clone())
            .filter(|(_, d)| d.copies > 0)
            .count(),
        copies: gw.draws.range(range.clone()).map(|(_, d)| d.copies).sum(),
        draws: gw.draws.range(range.clone()).map(|(_, d)| d.draws.len()).sum(),
        boxes: gw.bodies.range(range).map(|(_, b)| b.keys.len()).sum(),
        error: state.error.clone(),
    })
}

/// Chunks the module has built since the world was made: drawn chunks, then collider
/// chunks. Two readings round an edit show how much it rebuilt. For tests and budgets.
pub fn rebuilds(world: &World) -> [u64; 2] {
    world.get_resource::<GridWorld>().map_or([0; 2], |gw| gw.rebuilds)
}
