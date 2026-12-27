//! Tile maps (decision 0440, package TWO-1): a whole grid level as one entity.
//!
//! - [`TileMap`] on an entity holds the level as text: one character per cell, rows of text
//!   per layer, and a palette that maps a character to a tile of the tileset image plus
//!   flags (solid, one-way, flips). A 40 x 30 level is about 1.3 KB of scene text.
//! - Drawing: each layer is cut into chunks of [`build::CHUNK`] x [`build::CHUNK`] cells; a
//!   chunk is one sprite batch (decision 0441) built once and drawn until its cells change.
//!   The renderer skips chunks outside every view.
//! - Collision: the solid cells of a chunk are merged into as few rectangles as a greedy
//!   cover finds, each a fixed physics game body (decision 0311) keyed by map, layer, chunk
//!   and number, in 2D and in 3D physics. One-way cells are merged apart from the others
//!   into one-way bodies (decision 0472).
//! - Edits: the `tilemap_set`, `tilemap_fill` and `tilemap_get` operations, scripts'
//!   `engine.tile` and `engine.setTile`, and [`set_cell`] from Rust. Before the next physics
//!   step only chunks whose cells changed are rebuilt.
//!
//! The component is scene data (saved, restored, in the state hash), so runtime edits are
//! saved like any other change. What is built from it (batches, game bodies) is derived; the
//! module snapshot records which game bodies exist so a restore removes exactly those.
//!
//! Grid maps in 3D (decisions 0436 and 0437, package WLD-7) use the same text rows for levels
//! of models and prefabs with merged box colliders: [`grid`].
//!
//! Ownership: rows live only in the component. The module's [`TileWorld`] resource owns the
//! built batches (shared `Arc`s handed to each frame) and the list of body keys per chunk.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod build;
pub mod grid;
pub mod grid_build;
pub mod import;
pub mod rules;

use bevy_ecs::change_detection::Tick;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use build::{Lookup, Placement, Size};
use engine_core::active::Off;
use engine_core::light2d::{Occluder2dHooks, Segment2d};
use engine_core::module::{EventLog, PhysicsPlane, SceneDir, TileAccess, TileCell, TileResolve};
use engine_core::scene::SceneId;
use engine_core::spatial::{Color, QuadContext, SpriteBatch, SpriteDrawHooks, Transform, Vec2, Vec3};
use engine_core::sprite::Parallax;
use engine_core::{Diagnostic, Errors, Module, Registry, Result};
use engine_physics::components::{BodyKind, ColliderShape};
use engine_physics::{GameBody, Physics};
pub use grid::{GridKind, GridLayer, GridMap, GridMapModule};
use rules::RuleSet;
pub use rules::{EdgeRule, TileAnim, TileRules};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Stable error codes.
pub mod codes {
    /// A map's fields are malformed (rows of different widths, a bad palette symbol...).
    pub const MAP: &str = "tilemap.map";
    /// The tileset image cannot be read.
    pub const TILESET: &str = "tilemap.tileset";
    /// The module snapshot cannot be read.
    pub const SNAPSHOT: &str = "tilemap.snapshot";
}

/// Game body keys with this bit set belong to tile maps (decision 0440). Bits 40..63 hold
/// the map's scene id, 32..40 the layer, 16..32 the chunk, 0..16 the box number.
pub const KEY_BIT: u64 = engine_core::module::TILE_KEY_BIT;
/// Maps whose scene id is at or above this get no colliders (it would not fit the key).
pub const MAX_COLLIDER_ID: u64 = 1 << 23;

/// A grid level on one entity. Cell (column 0, row 0) is the top-left corner at the entity's
/// position; columns go along local +X and rows along local -Y, each cell `cell_size` world
/// units. The map lies in the entity's XY plane like a `Sprite` (turn the entity -90 degrees
/// about X for a floor in a 3D world).
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct TileMap {
    /// The tileset: an image (as `Sprite.image`) cut into a grid of `tile_size` tiles,
    /// numbered left to right, then top to bottom, from 0.
    pub tileset: String,
    /// One tile in pixels.
    pub tile_size: TileSize,
    /// One cell in world units.
    pub cell_size: Vec2,
    /// Collider thickness along local +Z in 3D physics (0: `cell_size.x`). Unused in 2D.
    pub depth: f32,
    /// Multiplies every tile's color.
    pub color: Color,
    /// What each character means. Characters not listed are empty cells ('.' or ' ' by
    /// habit).
    pub palette: Vec<TileKind>,
    /// Layers of cells, all the same size, drawn by their own `layer` value.
    pub layers: Vec<TileLayer>,
}

/// A tile's size in pixels.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct TileSize {
    pub width: u32,
    pub height: u32,
}

/// One palette entry: a character and the tile it draws.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct TileKind {
    /// One printable ASCII character other than space.
    pub symbol: String,
    /// Tile number in the tileset.
    pub tile: u32,
    /// Blocks bodies and characters.
    pub solid: bool,
    /// With `solid`: bodies and characters pass from below and land from above (map local
    /// +Y; decision 0472). Characters with `OneWayDrop` can drop through.
    pub one_way: bool,
    pub flip_x: bool,
    pub flip_y: bool,
}

/// One layer: rows of text, top row first, and the draw layer (as `Sprite.layer`).
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct TileLayer {
    pub rows: Vec<String>,
    pub layer: i32,
}

/// An object of a map editor's object layer, kept by `tilemap_import` (decision 0446): its
/// class, the layer it was on, its size in world units and its custom properties as JSON
/// text. The entity's name and `Transform` carry the rest. Nothing reads it but the game.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct TileObject {
    pub class: String,
    pub layer: String,
    pub size: Vec2,
    /// A JSON object of the editor's custom properties (`{}` for none).
    pub properties: String,
}

pub struct TileMapModule;

/// What the module built from the maps. Not simulation state.
#[derive(Resource, Default)]
pub struct TileWorld {
    maps: BTreeMap<u64, MapState>,
    /// Built per (map, layer, chunk): drawn batches.
    draws: BTreeMap<ChunkKey, DrawChunk>,
    /// Built per (map, layer, chunk): outline edges of solid cells, for 2D shadows
    /// (decision 0445). Built with the batches, whether a scene has lights or not, so lights
    /// added later need no rebuild.
    shades: BTreeMap<ChunkKey, ShadeChunk>,
    /// Built per (map, layer, chunk): game bodies. Saved in snapshots.
    bodies: BTreeMap<ChunkKey, BodyChunk>,
    /// Tileset sizes by image name (read once).
    images: BTreeMap<String, std::result::Result<[u32; 2], String>>,
    /// The change tick of the last refresh: maps changed after it are checked again.
    last: Option<Tick>,
}

/// A map as the refresh reads it: entity, scene id, map, rules, placement, switched off.
type MapRow<'w> = (Entity, u64, &'w TileMap, Option<&'w TileRules>, Transform, bool);

/// Map scene id, layer index, chunk index (row-major over the map's chunks).
type ChunkKey = (u64, u8, u16);

struct MapState {
    /// Everything but the rows, as a hash: a change rebuilds every chunk of the map.
    look: u64,
    /// Which frames the map's animated tiles show (decision 0446); 0 without animations.
    phase: u64,
    error: Option<String>,
}

struct DrawChunk {
    hash: u64,
    look: u64,
    /// The chunk holds animated cells and was built at this phase (decision 0446).
    animated: bool,
    phase: u64,
    entity: Entity,
    batch: Option<SpriteBatch>,
}

struct ShadeChunk {
    /// Over the chunk and the ring of cells round it: a border depends on both its sides.
    hash: u64,
    look: u64,
    entity: Entity,
    /// World-space edges; `None` for a chunk without solid cells.
    edges: Option<Arc<[Segment2d]>>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct BodyChunk {
    hash: u64,
    look: u64,
    keys: Vec<u64>,
}

/// Counts of what a map holds after the last refresh (for operations and tests).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct MapInfo {
    pub width: usize,
    pub height: usize,
    pub layers: usize,
    /// Chunks drawn (with at least one tile).
    pub chunks: usize,
    /// Fixed boxes made from solid cells.
    pub boxes: usize,
    /// The map's problem, when it is not drawn.
    pub error: Option<String>,
}

impl TileWorld {
    /// What the module built for the map with this scene id, if it has seen it.
    pub fn info(&self, map: u64, size: (usize, usize, usize)) -> Option<MapInfo> {
        let state = self.maps.get(&map)?;
        let range = (map, 0, 0)..=(map, u8::MAX, u16::MAX);
        Some(MapInfo {
            width: size.0,
            height: size.1,
            layers: size.2,
            chunks: self
                .draws
                .range(range.clone())
                .filter(|(_, d)| d.batch.is_some())
                .count(),
            boxes: self.bodies.range(range).map(|(_, b)| b.keys.len()).sum(),
            error: state.error.clone(),
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    bodies: Vec<(ChunkKey, BodyChunk)>,
}

impl Module for TileMapModule {
    fn name(&self) -> &'static str {
        "tilemap"
    }

    fn register(&self, r: &mut Registry) {
        r.register_component::<TileMap>();
        r.register_component::<TileRules>();
        r.register_component::<TileObject>();
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        // Logic runs after scripts and before physics: cells set this tick collide this tick.
        schedule.add_systems(tilemap_tick.in_set(engine_core::sets::LogicSet::TileMap));
    }

    /// A map that cannot be built is refused when the world is built (decision 0351).
    fn reload_on_edit(&self) -> &'static [&'static str] {
        &["TileMap", "TileRules"]
    }

    fn init(&self, world: &mut World) -> Result<()> {
        world.remove_resource::<TileWorld>();
        world.insert_resource(TileAccess {
            get: get_cell,
            set: set_cell,
        });
        world.insert_resource(TileResolve(resolve_hit));
        let any = world
            .try_query::<&TileMap>()
            .is_some_and(|mut q| q.iter(world).next().is_some());
        if !any {
            return Ok(());
        }
        SpriteDrawHooks::add(world, draw);
        Occluder2dHooks::add(world, shade);
        world.insert_resource(TileWorld::default());
        let errors = refresh(world);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Errors(errors))
        }
    }

    fn save(&self, world: &World) -> Option<Vec<u8>> {
        let tw = world.get_resource::<TileWorld>()?;
        let saved = Saved {
            bodies: tw.bodies.iter().map(|(k, b)| (*k, b.clone())).collect(),
        };
        postcard::to_allocvec(&saved).ok()
    }

    /// The physics snapshot already holds the bodies as they were; take their keys so the
    /// next refresh removes exactly those when a chunk differs.
    fn load(&self, world: &mut World, bytes: &[u8]) -> Result<()> {
        let saved: Saved = postcard::from_bytes(bytes).map_err(|e| {
            Errors::from(Diagnostic::error(
                codes::SNAPSHOT,
                format!("cannot restore tile map state: {e}"),
            ))
        })?;
        let mut tw = world.remove_resource::<TileWorld>().unwrap_or_default();
        tw.bodies = saved.bodies.into_iter().collect();
        // Compare every map with what was saved at the next refresh.
        tw.last = None;
        world.insert_resource(tw);
        if !world.contains_resource::<TileAccess>() {
            world.insert_resource(TileAccess {
                get: get_cell,
                set: set_cell,
            });
            world.insert_resource(TileResolve(resolve_hit));
        }
        Ok(())
    }

    fn reload_assets(&self, world: &mut World, changed: &engine_core::reload::AssetChanges) -> Result<()> {
        let Some(mut tw) = world.get_resource_mut::<TileWorld>() else {
            return Ok(());
        };
        let names: Vec<String> = tw.images.keys().filter(|n| changed.touches(n)).cloned().collect();
        if names.is_empty() {
            return Ok(());
        }
        for n in &names {
            tw.images.remove(n);
        }
        tw.last = None;
        for m in tw.maps.values_mut() {
            m.look = 0;
        }
        let errors = refresh(world);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Errors(errors))
        }
    }
}

/// `present` is kept by the system between ticks: building a query each tick allocates its
/// archetype lists in every scene, tile map or not.
fn tilemap_tick(world: &mut World, present: &mut QueryState<(), With<TileMap>>) {
    if world.contains_resource::<TileWorld>() || present.iter(world).next().is_some() {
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
                    "tilemap_error",
                    d.entity,
                    None,
                    serde_json::json!({ "code": d.code, "message": d.message }),
                );
            }
        }
    }
}

/// Brings drawing and colliders up to date with every map: chunks whose cells or whose
/// map's other fields changed are rebuilt, maps that are gone or switched off lose theirs.
/// Called by the module every tick (Stage::Logic) and after a load; cheap when nothing
/// changed (one change-tick check per map). Returns a diagnostic per map that cannot be
/// built (it is then not drawn and has no colliders).
pub fn refresh(world: &mut World) -> Vec<Diagnostic> {
    if !world.contains_resource::<TileWorld>() {
        SpriteDrawHooks::add(world, draw);
        Occluder2dHooks::add(world, shade);
        world.insert_resource(TileWorld::default());
    }
    let Some(mut tw) = world.remove_resource::<TileWorld>() else {
        return Vec::new();
    };
    let this_run = world.read_change_tick();
    let dir = world
        .get_resource::<SceneDir>()
        .map(|d| d.0.clone())
        .unwrap_or_default();
    let physics = world.contains_resource::<Physics>();
    let two_d = world.get_resource::<PhysicsPlane>().is_some_and(|p| p.two_d);
    let mut errors = Vec::new();
    // Phase 1, reading the world: what each changed map should have now.
    let mut seen: Vec<u64> = Vec::new();
    let mut adds: Vec<(u64, GameBody, bool)> = Vec::new();
    let mut removes: Vec<u64> = Vec::new();
    let tick = engine_core::time::game_tick(world);
    let mut q = world.query::<(
        Entity,
        &SceneId,
        &TileMap,
        Option<&TileRules>,
        Option<&Transform>,
        Has<Off>,
    )>();
    let mut maps: Vec<MapRow> = q
        .iter(world)
        .map(|(e, id, m, r, t, off)| (e, id.0, m, r, t.copied().unwrap_or_default(), off))
        .collect();
    maps.sort_by_key(|m| m.1);
    for (e, id, map, rules, t, off) in maps {
        seen.push(id);
        let changed = match tw.last {
            None => true,
            Some(last) => world
                .entity(e)
                .get_change_ticks::<TileMap>()
                .is_none_or(|c| c.is_changed(last, this_run)),
        };
        let set = RuleSet::new(map, rules);
        let phase = set.as_ref().map_or(0, |s| s.phase(tick));
        let image = image_size(&mut tw.images, &map.tileset, &dir);
        let look = look_hash(map, rules, &t, off, two_d, image.as_ref().ok().copied());
        let known = tw.maps.get(&id).map(|s| (s.look, s.phase));
        if !changed && known == Some((look, phase)) {
            continue;
        }
        let built = match set {
            Ok(set) => {
                let frame = Frame { set, tick, phase };
                build_map(&mut tw, e, id, map, &t, off, physics, two_d, look, image, &frame)
            }
            Err(msg) => Err((msg, Vec::new())),
        };
        match built {
            Ok(work) => {
                adds.extend(work.adds);
                removes.extend(work.removes);
                tw.maps.insert(
                    id,
                    MapState {
                        look,
                        phase,
                        error: None,
                    },
                );
            }
            Err((msg, taken)) => {
                // A broken map is drawn and collided as nothing until it is fixed: the bodies
                // the failed build already took out are removed too.
                removes.extend(taken);
                removes.extend(drop_map(&mut tw, id));
                // Its look is kept, so the same broken map is not built and reported again
                // every tick; an edit or a new look tries again.
                tw.maps.insert(
                    id,
                    MapState {
                        look,
                        phase,
                        error: Some(msg.clone()),
                    },
                );
                let code = if msg.starts_with("tileset") {
                    codes::TILESET
                } else {
                    codes::MAP
                };
                errors.push(
                    Diagnostic::error(code, msg)
                        .entity(id)
                        .component("TileMap")
                        .fix("`tilemap_get` shows the map; rows are text, one ASCII character per cell"),
                );
            }
        }
    }
    let gone: Vec<u64> = tw.maps.keys().filter(|id| !seen.contains(id)).copied().collect();
    for id in gone {
        tw.maps.remove(&id);
        removes.extend(drop_map(&mut tw, id));
    }
    // Bodies saved in a snapshot whose maps no longer exist.
    let stale: Vec<ChunkKey> = tw
        .bodies
        .keys()
        .filter(|k| !tw.maps.contains_key(&k.0))
        .copied()
        .collect();
    for k in stale {
        if let Some(b) = tw.bodies.remove(&k) {
            removes.extend(b.keys);
        }
    }
    // Phase 2, writing: physics game bodies, removals first, both in key order.
    if physics {
        for key in removes {
            engine_physics::remove_body(world, key);
        }
        let list: Vec<(u64, &GameBody)> = adds.iter().map(|(key, body, _)| (*key, body)).collect();
        let added = engine_physics::add_bodies(world, &list);
        // One body per key (each rect of a chunk has its own number), added once a refresh,
        // so marking one-way after the whole batch marks the same bodies as marking each
        // right after its add.
        for ((key, _, one_way), r) in adds.iter().zip(added) {
            if let Err(msg) = r {
                errors.push(Diagnostic::error(codes::MAP, msg).component("TileMap"));
            } else if *one_way {
                // Passed from below, landed on from above: the map's local +Y, turning
                // with the map (decision 0472).
                engine_physics::set_body_one_way(world, *key, Some([0.0, 1.0, 0.0]));
            }
        }
    }
    tw.last = Some(world.increment_change_tick());
    world.insert_resource(tw);
    errors
}

/// What a rebuild needs of the rules: the checked set, the game tick and the animation phase.
struct Frame<'a> {
    set: RuleSet<'a>,
    tick: u64,
    phase: u64,
}

struct Work {
    /// Body key, body, one-way.
    adds: Vec<(u64, GameBody, bool)>,
    removes: Vec<u64>,
}

/// Rebuilds the chunks of one map that differ from what was built. An error carries the body
/// keys already taken out of the built state, which still have to leave physics.
#[allow(clippy::too_many_arguments)]
fn build_map(
    tw: &mut TileWorld,
    entity: Entity,
    id: u64,
    map: &TileMap,
    t: &Transform,
    off: bool,
    physics: bool,
    two_d: bool,
    look: u64,
    image: std::result::Result<[u32; 2], String>,
    rules: &Frame,
) -> std::result::Result<Work, (String, Vec<u64>)> {
    let size = build::check(map).map_err(|m| (m, Vec::new()))?;
    let image = image.map_err(|m| (m, Vec::new()))?;
    let mut work = Work {
        adds: Vec::new(),
        removes: Vec::new(),
    };
    if off {
        work.removes = drop_map(tw, id);
        return Ok(work);
    }
    let at = Placement {
        translation: [t.translation.x, t.translation.y, t.translation.z],
        rotation: [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w],
        scale: [t.scale.x, t.scale.y, t.scale.z],
        cell: [map.cell_size.x, map.cell_size.y],
        image,
        tile: [map.tile_size.width, map.tile_size.height],
        color: [map.color.r, map.color.g, map.color.b, map.color.a],
    };
    let look_up = Lookup::new(&map.palette);
    let (nx, ny) = size.chunks();
    let colliders = physics && id < MAX_COLLIDER_ID;
    // Chunks of layers or areas that no longer exist.
    let range = (id, 0, 0)..=(id, u8::MAX, u16::MAX);
    let fits = |k: &ChunkKey| (k.1 as usize) < map.layers.len() && (k.2 as usize) < nx * ny;
    let old_draws: Vec<ChunkKey> = tw
        .draws
        .range(range.clone())
        .map(|(k, _)| *k)
        .filter(|k| !fits(k))
        .collect();
    for k in old_draws {
        tw.draws.remove(&k);
        tw.shades.remove(&k);
    }
    let old_bodies: Vec<ChunkKey> = tw
        .bodies
        .range(range)
        .map(|(k, _)| *k)
        .filter(|k| !fits(k))
        .collect();
    for k in old_bodies {
        if let Some(b) = tw.bodies.remove(&k) {
            work.removes.extend(b.keys);
        }
    }
    let mut missing = 0;
    for (li, layer) in map.layers.iter().enumerate() {
        for cy in 0..ny {
            for cx in 0..nx {
                let chunk = cy * nx + cx;
                let key: ChunkKey = (id, li as u8, chunk as u16);
                let hash = build::chunk_hash(&layer.rows, size, cx, cy);
                // A tile that depends on its neighbours changes when one next to it does.
                let draw_hash = if rules.set.has_edges() {
                    build::chunk_hash_ring(&layer.rows, size, cx, cy)
                } else {
                    hash
                };
                let fresh = |h: u64, l: u64| h == hash && l == look;
                let draw_fresh = |d: &DrawChunk| {
                    d.hash == draw_hash && d.look == look && (!d.animated || d.phase == rules.phase)
                };
                if !tw.draws.get(&key).is_some_and(draw_fresh) {
                    let animated = rules.set.chunk_animated(&layer.rows, size, cx, cy);
                    let (vertices, bounds, miss) = build::chunk_quads(
                        map,
                        &layer.rows,
                        &look_up,
                        size,
                        &at,
                        (&rules.set, rules.tick),
                        cx,
                        cy,
                    );
                    missing += miss;
                    let batch = (!vertices.is_empty()).then(|| SpriteBatch {
                        image: map.tileset.clone(),
                        layer: layer.layer,
                        order: id,
                        bounds,
                        offset: [0.0; 3],
                        vertices: Arc::from(vertices),
                    });
                    tw.draws.insert(
                        key,
                        DrawChunk {
                            hash: draw_hash,
                            look,
                            animated,
                            phase: rules.phase,
                            entity,
                            batch,
                        },
                    );
                } else if let Some(d) = tw.draws.get_mut(&key) {
                    d.entity = entity;
                }
                let ring = if rules.set.has_edges() {
                    draw_hash
                } else {
                    build::chunk_hash_ring(&layer.rows, size, cx, cy)
                };
                match tw.shades.get_mut(&key) {
                    Some(sh) if sh.hash == ring && sh.look == look => sh.entity = entity,
                    _ => {
                        let edges = build::chunk_edges(map, &layer.rows, &look_up, size, cx, cy);
                        let world_xy = |x: u32, y: u32| {
                            let p = at.world(x as f32 * at.cell[0], -(y as f32) * at.cell[1], 0.0);
                            [p[0], p[1]]
                        };
                        let edges = (!edges.is_empty()).then(|| {
                            edges
                                .iter()
                                .map(|e| {
                                    let (a, b) = (world_xy(e[0], e[1]), world_xy(e[2], e[3]));
                                    [a[0], a[1], b[0], b[1]]
                                })
                                .collect::<Arc<[Segment2d]>>()
                        });
                        tw.shades.insert(
                            key,
                            ShadeChunk {
                                hash: ring,
                                look,
                                entity,
                                edges,
                            },
                        );
                    }
                }
                if !colliders || tw.bodies.get(&key).is_some_and(|b| fresh(b.hash, b.look)) {
                    continue;
                }
                if let Some(old) = tw.bodies.remove(&key) {
                    work.removes.extend(old.keys);
                }
                let rects = build::chunk_rects(map, &layer.rows, &look_up, size, cx, cy);
                let one_way = build::chunk_one_way_rects(map, &layer.rows, &look_up, size, cx, cy);
                let mut keys = Vec::with_capacity(rects.len() + one_way.len());
                // Solid boxes first, then one-way boxes, numbered on from them.
                let all = rects
                    .iter()
                    .map(|r| (r, false))
                    .chain(one_way.iter().map(|r| (r, true)));
                for (n, (r, one_way)) in all.enumerate() {
                    let k = KEY_BIT | (id << 40) | ((li as u64) << 32) | ((chunk as u64) << 16) | n as u64;
                    keys.push(k);
                    work.adds.push((k, body(map, &at, r, two_d), one_way));
                }
                tw.bodies.insert(key, BodyChunk { hash, look, keys });
            }
        }
    }
    if missing > 0 {
        let msg = format!(
            "{missing} cells name a tile past the last tile of `{}` ({} x {} pixels in {} x {} tiles)",
            map.tileset, image[0], image[1], map.tile_size.width, map.tile_size.height
        );
        return Err((msg, work.removes));
    }
    Ok(work)
}

/// The fixed box of one rectangle of solid cells.
fn body(map: &TileMap, at: &Placement, r: &build::Rect, two_d: bool) -> GameBody {
    let (cw, ch) = (at.cell[0], at.cell[1]);
    let depth = if map.depth > 0.0 { map.depth } else { cw };
    let cx = (r.x as f32 + r.w as f32 * 0.5) * cw;
    let cy = -(r.y as f32 + r.h as f32 * 0.5) * ch;
    // 3D: the box stands on the map's plane, rising along local +Z.
    let cz = if two_d { 0.0 } else { depth * 0.5 };
    let s = at.scale.map(f32::abs);
    GameBody {
        kind: BodyKind::Fixed,
        shape: ColliderShape::Cuboid {
            half_extents: Vec3::new(
                r.w as f32 * cw * 0.5 * s[0],
                r.h as f32 * ch * 0.5 * s[1],
                depth * 0.5 * s[2],
            ),
        },
        position: at.world(cx, cy, cz),
        rotation: at.rotation,
        ..GameBody::default()
    }
}

/// Forgets everything built for a map; returns its body keys for removal.
fn drop_map(tw: &mut TileWorld, id: u64) -> Vec<u64> {
    let range = (id, 0, 0)..=(id, u8::MAX, u16::MAX);
    let keys: Vec<ChunkKey> = tw.draws.range(range.clone()).map(|(k, _)| *k).collect();
    for k in keys {
        tw.draws.remove(&k);
    }
    let keys: Vec<ChunkKey> = tw.shades.range(range.clone()).map(|(k, _)| *k).collect();
    for k in keys {
        tw.shades.remove(&k);
    }
    let keys: Vec<ChunkKey> = tw.bodies.range(range).map(|(k, _)| *k).collect();
    let mut out = Vec::new();
    for k in keys {
        if let Some(b) = tw.bodies.remove(&k) {
            out.extend(b.keys);
        }
    }
    out
}

/// Size of a tileset image in pixels, read once per name.
fn image_size(
    cache: &mut BTreeMap<String, std::result::Result<[u32; 2], String>>,
    name: &str,
    dir: &std::path::Path,
) -> std::result::Result<[u32; 2], String> {
    if let Some(r) = cache.get(name) {
        return r.clone();
    }
    let r = engine_assets::load_image(name, dir)
        .map(|img| [img.width, img.height])
        .map_err(|e| format!("tileset: {e}"));
    cache.insert(name.to_string(), r.clone());
    r
}

/// FNV-1a over every field of a map except its rows, its placement and the physics mode.
fn look_hash(
    map: &TileMap,
    rules: Option<&TileRules>,
    t: &Transform,
    off: bool,
    two_d: bool,
    image: Option<[u32; 2]>,
) -> u64 {
    let mut h = Fnv::default();
    h.bytes(map.tileset.as_bytes());
    h.u32(map.tile_size.width);
    h.u32(map.tile_size.height);
    for f in [map.cell_size.x, map.cell_size.y, map.depth] {
        h.u32(f.to_bits());
    }
    for f in [map.color.r, map.color.g, map.color.b, map.color.a] {
        h.u32(f.to_bits());
    }
    for k in &map.palette {
        h.bytes(k.symbol.as_bytes());
        h.u32(k.tile);
        h.u32(
            u32::from(k.solid)
                | u32::from(k.one_way) << 1
                | u32::from(k.flip_x) << 2
                | u32::from(k.flip_y) << 3,
        );
    }
    for l in &map.layers {
        h.u32(l.layer as u32);
    }
    h.u32(map.layers.len() as u32);
    if let Some(r) = rules {
        for a in &r.animations {
            h.bytes(a.symbol.as_bytes());
            h.u32(a.ticks);
            for t in &a.tiles {
                h.u32(*t);
            }
        }
        for e in &r.edges {
            h.bytes(e.symbol.as_bytes());
            h.bytes(e.joins.as_bytes());
            h.u32(u32::from(e.outside));
            for t in &e.tiles {
                h.u32(*t);
            }
        }
    }
    let tr = t.translation;
    let r = t.rotation;
    let s = t.scale;
    for f in [tr.x, tr.y, tr.z, r.x, r.y, r.z, r.w, s.x, s.y, s.z] {
        h.u32(f.to_bits());
    }
    h.u32(u32::from(off) | u32::from(two_d) << 1);
    let [w, hh] = image.unwrap_or([0, 0]);
    h.u32(w);
    h.u32(hh);
    // 0 means "never built"; keep real hashes away from it.
    h.0 | 1
}

pub(crate) struct Fnv(pub(crate) u64);

impl Default for Fnv {
    fn default() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    pub(crate) fn bytes(&mut self, b: &[u8]) {
        for x in b {
            self.0 ^= *x as u64;
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
        // A separator, so "ab" + "c" and "a" + "bc" differ.
        self.0 ^= 0xff;
        self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
    }
    pub(crate) fn u32(&mut self, v: u32) {
        self.bytes(&v.to_le_bytes());
    }
}

/// The sprite batch hook: every built chunk of maps that are not hidden. Clones only the
/// image name and an `Arc` per chunk; the renderer culls chunks outside the views.
fn draw(world: &World, ctx: &QuadContext, out: &mut Vec<SpriteBatch>) {
    let Some(tw) = world.get_resource::<TileWorld>() else {
        return;
    };
    for d in tw.draws.values() {
        let Some(batch) = &d.batch else {
            continue;
        };
        if world.get::<engine_core::spatial::Hidden>(d.entity).is_some() {
            continue;
        }
        out.push(SpriteBatch {
            image: batch.image.clone(),
            layer: batch.layer,
            order: batch.order,
            bounds: batch.bounds,
            // Parallax moves the shared vertices at draw time (decision 0446).
            offset: world
                .get::<Parallax>(d.entity)
                .map_or([0.0; 3], |p| p.offset(ctx.eye)),
            vertices: Arc::clone(&batch.vertices),
        });
    }
}

/// The occluder hook (decision 0445): the outline edges of every map that is not hidden, one
/// shared slice per chunk (a reference count each).
fn shade(world: &World, out: &mut Vec<Arc<[Segment2d]>>) {
    let Some(tw) = world.get_resource::<TileWorld>() else {
        return;
    };
    for sh in tw.shades.values() {
        let Some(edges) = &sh.edges else {
            continue;
        };
        if world.get::<engine_core::spatial::Hidden>(sh.entity).is_some() {
            continue;
        }
        out.push(Arc::clone(edges));
    }
}

/// The cell of a tile map a physics hit landed on (decision 0446). `key` is the fixed box's
/// game body key, `point` and `normal` the hit on its surface. The point is moved a quarter
/// cell into the box, against the normal, so a hit on the border of two cells names the
/// solid one; the cell is then read in the map's own frame.
fn resolve_hit(world: &World, key: u64, point: [f32; 3], normal: [f32; 3]) -> Option<TileCell> {
    if key & KEY_BIT == 0 {
        return None;
    }
    let id = engine_core::module::tile_key_map(key);
    let layer = ((key >> 32) & 0xff) as u8;
    let mut q = world.try_query::<(&SceneId, &TileMap, Option<&Transform>)>()?;
    let (_, map, t) = q.iter(world).find(|(s, _, _)| s.0 == id)?;
    let t = t.copied().unwrap_or_default();
    let (sx, sy) = (
        t.scale.x.abs().max(f32::EPSILON),
        t.scale.y.abs().max(f32::EPSILON),
    );
    let (cw, ch) = (map.cell_size.x, map.cell_size.y);
    let eps = 0.25 * (cw * sx).min(ch * sy);
    let rel = [
        point[0] - normal[0] * eps - t.translation.x,
        point[1] - normal[1] * eps - t.translation.y,
        point[2] - normal[2] * eps - t.translation.z,
    ];
    let conj = [-t.rotation.x, -t.rotation.y, -t.rotation.z, t.rotation.w];
    let l = engine_core::vmath::qrot(conj, rel);
    let (w, h, _) = map_size(map)?;
    // Clamped: a hit on the outer face of the last cell stays on the map.
    let col = ((l[0] / sx / cw).floor() as i64).clamp(0, w as i64 - 1);
    let row = ((-l[1] / sy / ch).floor() as i64).clamp(0, h as i64 - 1);
    Some(TileCell {
        layer,
        x: col as i32,
        y: row as i32,
    })
}

/// The character in a cell (column `x`, row `y`, row 0 at the top) of layer `layer`, or
/// `None` outside the map.
pub fn get_cell(world: &World, map: Entity, layer: usize, x: i64, y: i64) -> Option<char> {
    let m = world.get::<TileMap>(map)?;
    let row = m.layers.get(layer)?.rows.get(usize::try_from(y).ok()?)?;
    row.as_bytes().get(usize::try_from(x).ok()?).map(|b| *b as char)
}

/// Writes one cell. The map's drawing and colliders follow at the next refresh (before the
/// next physics step); only the cell's chunk is rebuilt.
pub fn set_cell(
    world: &mut World,
    map: Entity,
    layer: usize,
    x: i64,
    y: i64,
    c: char,
) -> std::result::Result<(), String> {
    if !c.is_ascii() || !build::cell_byte(c as u8) {
        return Err(format!("{c:?} is not one printable ASCII character"));
    }
    let Some(m) = world.get::<TileMap>(map) else {
        return Err("the entity has no TileMap".into());
    };
    let Some(l) = m.layers.get(layer) else {
        return Err(format!(
            "the map has {} layers; there is no layer {layer}",
            m.layers.len()
        ));
    };
    let (h, w) = (l.rows.len(), l.rows.first().map_or(0, String::len));
    let (Ok(xu), Ok(yu)) = (usize::try_from(x), usize::try_from(y)) else {
        return Err(format!("cell {x},{y} is outside the {w} x {h} map"));
    };
    if xu >= w
        || yu >= h
        || l.rows
            .get(yu)
            .is_none_or(|r| r.len() <= xu || !r.is_char_boundary(xu))
    {
        return Err(format!("cell {x},{y} is outside the {w} x {h} map"));
    }
    if l.rows.get(yu).and_then(|r| r.as_bytes().get(xu)) == Some(&(c as u8)) {
        // Unchanged: leave the component untouched so nothing is rebuilt.
        return Ok(());
    }
    let Some(mut m) = world.get_mut::<TileMap>(map) else {
        return Err("the entity has no TileMap".into());
    };
    if let Some(row) = m.layers.get_mut(layer).and_then(|l| l.rows.get_mut(yu)) {
        let mut buf = [0u8; 4];
        row.replace_range(xu..xu + 1, c.encode_utf8(&mut buf));
    }
    Ok(())
}

/// What the module built for the map on the entity with scene id `id` (after a refresh).
pub fn info(world: &mut World, id: u64) -> Option<MapInfo> {
    let mut q = world.query::<(&SceneId, &TileMap)>();
    let size = q
        .iter(world)
        .find(|(s, _)| s.0 == id)
        .and_then(|(_, m)| map_size(m))
        .unwrap_or_default();
    world.get_resource::<TileWorld>()?.info(id, size)
}

/// The map's size in cells and layer count, when its rows are well formed.
pub fn map_size(map: &TileMap) -> Option<(usize, usize, usize)> {
    let Size { width, height } = build::check(map).ok()?;
    Some((width, height, map.layers.len()))
}
