//! Tile map operations (decision 0440): write a rectangle of rows, fill a rectangle with one
//! character, and read rows a page at a time.
//!
//! A scene file is edited as scene data (one validated edit, like every edit operation). A
//! live session is edited in place, cell by cell, through the module's [`set_cell`]: no scene
//! reload, and only the touched chunks are rebuilt.
//!
//! Ownership: the rows of a file edit are changed inside the `Scene` value that
//! [`crate::edit::apply`] owns; a session edit borrows the session's world.

use crate::edit::{EditTarget, apply, load_pending};
use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, codes, op};
use engine_core::scene::{Scene, SceneId};
use engine_core::{Diagnostic, Errors};
use engine_tilemap::{TileMap, set_cell};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "tilemap_set",
            "Write rows of text into a TileMap layer: `rows[0]` goes to row `y` from column `x`, one \
             ASCII character per cell (characters not in the palette are empty). The rectangle must \
             fit inside the map. A session is edited in place; only touched chunks are rebuilt.",
            true,
            tilemap_set,
        ),
        op(
            "tilemap_fill",
            "Fill a rectangle of a TileMap layer with one character (`symbol`; '.' or ' ' clears). \
             The rectangle must fit inside the map.",
            true,
            tilemap_fill,
        ),
        op(
            "tilemap_import",
            "Read a tile editor's JSON map (orthogonal, one embedded tileset image, CSV tile \
             layers) into entities: a TileMap per run of layers with the same parallax (with \
             Parallax and TileRules for animated tiles) and a named entity per object. Target: \
             `scene` or `session`; without either the entities are returned, not created.",
            true,
            tilemap_import,
        ),
        op(
            "tilemap_get",
            "Read a TileMap: size, layers, palette symbols, then rows of one layer a page at a time \
             (`y`, `count`; `x`, `width` for a window of columns). Pages stay under about 1,600 \
             cells; `next_y` is where the next page starts. For a live world also the chunks drawn \
             and the boxes its solid cells became.",
            false,
            tilemap_get,
        ),
    ]
}

fn bad(message: impl Into<String>, fix: impl Into<String>) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, message).fix(fix).into()
}

/// Most cells one call writes or returns.
const MAX_CELLS: usize = 1 << 20;
/// Cells a `tilemap_get` page holds at most (about 2 KB of output with the rest).
const PAGE_CELLS: usize = 1600;

#[derive(Deserialize, JsonSchema)]
pub struct SetInput {
    #[serde(flatten)]
    pub target: EditTarget,
    /// The entity with the TileMap.
    pub entity: u64,
    /// Layer index (default 0).
    #[serde(default)]
    pub layer: usize,
    /// First column.
    #[serde(default)]
    pub x: usize,
    /// First row (row 0 is the top).
    #[serde(default)]
    pub y: usize,
    /// Rows of text, top first; they may differ in length.
    pub rows: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct FillInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub entity: u64,
    #[serde(default)]
    pub layer: usize,
    #[serde(default)]
    pub x: usize,
    #[serde(default)]
    pub y: usize,
    pub width: usize,
    pub height: usize,
    /// One printable ASCII character.
    pub symbol: String,
}

#[derive(Serialize, JsonSchema)]
pub struct WriteOutput {
    /// What was edited: a scene file or `session <id>`.
    pub target: String,
    /// Cells whose character changed.
    pub changed: usize,
}

/// One cell write: column, row, character.
type Cell = (usize, usize, u8);

fn printable(text: &str, what: &str) -> Result<(), Errors> {
    if text.bytes().all(engine_tilemap::build::cell_byte) {
        Ok(())
    } else {
        Err(bad(
            format!("{what} must be printable ASCII, one character per cell"),
            "use the palette's symbols, and '.' or ' ' for empty cells",
        ))
    }
}

fn tilemap_set(agent: &mut Agent, input: SetInput) -> Result<WriteOutput, Errors> {
    let total: usize = input.rows.iter().map(String::len).sum();
    if total > MAX_CELLS {
        return Err(bad(
            "more than 1048576 cells in one call",
            "split it into several calls",
        ));
    }
    for r in &input.rows {
        printable(r, "`rows`")?;
    }
    let cells: Vec<Cell> = input
        .rows
        .iter()
        .enumerate()
        .flat_map(|(dy, r)| {
            r.bytes()
                .enumerate()
                .map(move |(dx, b)| (input.x + dx, input.y + dy, b))
        })
        .collect();
    write(agent, &input.target, input.entity, input.layer, &cells)
}

fn tilemap_fill(agent: &mut Agent, input: FillInput) -> Result<WriteOutput, Errors> {
    let [b] = input.symbol.as_bytes() else {
        return Err(bad(
            "`symbol` must be one character",
            "pass e.g. \"#\", or \".\" to clear",
        ));
    };
    printable(&input.symbol, "`symbol`")?;
    if input.width.saturating_mul(input.height) > MAX_CELLS {
        return Err(bad(
            "more than 1048576 cells in one call",
            "split it into several calls",
        ));
    }
    let cells: Vec<Cell> = (0..input.height)
        .flat_map(|dy| (0..input.width).map(move |dx| (input.x + dx, input.y + dy, *b)))
        .collect();
    write(agent, &input.target, input.entity, input.layer, &cells)
}

#[derive(Deserialize, JsonSchema)]
pub struct ImportInput {
    /// The map's JSON file, relative to the project root.
    pub file: String,
    pub scene: Option<String>,
    pub session: Option<String>,
    /// Name of the first map entity (default: the file's name without extensions).
    pub name: Option<String>,
    /// World units per cell, x and y (default 1, 1).
    pub cell: Option<[f32; 2]>,
    /// World position of the map's top-left corner (default 0, 0, 0).
    pub at: Option<[f32; 3]>,
    /// The tileset image as the scene names it, relative to the scene file (default: as the
    /// map file names it, relative to the map file).
    pub tileset: Option<String>,
    /// Ticks per second that animation durations become (default 60).
    pub ticks_per_second: Option<f32>,
}

#[derive(Serialize, JsonSchema)]
pub struct ImportOutput {
    /// Entities created; empty when no target was given.
    pub created: Vec<u64>,
    pub width: usize,
    pub height: usize,
    pub layers: usize,
    pub objects: usize,
    /// The entities that would be created, when no target was given and the answer is small.
    pub entities: Option<Value>,
    /// What was read differently.
    pub notes: Vec<String>,
}

fn tilemap_import(agent: &mut Agent, input: ImportInput) -> Result<ImportOutput, Errors> {
    let path = agent.resolve(&input.file)?;
    let text = std::fs::read_to_string(&path).map_err(|e| {
        Errors::from(
            Diagnostic::error(codes::NOT_FOUND, format!("cannot read `{}`: {e}", input.file))
                .fix("give the map's JSON file relative to the project root"),
        )
    })?;
    let stem = std::path::Path::new(&input.file)
        .file_name()
        .and_then(|n| n.to_str())
        .map_or("map", |n| n.split('.').next().unwrap_or("map"))
        .to_string();
    let options = engine_tilemap::import::Options {
        name: input.name.unwrap_or(stem),
        cell: input.cell.unwrap_or([1.0, 1.0]),
        at: input.at.unwrap_or([0.0; 3]),
        tileset: input.tileset,
        ticks_per_second: input.ticks_per_second.unwrap_or(60.0),
    };
    if !(options.cell[0] > 0.0 && options.cell[1] > 0.0 && options.ticks_per_second > 0.0) {
        return Err(bad(
            "`cell` and `ticks_per_second` must be above 0",
            "leave them out for 1 x 1 cells and 60 ticks a second",
        ));
    }
    let done = engine_tilemap::import::tiled(&text, &options).map_err(|e| {
        bad(
            format!("`{}` is not a map this reads: {e}", input.file),
            "export the map as JSON from the editor (Tiled: File > Export As, JSON map files)",
        )
    })?;
    let mut created = Vec::new();
    let mut shown = None;
    if input.scene.is_some() || input.session.is_some() {
        for e in &done.entities {
            let mut call = json!({ "name": e.name, "components": e.components });
            if let Some(scene) = &input.scene {
                call["scene"] = json!(scene);
            }
            if let Some(session) = &input.session {
                call["session"] = json!(session);
            }
            let out = agent.call("entity_create", call)?;
            if let Some(id) = out.get("id").and_then(Value::as_u64) {
                created.push(id);
            }
        }
    } else {
        let all = json!(
            done.entities
                .iter()
                .map(|e| json!({ "name": e.name, "components": e.components }))
                .collect::<Vec<_>>()
        );
        // Answers stay near 2 KB: a large map is written to a scene instead.
        if all.to_string().len() <= 1800 {
            shown = Some(all);
        }
    }
    Ok(ImportOutput {
        created,
        width: done.width,
        height: done.height,
        layers: done.layers,
        objects: done.objects,
        entities: shown,
        notes: done.notes,
    })
}

fn no_map(id: u64, target: &str) -> Errors {
    Diagnostic::error(
        codes::NO_ENTITY,
        format!("{target} has no entity {id} with a TileMap"),
    )
    .entity(id)
    .fix("`observe_tree` lists the entities; add a TileMap with `entity_create` or `component_set`")
    .into()
}

fn outside(x: usize, y: usize, w: usize, h: usize) -> Errors {
    bad(
        format!("cell {x},{y} is outside the {w} x {h} map"),
        "write inside the map; `tilemap_get` shows its size",
    )
}

/// Writes `cells` into layer `layer` of the map on entity `id`; every cell is checked to be
/// inside the map before anything changes.
fn write(
    agent: &mut Agent,
    target: &EditTarget,
    id: u64,
    layer: usize,
    cells: &[Cell],
) -> Result<WriteOutput, Errors> {
    match (&target.scene, &target.session) {
        (None, Some(sid)) => {
            load_pending(agent, sid)?;
            let session = crate::session::get_mut(agent, sid)?;
            let world = &mut session.sim.world;
            let shown = format!("session {sid}");
            let mut q = world.query::<(bevy_ecs::entity::Entity, &SceneId, &TileMap)>();
            let Some((e, size)) = q
                .iter(world)
                .find(|(_, s, _)| s.0 == id)
                .map(|(e, _, m)| (e, engine_tilemap::map_size(m)))
            else {
                return Err(no_map(id, &shown));
            };
            let Some((w, h, layers)) = size else {
                return Err(bad(
                    format!("the TileMap of entity {id} is malformed"),
                    "`tilemap_get` names the problem",
                ));
            };
            check_cells(cells, layer, w, h, layers)?;
            let mut changed = 0;
            for &(x, y, b) in cells {
                if engine_tilemap::get_cell(world, e, layer, x as i64, y as i64) != Some(b as char) {
                    set_cell(world, e, layer, x as i64, y as i64, b as char)
                        .map_err(|m| bad(m, "write inside the map"))?;
                    changed += 1;
                }
            }
            let errors = engine_tilemap::refresh(world);
            if let Some(d) = errors.into_iter().next() {
                return Err(d.into());
            }
            session.log(
                "edit",
                format!("tilemap entity {id} layer {layer}: {changed} cells"),
            );
            Ok(WriteOutput {
                target: shown,
                changed,
            })
        }
        _ => {
            let mut changed = 0;
            let (shown, _) = apply(agent, target, |scene: &mut Scene, shown| {
                let e = scene
                    .entities
                    .iter_mut()
                    .find(|e| e.id == id)
                    .ok_or_else(|| no_map(id, shown))?;
                let map = e.components.get_mut("TileMap").ok_or_else(|| no_map(id, shown))?;
                let layers = map
                    .get_mut("layers")
                    .and_then(Value::as_array_mut)
                    .ok_or_else(|| {
                        bad(
                            "the TileMap has no `layers` list",
                            "give it `layers`: [{\"rows\": [...], \"layer\": 0}]",
                        )
                    })?;
                let count = layers.len();
                let rows = layers
                    .get_mut(layer)
                    .and_then(|l| l.get_mut("rows"))
                    .and_then(Value::as_array_mut)
                    .ok_or_else(|| {
                        bad(
                            format!("the map has {count} layers; there is no layer {layer}"),
                            "layers count from 0",
                        )
                    })?;
                let mut text: Vec<Vec<u8>> = rows
                    .iter()
                    .map(|r| r.as_str().map(|s| s.as_bytes().to_vec()))
                    .collect::<Option<_>>()
                    .ok_or_else(|| bad("a row is not text", "rows are strings"))?;
                let (w, h) = (text.first().map_or(0, Vec::len), text.len());
                if text.iter().any(|r| r.len() != w) {
                    return Err(bad(
                        "the layer's rows differ in width",
                        "make every row as wide as row 0",
                    ));
                }
                check_cells(cells, layer, w, h, count)?;
                for &(x, y, b) in cells {
                    if let Some(c) = text.get_mut(y).and_then(|r| r.get_mut(x))
                        && *c != b
                    {
                        *c = b;
                        changed += 1;
                    }
                }
                *rows = text
                    .into_iter()
                    .map(|r| Value::String(String::from_utf8_lossy(&r).into_owned()))
                    .collect();
                Ok(())
            })?;
            Ok(WriteOutput {
                target: shown,
                changed,
            })
        }
    }
}

fn check_cells(cells: &[Cell], layer: usize, w: usize, h: usize, layers: usize) -> Result<(), Errors> {
    if layer >= layers {
        return Err(bad(
            format!("the map has {layers} layers; there is no layer {layer}"),
            "layers count from 0",
        ));
    }
    match cells.iter().find(|(x, y, _)| *x >= w || *y >= h) {
        Some(&(x, y, _)) => Err(outside(x, y, w, h)),
        None => Ok(()),
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct GetInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub entity: u64,
    #[serde(default)]
    pub layer: usize,
    /// First row of the page (default 0).
    #[serde(default)]
    pub y: usize,
    /// Rows wanted (default and most: as many as fit about 1,600 cells).
    pub count: Option<usize>,
    /// First column (default 0).
    #[serde(default)]
    pub x: usize,
    /// Columns wanted (default: to the right edge).
    pub width: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct GetOutput {
    pub width: usize,
    pub height: usize,
    pub layers: usize,
    /// Draw layer of the layer read.
    pub draw_layer: i32,
    /// Palette symbols in order, and those that are solid.
    pub symbols: String,
    pub solid: String,
    pub tileset: String,
    /// The rows of the page, columns `x` to `x + width`.
    pub rows: Vec<String>,
    /// The first row not returned, when there is more below.
    pub next_y: Option<usize>,
    /// Chunks drawn and fixed boxes, after the module built the map (a live world).
    pub chunks: Option<usize>,
    pub boxes: Option<usize>,
    /// Why the map is not drawn, when it is not.
    pub error: Option<String>,
}

fn tilemap_get(agent: &mut Agent, input: GetInput) -> Result<GetOutput, Errors> {
    with_world(agent, &input.target, |_, sim, shown| {
        let world = &mut sim.world;
        let mut q = world.query::<(&SceneId, &TileMap)>();
        let map = q
            .iter(world)
            .find(|(s, _)| s.0 == input.entity)
            .map(|(_, m)| m)
            .ok_or_else(|| no_map(input.entity, shown))?;
        let check = engine_tilemap::build::check(map);
        let (w, h) = check.as_ref().map_or_else(
            |_| {
                let l = map.layers.get(input.layer);
                (
                    l.and_then(|l| l.rows.first()).map_or(0, String::len),
                    l.map_or(0, |l| l.rows.len()),
                )
            },
            |s| (s.width, s.height),
        );
        let layer = map.layers.get(input.layer).ok_or_else(|| {
            bad(
                format!(
                    "the map has {} layers; there is no layer {}",
                    map.layers.len(),
                    input.layer
                ),
                "layers count from 0",
            )
        })?;
        let x0 = input.x.min(w);
        let cols = input.width.unwrap_or(w).min(w - x0);
        let fit = (PAGE_CELLS / cols.max(1)).max(1);
        let count = input.count.unwrap_or(fit).min(fit);
        let y0 = input.y.min(h);
        let y1 = (y0 + count).min(h);
        let rows: Vec<String> = layer.rows[y0..y1]
            .iter()
            .map(|r| r.get(x0..x0 + cols).unwrap_or_default().to_string())
            .collect();
        let symbols: String = map.palette.iter().map(|k| k.symbol.as_str()).collect();
        let solid: String = map
            .palette
            .iter()
            .filter(|k| k.solid)
            .map(|k| k.symbol.as_str())
            .collect();
        let tileset = map.tileset.clone();
        let (layers, draw_layer) = (map.layers.len(), layer.layer);
        let mut error = check.err();
        let info = engine_tilemap::info(world, input.entity);
        if error.is_none() {
            error = info.as_ref().and_then(|i| i.error.clone());
        }
        Ok(GetOutput {
            width: w,
            height: h,
            layers,
            draw_layer,
            symbols,
            solid,
            tileset,
            rows,
            next_y: (y1 < h).then_some(y1),
            chunks: info.as_ref().map(|i| i.chunks),
            boxes: info.as_ref().map(|i| i.boxes),
            error,
        })
    })
}
