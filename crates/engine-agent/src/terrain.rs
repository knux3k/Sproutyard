//! Terrain operations (decision 0428): make a terrain, edit it with strokes, sample it; and
//! the tiled terrain of WLD-9 (decision 0375): make one, read its tiles. Strokes and samples
//! take either kind.
//!
//! Every edit goes through the terrain module's own [`engine_terrain::edit`], so a file, a
//! live session, a script and a Rust module make the same bytes. A scene file is edited by
//! loading it into a world, applying the strokes there and writing back only the
//! `Terrain.edits` strings; a session is edited in place and only the touched chunks are
//! rebuilt.
//!
//! Ownership: inputs are owned by the operation; the world is borrowed from the session or
//! from the temporary world `with_world` builds.

use crate::bad_input as bad;
use crate::edit::{EditTarget, apply, load_pending};
use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, codes, op};
use bevy_ecs::entity::Entity;
use bevy_ecs::query::Has;
use bevy_ecs::world::World;
use engine_core::ground::{GroundEdit, GroundEditMode};
use engine_core::scene::{SceneEntity, SceneId};
use engine_core::{Diagnostic, Errors};
use engine_terrain::{Terrain, TerrainTiles, tiles};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "terrain_create",
            "Add a Terrain entity: `columns` x `rows` cells of `cell_mm` mm (default 1000), \
             heights in steps of `step_mm` mm (default 10) from a greyscale PNG (`heights`), a \
             `noise` recipe, or flat; up to four `layers` blended by an RGBA weight image \
             (`splat`). Its corner sits at `position`. Needs PhysicsSettings for colliders.",
            true,
            terrain_create,
        ),
        op(
            "terrain_edit",
            "Apply strokes to a Terrain in order: `raise`/`lower` by `amount` steps, `smooth` \
             (`amount` 0-100 %), `flatten` toward `height` steps by up to `amount`, `paint` layer \
             `layer` by `amount` (1-255). Each stroke has a centre `x`, `z` and a `radius` in \
             metres and falls off to its edge (`face` 0-5: `x` along that round-world face). \
             Edits are scene state (saved, hashed); a session is edited in place.",
            true,
            terrain_edit,
        ),
        op(
            "terrain_sample",
            "Read a Terrain or TerrainTiles: its size, chunks, edited blocks and height range, \
             and for up to 64 world points (`points`: [[x, z], ...]) the height, the surface \
             normal and the four layer weights (`face` as in terrain_edit; heights above the \
             sphere). Use it to place things on the ground.",
            false,
            terrain_sample,
        ),
        op(
            "terrain_tiles_create",
            "Add a TerrainTiles entity: a world of `tiles` [x, z] tiles, each `tile_cells` cells \
             (multiple of 64, default 256) of `cell_mm` mm (default 1000); a tile side is a \
             multiple of 8 m. Tiles come from `folder` files or the `noise` recipe; `heights` (a \
             greyscale PNG) is cut into tile files in `folder`. `follow_cells` (default true) loads \
             tiles with WorldCells. Strokes and samples use terrain_edit and terrain_sample.",
            true,
            terrain_tiles_create,
        ),
        op(
            "terrain_tiles_info",
            "Read a TerrainTiles: tiles loaded (and per face), edited, bodies, meshes \
             waiting, and each loaded tile's edit count and content hash (64 at most).",
            false,
            terrain_tiles_info,
        ),
    ]
}

/// Most points one `terrain_sample` reads, and most strokes one `terrain_edit` applies.
const MAX_POINTS: usize = 64;
const MAX_STROKES: usize = 256;

#[derive(Deserialize, JsonSchema)]
pub struct CreateInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub name: Option<String>,
    /// Corner, metres.
    #[serde(default)]
    pub position: [f32; 3],
    pub columns: u32,
    pub rows: u32,
    /// Default 1000.
    pub cell_mm: Option<u32>,
    /// Default 10.
    pub step_mm: Option<u32>,
    #[serde(default)]
    pub heights: String,
    /// As `Terrain.noise`; `kind` 1 and `octaves` 5 by default.
    pub noise: Option<Value>,
    /// As `Terrain.layers`; missing fields take defaults, `color` may be [r, g, b].
    #[serde(default)]
    pub layers: Vec<Value>,
    #[serde(default)]
    pub splat: String,
}

#[derive(Serialize, JsonSchema)]
pub struct CreateOutput {
    pub target: String,
    pub entity: u64,
    pub size_m: [f64; 2],
}

fn terrain_create(agent: &mut Agent, input: CreateInput) -> Result<CreateOutput, Errors> {
    let cell_mm = input.cell_mm.unwrap_or(1000);
    let step_mm = input.step_mm.unwrap_or(10);
    let mut noise = json!({"kind": 1, "seed": 0, "wavelength_m": 0.0, "amplitude_m": 0.0, "octaves": 5});
    if let (Some(Value::Object(given)), Some(n)) = (&input.noise, noise.as_object_mut()) {
        for (k, v) in given {
            n.insert(k.clone(), v.clone()); // the recipe's own fields win over the defaults
        }
    }
    let mut layers = Vec::with_capacity(input.layers.len());
    for l in &input.layers {
        let mut layer = json!({"texture": "", "color": {"r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0},
            "roughness": 0.9, "tiling_m": 4.0, "numbers": []});
        if let (Value::Object(given), Some(out)) = (l, layer.as_object_mut()) {
            for (k, v) in given {
                let v = match (k.as_str(), v.as_array()) {
                    ("color", Some(c)) if c.len() == 3 => json!({"r": c[0], "g": c[1], "b": c[2], "a": 1.0}),
                    _ => v.clone(), // copied into the new component
                };
                out.insert(k.clone(), v);
            }
        } else {
            return Err(bad(
                "each layer is an object",
                "give e.g. {\"color\": [0.3, 0.5, 0.2]}",
            ));
        }
        layers.push(layer);
    }
    let p = input.position;
    let components = json!({
        "Terrain": {
            "heights": input.heights,
            "noise": noise,
            "columns": input.columns,
            "rows": input.rows,
            "cell_mm": cell_mm,
            "step_mm": step_mm,
            "layers": layers,
            "splat": input.splat,
            "edits": [],
        },
        "Transform": {
            "translation": {"x": p[0], "y": p[1], "z": p[2]},
            "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
            "scale": {"x": 1.0, "y": 1.0, "z": 1.0},
        },
    });
    let Value::Object(map) = components else {
        return Err(Diagnostic::error(codes::INTERNAL, "terrain components are not an object").into());
    };
    let mut id = 0;
    let (shown, _) = apply(agent, &input.target, |scene, _| {
        id = scene.entities.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        scene.entities.push(SceneEntity {
            id,
            name: input.name.clone(),
            components: map.into_iter().collect(),
        });
        Ok(())
    })?;
    Ok(CreateOutput {
        target: shown,
        entity: id,
        size_m: [
            f64::from(input.columns) * f64::from(cell_mm) / 1000.0,
            f64::from(input.rows) * f64::from(cell_mm) / 1000.0,
        ],
    })
}

#[derive(Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Raise,
    Lower,
    Smooth,
    Flatten,
    Paint,
}

#[derive(Deserialize, JsonSchema)]
pub struct Stroke {
    pub mode: Mode,
    pub x: f64,
    pub z: f64,
    pub radius: f64,
    pub amount: i64,
    #[serde(default)]
    pub layer: usize,
    #[serde(default)]
    pub height: i64,
    /// Round-world face (0-5) of `x`.
    pub face: Option<u8>,
}

#[derive(Deserialize, JsonSchema)]
pub struct EditInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub entity: u64,
    pub strokes: Vec<Stroke>,
}

#[derive(Serialize, JsonSchema)]
pub struct EditOutput {
    pub target: String,
    /// Vertices changed.
    pub changed: usize,
    pub edited_blocks: usize,
}

fn stroke(s: &Stroke) -> GroundEdit {
    GroundEdit {
        mode: match s.mode {
            Mode::Raise => GroundEditMode::Raise,
            Mode::Lower => GroundEditMode::Lower,
            Mode::Smooth => GroundEditMode::Smooth,
            Mode::Flatten => GroundEditMode::Flatten,
            Mode::Paint => GroundEditMode::Paint,
        },
        x: s.x,
        z: s.z,
        radius: s.radius,
        amount: s.amount,
        layer: s.layer,
        height: s.height,
    }
}

fn no_terrain(id: u64, target: &str) -> Errors {
    Diagnostic::error(
        codes::NO_ENTITY,
        format!("{target} has no entity {id} with a Terrain"),
    )
    .entity(id)
    .fix("`observe_tree` lists the entities; `terrain_create` adds one")
    .into()
}

/// The entity with scene id `id` and whether its ground is tiled; `None` without either kind.
fn find(world: &mut World, id: u64) -> Option<(Entity, bool)> {
    let mut q = world.query::<(Entity, &SceneId, Has<Terrain>, Has<TerrainTiles>)>();
    q.iter(world)
        .find(|(_, s, one, tiled)| s.0 == id && (*one || *tiled))
        .map(|(e, _, _, tiled)| (e, tiled))
}

/// Applies the strokes in order to the ground on `e`; the vertices changed. `load` (a
/// scene file) first loads the tiles a stroke reaches, as a tool may; a session's tiles are
/// the ones its cells loaded.
fn strokes(
    world: &mut World,
    (e, tiled): (Entity, bool),
    list: &[Stroke],
    load: bool,
) -> Result<usize, Errors> {
    let mut changed = 0;
    for (i, s) in list.iter().enumerate() {
        let mut g = stroke(s);
        if let Some(f) = s.face {
            g.x = on_face(world, e, f, g.x)
                .map_err(|m| bad(format!("stroke {i}: {m}"), "leave `face` out on flat ground"))?;
        }
        let r = if tiled {
            if load {
                tiles::load_around(world, e, g.x, g.z, g.radius + 1.0)
                    .map_err(|m| bad(format!("stroke {i}: {m}"), "check the tile files"))?;
            }
            tiles::edit(world, e, &g)
        } else {
            engine_terrain::edit(world, e, &g)
        };
        changed += r.map_err(|m| {
            let code = if m.starts_with(engine_terrain::codes::TILE_UNLOADED) {
                engine_terrain::codes::TILE_UNLOADED
            } else {
                codes::BAD_INPUT
            };
            Errors::from(
                Diagnostic::error(code, format!("stroke {i}: {m}"))
                    .fix("see `terrain_edit` for each mode's amount; a tiled stroke needs its tiles loaded"),
            )
        })?;
    }
    Ok(changed)
}

/// Round world (decision 0606): metres `x` along face `face` as the strip's metres.
fn on_face(world: &World, e: Entity, face: u8, x: f64) -> Result<f64, String> {
    let side = match (
        world.get::<TerrainTiles>(e),
        world.get::<engine_core::round::RoundWorld>(e),
    ) {
        (Some(t), Some(_)) => f64::from(t.tiles_z) * f64::from(t.tile_cells) * f64::from(t.cell_mm) / 1000.0,
        _ => return Err("`face` needs TerrainTiles on a RoundWorld entity".into()),
    };
    if face > 5 {
        return Err(format!("face is {face}; faces are 0 to 5"));
    }
    Ok(f64::from(face) * side + x)
}

/// Edited blocks of the ground on `e` (one terrain's strings, or every tile's).
fn edited_blocks(world: &World, e: Entity) -> usize {
    match (world.get::<Terrain>(e), world.get::<TerrainTiles>(e)) {
        (Some(t), _) => t.edits.len(),
        (None, Some(t)) => t.edited.iter().map(|x| x.blocks.len()).sum(),
        _ => 0,
    }
}

fn terrain_edit(agent: &mut Agent, input: EditInput) -> Result<EditOutput, Errors> {
    if input.strokes.is_empty() || input.strokes.len() > MAX_STROKES {
        return Err(bad(
            "give 1 to 256 strokes",
            "split long edits into several calls",
        ));
    }
    let id = input.entity;
    match (&input.target.scene, &input.target.session) {
        (None, Some(sid)) => {
            load_pending(agent, sid)?;
            let session = crate::session::get_mut(agent, sid)?;
            let shown = format!("session {sid}");
            let world = &mut session.sim.world;
            let found = find(world, id).ok_or_else(|| no_terrain(id, &shown))?;
            let changed = strokes(world, found, &input.strokes, false)?;
            let errors = engine_terrain::refresh(world);
            if let Some(d) = errors.into_iter().next() {
                return Err(d.into());
            }
            let edited_blocks = edited_blocks(world, found.0);
            session.log("edit", format!("terrain entity {id}: {changed} vertices"));
            Ok(EditOutput {
                target: shown,
                changed,
                edited_blocks,
            })
        }
        (Some(scene), None) => {
            // The same code as a live world: load the file, stroke it there, write back the
            // edit strings only.
            let target = WorldTarget {
                session: None,
                scene: Some(scene.clone()),
                seed: 0,
                ticks: 0,
                input: None,
            };
            let (changed, edits, edited_blocks) = with_world(agent, &target, |_, sim, shown| {
                let world = &mut sim.world;
                let found = find(world, id).ok_or_else(|| no_terrain(id, shown))?;
                let changed = strokes(world, found, &input.strokes, true)?;
                // Only the edit strings go back into the file: one terrain's, or every tile's.
                let edits = match (world.get::<Terrain>(found.0), world.get::<TerrainTiles>(found.0)) {
                    (Some(t), _) => ("Terrain", "edits", Value::from(t.edits.clone())),
                    (None, Some(t)) => (
                        "TerrainTiles",
                        "edited",
                        Value::Array(
                            t.edited
                                .iter()
                                .map(|x| json!({"x": x.x, "z": x.z, "blocks": x.blocks}))
                                .collect(),
                        ),
                    ),
                    _ => return Err(no_terrain(id, shown)),
                };
                Ok((changed, edits, edited_blocks(world, found.0)))
            })?;
            let (kind, field, value) = edits;
            let (shown, _) = apply(agent, &input.target, |s, shown| {
                let ent = s
                    .entities
                    .iter_mut()
                    .find(|x| x.id == id)
                    .ok_or_else(|| no_terrain(id, shown))?;
                let t = ent
                    .components
                    .get_mut(kind)
                    .ok_or_else(|| no_terrain(id, shown))?;
                if let Some(obj) = t.as_object_mut() {
                    obj.insert(field.into(), value);
                }
                Ok(())
            })?;
            Ok(EditOutput {
                target: shown,
                changed,
                edited_blocks,
            })
        }
        _ => Err(Diagnostic::error(
            codes::TARGET,
            "an edit needs exactly one of `scene` and `session`",
        )
        .fix("pass `scene` to edit a file, or `session` to edit a live world")
        .into()),
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct SampleInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub entity: u64,
    #[serde(default)]
    pub points: Vec<[f64; 2]>,
    /// Round-world face (0-5) of the points' `x`.
    pub face: Option<u8>,
}

#[derive(Serialize, JsonSchema)]
pub struct Sample {
    pub x: f64,
    pub z: f64,
    pub height: Option<f64>,
    pub normal: Option<[f64; 3]>,
    pub weights: Option<[u8; 4]>,
}

#[derive(Serialize, JsonSchema)]
pub struct SampleOutput {
    pub columns: usize,
    pub rows: usize,
    pub chunks: usize,
    pub edited_blocks: usize,
    pub bodies: usize,
    pub low_m: f64,
    pub high_m: f64,
    pub samples: Vec<Sample>,
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn terrain_sample(agent: &mut Agent, input: SampleInput) -> Result<SampleOutput, Errors> {
    if input.points.len() > MAX_POINTS {
        return Err(bad(
            "at most 64 points per call",
            "split the points into several calls",
        ));
    }
    let file = input.target.session.is_none();
    with_world(agent, &input.target, |_, sim, shown| {
        let world = &mut sim.world;
        let (e, tiled) = find(world, input.entity).ok_or_else(|| no_terrain(input.entity, shown))?;
        if tiled {
            let mut points = input.points.clone(); // moved onto the strip when `face` is given
            if let Some(f) = input.face {
                for p in &mut points {
                    p[0] =
                        on_face(world, e, f, p[0]).map_err(|m| bad(m, "leave `face` out on flat ground"))?;
                }
            }
            return sample_tiles(world, e, input.entity, &points, file);
        }
        let errors = engine_terrain::refresh(world);
        if let Some(d) = errors.into_iter().find(|d| d.entity == Some(input.entity)) {
            return Err(d.into());
        }
        let info =
            engine_terrain::info(world, input.entity).ok_or_else(|| no_terrain(input.entity, shown))?;
        let samples = input
            .points
            .iter()
            .map(|&[x, z]| {
                let hit = engine_terrain::height_at(world, e, x, z);
                Sample {
                    x,
                    z,
                    height: hit.map(|h| round3(h.0)),
                    normal: hit.map(|h| h.1.map(round3)),
                    weights: engine_terrain::weights_at(world, e, x, z),
                }
            })
            .collect();
        Ok(SampleOutput {
            columns: info.columns,
            rows: info.rows,
            chunks: info.chunks,
            edited_blocks: info.edited_blocks,
            bodies: info.bodies,
            low_m: round3(info.low_m),
            high_m: round3(info.high_m),
            samples,
        })
    })
}

/// `terrain_sample` on a tiled terrain. A scene file loads the tiles under the points first;
/// a session answers from the tiles its cells loaded (`null` elsewhere).
fn sample_tiles(
    world: &mut World,
    e: Entity,
    id: u64,
    points: &[[f64; 2]],
    file: bool,
) -> Result<SampleOutput, Errors> {
    let errors = engine_terrain::refresh(world);
    if let Some(d) = errors.into_iter().find(|d| d.entity == Some(id)) {
        return Err(d.into());
    }
    if file {
        for &[x, z] in points {
            tiles::load_around(world, e, x, z, 0.5).map_err(|m| bad(m, "check the tile files"))?;
        }
    }
    let info = tiles::info(world, id).ok_or_else(|| no_terrain(id, "the world"))?;
    let access = world.get_resource::<engine_core::ground::GroundAccess>().copied();
    let samples = points
        .iter()
        .map(|&[x, z]| {
            let hit = access.and_then(|a| (a.height_at)(world, x, z));
            let w = engine_core::ground::to_mm;
            let weights = access.and_then(|a| {
                let read = engine_core::ground::GroundRead {
                    x_mm: w(x) - 1,
                    z_mm: w(z) - 1,
                    cell_mm: 2,
                    columns: 1,
                    rows: 1,
                };
                let mut out = [[0u8; 4]];
                ((a.weights)(world, &read, &mut out) == 1).then_some(out[0])
            });
            Sample {
                x,
                z,
                height: hit.map(|h| round3(h.0)),
                normal: hit.map(|h| h.1.map(round3)),
                weights,
            }
        })
        .collect();
    let cells = |n: u32| n as usize * (info.tile_m * 1000.0) as usize / 1000;
    Ok(SampleOutput {
        columns: cells(info.tiles_x),
        rows: cells(info.tiles_z),
        chunks: info.loaded,
        edited_blocks: edited_blocks(world, e),
        bodies: info.bodies,
        low_m: round3(info.low_m),
        high_m: round3(info.high_m),
        samples,
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct TilesCreateInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub name: Option<String>,
    /// Corner of tile (0, 0), metres.
    #[serde(default)]
    pub position: [f32; 3],
    /// Tiles along X and Z.
    pub tiles: [u32; 2],
    /// Default 256.
    pub tile_cells: Option<u32>,
    /// Default 1000.
    pub cell_mm: Option<u32>,
    /// Default 10.
    pub step_mm: Option<u32>,
    #[serde(default)]
    pub folder: String,
    /// Greyscale PNG cut into tile files in `folder` (one pixel per vertex, nearest).
    #[serde(default)]
    pub heights: String,
    /// Cut over tile files already in `folder`.
    #[serde(default)]
    pub replace: bool,
    pub noise: Option<Value>,
    #[serde(default)]
    pub layers: Vec<Value>,
    /// Default true.
    pub follow_cells: Option<bool>,
}

#[derive(Serialize, JsonSchema)]
pub struct TilesCreateOutput {
    pub target: String,
    pub entity: u64,
    pub size_m: [f64; 2],
    /// Tile files written from `heights`.
    pub files: usize,
}

/// Most tile files one `terrain_tiles_create` cuts from an image.
const MAX_CUT: u64 = 4096;

fn terrain_tiles_create(agent: &mut Agent, input: TilesCreateInput) -> Result<TilesCreateOutput, Errors> {
    let tile_cells = input.tile_cells.unwrap_or(256);
    let cell_mm = input.cell_mm.unwrap_or(1000);
    let step_mm = input.step_mm.unwrap_or(10);
    let [tx, tz] = input.tiles;
    let mut noise = json!({"kind": 1, "seed": 0, "wavelength_m": 0.0, "amplitude_m": 0.0, "octaves": 5});
    if let (Some(Value::Object(given)), Some(n)) = (&input.noise, noise.as_object_mut()) {
        for (k, v) in given {
            n.insert(k.clone(), v.clone()); // the recipe's own fields win over the defaults
        }
    }
    let mut layers = Vec::with_capacity(input.layers.len());
    for l in &input.layers {
        let mut layer = json!({"texture": "", "color": {"r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0},
            "roughness": 0.9, "tiling_m": 4.0, "numbers": []});
        if let (Value::Object(given), Some(out)) = (l, layer.as_object_mut()) {
            for (k, v) in given {
                let v = match (k.as_str(), v.as_array()) {
                    ("color", Some(c)) if c.len() == 3 => json!({"r": c[0], "g": c[1], "b": c[2], "a": 1.0}),
                    _ => v.clone(), // copied into the new component
                };
                out.insert(k.clone(), v);
            }
        } else {
            return Err(bad(
                "each layer is an object",
                "give e.g. {\"color\": [0.3, 0.5, 0.2]}",
            ));
        }
        layers.push(layer);
    }
    let mut files = 0;
    if !input.heights.is_empty() {
        if input.folder.is_empty() {
            return Err(bad(
                "`heights` needs a `folder` to write tiles into",
                "give e.g. \"folder\": \"tiles\"",
            ));
        }
        if u64::from(tx) * u64::from(tz) > MAX_CUT {
            return Err(bad(
                format!(
                    "{} tiles; at most {MAX_CUT} are cut from one image",
                    u64::from(tx) * u64::from(tz)
                ),
                "cut a smaller world, or write tile files with your own tool",
            ));
        }
        let dir = target_dir(agent, &input.target)?;
        let taken = (0..tz)
            .flat_map(|z| (0..tx).map(move |x| (x, z)))
            .map(|(x, z)| tiles::tile_path(&dir.join(&input.folder), x, z))
            .find(|p| p.exists());
        if let Some(file) = taken.filter(|_| !input.replace) {
            return Err(bad(
                format!("`{}` exists and would be replaced", file.display()),
                "name another `folder`, or give `replace: true`",
            ));
        }
        files = cut_tiles(&dir, &input.heights, &input.folder, [tx, tz], tile_cells)?;
    }
    let p = input.position;
    let components = json!({
        "TerrainTiles": {
            "folder": input.folder,
            "tiles_x": tx,
            "tiles_z": tz,
            "tile_cells": tile_cells,
            "cell_mm": cell_mm,
            "step_mm": step_mm,
            "noise": noise,
            "layers": layers,
            "follow_cells": input.follow_cells.unwrap_or(true),
            "loaded": [],
            "edited": [],
        },
        "Transform": {
            "translation": {"x": p[0], "y": p[1], "z": p[2]},
            "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
            "scale": {"x": 1.0, "y": 1.0, "z": 1.0},
        },
    });
    let Value::Object(map) = components else {
        return Err(Diagnostic::error(codes::INTERNAL, "terrain components are not an object").into());
    };
    let mut id = 0;
    let (shown, _) = apply(agent, &input.target, |scene, _| {
        id = scene.entities.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        scene.entities.push(SceneEntity {
            id,
            name: input.name.clone(),
            components: map.into_iter().collect(),
        });
        Ok(())
    })?;
    let side = f64::from(tile_cells) * f64::from(cell_mm) / 1000.0;
    Ok(TilesCreateOutput {
        target: shown,
        entity: id,
        size_m: [f64::from(tx) * side, f64::from(tz) * side],
        files,
    })
}

/// The folder of the edit target's scene (relative files resolve against it).
fn target_dir(agent: &mut Agent, target: &EditTarget) -> Result<std::path::PathBuf, Errors> {
    let scene = match (&target.scene, &target.session) {
        (Some(file), None) => file.clone(),
        (None, Some(id)) => crate::session::get_mut(agent, id)?.scene.clone(),
        _ => {
            return Err(Diagnostic::error(
                codes::TARGET,
                "an edit needs exactly one of `scene` and `session`",
            )
            .into());
        }
    };
    let path = agent.resolve(&scene)?;
    Ok(path
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_default())
}

/// Cuts a greyscale image into tile files: the image is resampled (nearest pixel) to the
/// world's vertex grid; each tile takes its square, borders shared with its neighbours.
fn cut_tiles(
    dir: &std::path::Path,
    image: &str,
    folder: &str,
    [tx, tz]: [u32; 2],
    tile_cells: u32,
) -> Result<usize, Errors> {
    let img = engine_assets::load_heights(image, dir)
        .map_err(|e| bad(format!("heights: {e}"), "give a PNG relative to the scene"))?;
    let (w, h) = (img.width as usize, img.height as usize);
    if w == 0 || h == 0 {
        return Err(bad(
            format!("heights: `{image}` is empty"),
            "give a PNG with pixels",
        ));
    }
    let tc = tile_cells as usize;
    let (vx, vz) = (tx as usize * tc + 1, tz as usize * tc + 1);
    let out = dir.join(folder);
    std::fs::create_dir_all(&out).map_err(|e| bad(format!("{}: {e}", out.display()), "check the folder"))?;
    let side = tc + 1;
    let mut heights = Vec::with_capacity(side * side);
    let weights = vec![[255u8, 0, 0, 0]; side * side];
    let mut files = 0;
    for z in 0..tz as usize {
        for x in 0..tx as usize {
            heights.clear();
            for j in 0..side {
                let pz = (z * tc + j) * h / vz;
                for i in 0..side {
                    let px = (x * tc + i) * w / vx;
                    let v = img.values[pz * w + px];
                    heights.push((v * 65535.0).round().clamp(0.0, 65535.0) as u16);
                }
            }
            let path = tiles::tile_path(&out, x as u32, z as u32);
            std::fs::write(&path, tiles::encode_tile(side, &heights, &weights))
                .map_err(|e| bad(format!("{}: {e}", path.display()), "check the folder"))?;
            files += 1;
        }
    }
    Ok(files)
}

#[derive(Deserialize, JsonSchema)]
pub struct TilesInfoInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub entity: u64,
}

#[derive(Serialize, JsonSchema)]
pub struct TileRow {
    pub x: u32,
    pub z: u32,
    /// Edits since the tile loaded.
    pub version: u64,
    pub hash: String,
}

#[derive(Serialize, JsonSchema)]
pub struct TilesInfoOutput {
    pub tiles_x: u32,
    pub tiles_z: u32,
    pub tile_m: f64,
    pub loaded: usize,
    pub edited_tiles: usize,
    pub bodies: usize,
    pub waiting_meshes: usize,
    pub low_m: f64,
    pub high_m: f64,
    /// Round world: tiles loaded per face.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loaded_per_face: Option<[usize; 6]>,
    /// Loaded tiles, 64 at most.
    pub tiles: Vec<TileRow>,
}

fn terrain_tiles_info(agent: &mut Agent, input: TilesInfoInput) -> Result<TilesInfoOutput, Errors> {
    with_world(agent, &input.target, |_, sim, shown| {
        let world = &mut sim.world;
        match find(world, input.entity) {
            Some((_, true)) => {}
            _ => return Err(no_terrain(input.entity, shown)),
        }
        let errors = engine_terrain::refresh(world);
        if let Some(d) = errors.into_iter().find(|d| d.entity == Some(input.entity)) {
            return Err(d.into());
        }
        let i = tiles::info(world, input.entity).ok_or_else(|| no_terrain(input.entity, shown))?;
        Ok(TilesInfoOutput {
            tiles_x: i.tiles_x,
            tiles_z: i.tiles_z,
            tile_m: i.tile_m,
            loaded: i.loaded,
            edited_tiles: i.edited_tiles,
            bodies: i.bodies,
            waiting_meshes: i.waiting_meshes,
            low_m: round3(i.low_m),
            high_m: round3(i.high_m),
            loaded_per_face: i.loaded_per_face,
            tiles: i
                .tiles
                .into_iter()
                .map(|t| TileRow {
                    x: t.x,
                    z: t.z,
                    version: t.version,
                    hash: t.hash,
                })
                .collect(),
        })
    })
}
