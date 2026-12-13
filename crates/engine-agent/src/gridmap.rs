//! Grid map operations (decision 0436): write a block of rows, fill a box of cells with one
//! character, and read rows of one layer a page at a time.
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
use engine_tilemap::GridMap;
use engine_tilemap::grid::{self, set_cell};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "gridmap_set",
            "Write rows of text into a GridMap layer: `rows[0]` goes to row `z` from column `x`, one \
             ASCII character per cell (characters not in the palette are empty). The block must fit \
             inside the map. A session is edited in place; only touched chunks are rebuilt.",
            true,
            gridmap_set,
        ),
        op(
            "gridmap_fill",
            "Fill a box of a GridMap with one character (`symbol`; '.' clears): `width` columns from \
             `x`, `depth` rows from `z`, `layers` layers from `layer`. It must fit inside the map.",
            true,
            gridmap_fill,
        ),
        op(
            "gridmap_get",
            "Read a GridMap: size, palette symbols (and the solid ones), then rows of one layer a page \
             at a time (`z`, `count`; `x`, `width` for a window). Pages stay under about 1,600 cells; \
             `next_z` is where the next page starts. For a live world also the copies drawn and the \
             boxes its solid cells became.",
            false,
            gridmap_get,
        ),
    ]
}

fn bad(message: impl Into<String>, fix: impl Into<String>) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, message).fix(fix).into()
}

/// Most cells one call writes.
const MAX_CELLS: usize = 1 << 20;
/// Cells a `gridmap_get` page holds at most (about 2 KB of output with the rest).
const PAGE_CELLS: usize = 1600;

#[derive(Deserialize, JsonSchema)]
pub struct SetInput {
    #[serde(flatten)]
    pub target: EditTarget,
    /// The entity with the GridMap.
    pub entity: u64,
    /// Layer index, 0 at the bottom (default 0).
    #[serde(default)]
    pub layer: usize,
    /// First column.
    #[serde(default)]
    pub x: usize,
    /// First row.
    #[serde(default)]
    pub z: usize,
    /// Rows of text, row `z` first; they may differ in length.
    pub rows: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct FillInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub entity: u64,
    /// Lowest layer (default 0).
    #[serde(default)]
    pub layer: usize,
    #[serde(default)]
    pub x: usize,
    #[serde(default)]
    pub z: usize,
    pub width: usize,
    pub depth: usize,
    /// Layers upward from `layer` (default 1).
    #[serde(default = "one")]
    pub layers: usize,
    /// One printable ASCII character.
    pub symbol: String,
}

fn one() -> usize {
    1
}

#[derive(Serialize, JsonSchema)]
pub struct WriteOutput {
    /// What was edited: a scene file or `session <id>`.
    pub target: String,
    /// Cells whose character changed.
    pub changed: usize,
}

/// One cell write: layer, column, row, character.
type Cell = (usize, usize, usize, u8);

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

fn too_many() -> Errors {
    bad(
        "more than 1048576 cells in one call",
        "split it into several calls",
    )
}

fn gridmap_set(agent: &mut Agent, input: SetInput) -> Result<WriteOutput, Errors> {
    let total: usize = input.rows.iter().map(String::len).sum();
    if total > MAX_CELLS {
        return Err(too_many());
    }
    for r in &input.rows {
        printable(r, "`rows`")?;
    }
    let cells: Vec<Cell> = input
        .rows
        .iter()
        .enumerate()
        .flat_map(|(dz, r)| {
            r.bytes()
                .enumerate()
                .map(move |(dx, b)| (input.layer, input.x + dx, input.z + dz, b))
        })
        .collect();
    write(agent, &input.target, input.entity, &cells)
}

fn gridmap_fill(agent: &mut Agent, input: FillInput) -> Result<WriteOutput, Errors> {
    let [b] = input.symbol.as_bytes() else {
        return Err(bad(
            "`symbol` must be one character",
            "pass e.g. \"#\", or \".\" to clear",
        ));
    };
    printable(&input.symbol, "`symbol`")?;
    let count = input
        .width
        .saturating_mul(input.depth)
        .saturating_mul(input.layers);
    if count > MAX_CELLS {
        return Err(too_many());
    }
    let mut cells: Vec<Cell> = Vec::with_capacity(count);
    for l in input.layer..input.layer + input.layers {
        for z in input.z..input.z + input.depth {
            for x in input.x..input.x + input.width {
                cells.push((l, x, z, *b));
            }
        }
    }
    write(agent, &input.target, input.entity, &cells)
}

fn no_map(id: u64, target: &str) -> Errors {
    Diagnostic::error(
        codes::NO_ENTITY,
        format!("{target} has no entity {id} with a GridMap"),
    )
    .entity(id)
    .fix("`observe_tree` lists the entities; add a GridMap with `entity_create` or `component_set`")
    .into()
}

/// Checks that every cell is inside a map of `layers` layers of `w` x `d` cells.
fn check_cells(cells: &[Cell], w: usize, d: usize, layers: usize) -> Result<(), Errors> {
    match cells
        .iter()
        .find(|(l, x, z, _)| *l >= layers || *x >= w || *z >= d)
    {
        Some(&(l, _, _, _)) if l >= layers => Err(bad(
            format!("the map has {layers} layers; there is no layer {l}"),
            "layers count from 0 at the bottom",
        )),
        Some(&(_, x, z, _)) => Err(bad(
            format!("cell {x},{z} is outside the {w} x {d} map"),
            "write inside the map; `gridmap_get` shows its size",
        )),
        None => Ok(()),
    }
}

/// Writes `cells` into the map on entity `id`; every cell is checked to be inside the map
/// before anything changes.
fn write(agent: &mut Agent, target: &EditTarget, id: u64, cells: &[Cell]) -> Result<WriteOutput, Errors> {
    match (&target.scene, &target.session) {
        (None, Some(sid)) => {
            load_pending(agent, sid)?;
            let session = crate::session::get_mut(agent, sid)?;
            let world = &mut session.sim.world;
            let shown = format!("session {sid}");
            let mut q = world.query::<(bevy_ecs::entity::Entity, &SceneId, &GridMap)>();
            let Some((e, size)) = q
                .iter(world)
                .find(|(_, s, _)| s.0 == id)
                .map(|(e, _, m)| (e, engine_tilemap::grid_build::check(m)))
            else {
                return Err(no_map(id, &shown));
            };
            let size = size.map_err(|m| {
                bad(
                    format!("the GridMap of entity {id} is malformed: {m}"),
                    "fix the map with `component_set`",
                )
            })?;
            check_cells(cells, size.width, size.depth, size.layers)?;
            let mut changed = 0;
            for &(l, x, z, b) in cells {
                if grid::get_cell(world, e, l, x as i64, z as i64) != Some(b as char) {
                    set_cell(world, e, l, x as i64, z as i64, b as char)
                        .map_err(|m| bad(m, "write inside the map"))?;
                    changed += 1;
                }
            }
            let errors = grid::refresh(world);
            if let Some(d) = errors.into_iter().next() {
                return Err(d.into());
            }
            session.log("edit", format!("gridmap entity {id}: {changed} cells"));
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
                let map = e.components.get_mut("GridMap").ok_or_else(|| no_map(id, shown))?;
                let layers = map
                    .get_mut("layers")
                    .and_then(Value::as_array_mut)
                    .ok_or_else(|| {
                        bad(
                            "the GridMap has no `layers` list",
                            "give it `layers`: [{\"rows\": [...]}]",
                        )
                    })?;
                let mut text: Vec<Vec<Vec<u8>>> = layers
                    .iter()
                    .map(|l| {
                        l.get("rows")?
                            .as_array()?
                            .iter()
                            .map(|r| r.as_str().map(|s| s.as_bytes().to_vec()))
                            .collect::<Option<Vec<_>>>()
                    })
                    .collect::<Option<_>>()
                    .ok_or_else(|| bad("a layer's rows are not text", "rows are strings"))?;
                let d = text.first().map_or(0, Vec::len);
                let w = text.first().and_then(|l| l.first()).map_or(0, Vec::len);
                if text
                    .iter()
                    .any(|l| l.len() != d || l.iter().any(|r| r.len() != w))
                {
                    return Err(bad(
                        "the map's layers differ in size",
                        "make every layer as many rows as layer 0, each as wide",
                    ));
                }
                check_cells(cells, w, d, text.len())?;
                for &(l, x, z, b) in cells {
                    if let Some(c) = text
                        .get_mut(l)
                        .and_then(|l| l.get_mut(z))
                        .and_then(|r| r.get_mut(x))
                        && *c != b
                    {
                        *c = b;
                        changed += 1;
                    }
                }
                for (layer, rows) in layers.iter_mut().zip(text) {
                    layer["rows"] = Value::Array(
                        rows.into_iter()
                            .map(|r| Value::String(String::from_utf8_lossy(&r).into_owned()))
                            .collect(),
                    );
                }
                Ok(())
            })?;
            Ok(WriteOutput {
                target: shown,
                changed,
            })
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct GetInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub entity: u64,
    /// Layer read, 0 at the bottom (default 0).
    #[serde(default)]
    pub layer: usize,
    /// First row of the page (default 0).
    #[serde(default)]
    pub z: usize,
    /// Rows wanted (default and most: as many as fit about 1,600 cells).
    pub count: Option<usize>,
    /// First column (default 0).
    #[serde(default)]
    pub x: usize,
    /// Columns wanted (default: to the edge).
    pub width: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct GetOutput {
    pub width: usize,
    pub depth: usize,
    pub layers: usize,
    /// Palette symbols in order, and those that are solid.
    pub symbols: String,
    pub solid: String,
    /// The rows of the page, columns `x` to `x + width`.
    pub rows: Vec<String>,
    /// The first row not returned, when there is more.
    pub next_z: Option<usize>,
    /// Copies drawn, bulk draws and fixed boxes, after the module built the map (a live
    /// world).
    pub copies: Option<usize>,
    pub draws: Option<usize>,
    pub boxes: Option<usize>,
    /// Why the map is not built, when it is not.
    pub error: Option<String>,
}

fn gridmap_get(agent: &mut Agent, input: GetInput) -> Result<GetOutput, Errors> {
    with_world(agent, &input.target, |_, sim, shown| {
        let world = &mut sim.world;
        let mut q = world.query::<(&SceneId, &GridMap)>();
        let map = q
            .iter(world)
            .find(|(s, _)| s.0 == input.entity)
            .map(|(_, m)| m)
            .ok_or_else(|| no_map(input.entity, shown))?;
        let check = engine_tilemap::grid_build::check(map);
        let layer = map.layers.get(input.layer).ok_or_else(|| {
            bad(
                format!(
                    "the map has {} layers; there is no layer {}",
                    map.layers.len(),
                    input.layer
                ),
                "layers count from 0 at the bottom",
            )
        })?;
        let (w, d) = (layer.rows.first().map_or(0, String::len), layer.rows.len());
        let x0 = input.x.min(w);
        let cols = input.width.unwrap_or(w).min(w - x0);
        let fit = (PAGE_CELLS / cols.max(1)).max(1);
        let count = input.count.unwrap_or(fit).min(fit);
        let z0 = input.z.min(d);
        let z1 = (z0 + count).min(d);
        let rows: Vec<String> = layer.rows[z0..z1]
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
        let layers = map.layers.len();
        let mut error = check.err();
        let info = grid::info(world, input.entity);
        if error.is_none() {
            error = info.as_ref().and_then(|i| i.error.clone());
        }
        Ok(GetOutput {
            width: w,
            depth: d,
            layers,
            symbols,
            solid,
            rows,
            next_z: (z1 < d).then_some(z1),
            copies: info.as_ref().map(|i| i.copies),
            draws: info.as_ref().map(|i| i.draws),
            boxes: info.as_ref().map(|i| i.boxes),
            error,
        })
    })
}
