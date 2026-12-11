//! World cell operations (package WLD-11, decisions 0377 and 0378): what is loaded around the
//! anchors, and cutting one large scene into cell files.
//!
//! Ownership: `world_cells_info` borrows the target world for one call and copies numbers
//! out; `world_cells_bake` owns the scenes the bake returns and writes each to its file.

use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, codes, op, read_text, write_atomic};
use engine_cells::{CellCache, CellStats, CellView, InCell, WorldCellState, WorldCells};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "world_cells_info",
            "Cells around the anchors after `ticks`: settings, live and arriving counts, live per \
             band (and per face on a round world), members, kept cells, counters; `x`,`z` adds \
             one cell's state (`face` makes `x` a column of that face).",
            false,
            info,
        ),
        op(
            "world_cells_bake",
            "Cut a scene into `<folder>/<x>_<z>.cell.json` by position; linked entities stay \
             together, anchors and unplaced groups stay in `out`.",
            true,
            bake,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
pub struct InfoInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub x: Option<i32>,
    pub z: Option<i32>,
    /// Round world: the face (0 to 5) `x` counts on.
    pub face: Option<u8>,
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct Arriving {
    pub x: i32,
    pub z: i32,
    pub due: u64,
    pub arrived: u32,
    pub total: u32,
}

#[derive(Serialize, JsonSchema)]
pub struct InfoOutput {
    pub tick: u64,
    pub cell_m: f32,
    pub lead: u32,
    pub per_tick: u32,
    pub anchors: usize,
    pub live: usize,
    pub arriving: usize,
    pub live_per_band: Vec<usize>,
    /// Round world: live cells per face (0 +X, 1 -X, 2 +Y, 3 -Y, 4 +Z, 5 -Z).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live_per_face: Option<[usize; 6]>,
    pub members: usize,
    pub kept_cells: usize,
    pub kept_bytes: usize,
    #[schemars(with = "serde_json::Value")]
    pub stats: CellStats,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell: Option<&'static str>,
    pub arriving_cells: Vec<Arriving>,
}

fn bad(message: impl Into<String>, fix: &str) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, message).fix(fix).into()
}

fn info(agent: &mut Agent, input: InfoInput) -> Result<InfoOutput, Errors> {
    let limit = input.limit.unwrap_or(8).min(64);
    with_world(agent, &input.target, |_, sim, _| {
        let world = &mut sim.world;
        let Some(cells) = world.get_resource::<WorldCells>().cloned() else {
            return Err(bad(
                "the scene has no WorldCells",
                "add the WorldCells resource (or run world_cells_bake on a large scene)",
            ));
        };
        let tick = world
            .get_resource::<engine_core::builtin::SimClock>()
            .map_or(0, |c| c.tick);
        let state = world
            .get_resource::<WorldCellState>()
            .cloned()
            .unwrap_or_default();
        let view = world.get_resource::<CellView>().cloned().unwrap_or_default();
        let stats = world
            .get_resource::<CellCache>()
            .map(|c| c.stats)
            .unwrap_or_default();
        let mut per_band = vec![0usize; cells.bands.len() + 1];
        let mut per_face = view.faces.map(|_| [0usize; 6]);
        for c in &state.live {
            let mid = match view.faces {
                // Round world (decision 0605): the cell's middle on the sphere.
                Some(f) => {
                    let face = (i64::from(c.x) / f.n).clamp(0, 5) as usize;
                    if let Some(p) = per_face.as_mut() {
                        p[face] += 1;
                    }
                    let s = (i64::from(c.x) - face as i64 * f.n) as f64 + 0.5;
                    let t = f64::from(c.z) + 0.5;
                    f.sphere
                        .point_at(face, s * f.cell_m, t * f.cell_m, 0.0)
                        .map(|v| v as f32)
                }
                None => [
                    (c.x as f32 + 0.5) * cells.cell_m,
                    0.0,
                    (c.z as f32 + 0.5) * cells.cell_m,
                ],
            };
            if let Some(b) = view.band(mid) {
                per_band[(b as usize).min(cells.bands.len())] += 1;
            }
        }
        let members = world
            .try_query::<&InCell>()
            .map_or(0, |mut q| q.iter(world).count());
        let cell = match (input.x, input.z) {
            (Some(x), Some(z)) => {
                let x = match (input.face, view.faces) {
                    (Some(f), Some(faces)) if f < 6 => (i64::from(f) * faces.n + i64::from(x))
                        .clamp(i64::from(i32::MIN), i64::from(i32::MAX))
                        as i32,
                    (Some(_), _) => {
                        return Err(bad(
                            "`face` is 0 to 5 and needs a round world (RoundWorld)",
                            "leave `face` out on flat ground",
                        ));
                    }
                    (None, _) => x,
                };
                Some(view.state(x, z).as_str())
            }
            (None, None) => None,
            _ => return Err(bad("give both `x` and `z`, or neither", "add the other one")),
        };
        Ok(InfoOutput {
            tick,
            cell_m: cells.cell_m,
            lead: cells.lead,
            per_tick: cells.per_tick,
            anchors: view.anchors.len(),
            live: state.live.len(),
            arriving: state.arriving.len(),
            live_per_band: per_band,
            live_per_face: per_face,
            members,
            kept_cells: state.stored.len(),
            kept_bytes: state.stored.iter().map(|s| s.entities.len()).sum(),
            stats,
            cell,
            arriving_cells: state
                .arriving
                .iter()
                .take(limit)
                .map(|a| Arriving {
                    x: a.x,
                    z: a.z,
                    due: a.due,
                    arrived: a.next,
                    total: a.total,
                })
                .collect(),
        })
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct BakeInput {
    pub scene: String,
    /// Default: `scene`.
    pub out: Option<String>,
    pub cell_m: f32,
    /// Relative to `out` (default `cells`).
    pub folder: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct BakeOutput {
    pub out: String,
    pub folder: String,
    pub cells: usize,
    pub moved: usize,
    pub kept_in_main: usize,
    pub groups: usize,
    pub largest_cell: usize,
    /// Older `.cell.json` files left in the folder.
    pub stale_files: usize,
}

fn bake(agent: &mut Agent, input: BakeInput) -> Result<BakeOutput, Errors> {
    let folder = input.folder.unwrap_or_else(|| "cells".into());
    if folder.is_empty() || folder.contains("..") {
        return Err(bad(
            "`folder` must name a folder below the scene's",
            "use e.g. \"cells\"",
        ));
    }
    let out_rel = input.out.unwrap_or_else(|| input.scene.clone());
    let src = agent.resolve(&input.scene)?;
    let out = agent.resolve(&out_rel)?;
    let text = read_text(&src, &input.scene)?;
    let scene = engine_core::scene::parse(&text).map_err(|e| e.with_file(&input.scene))?;
    let baked = engine_cells::bake::bake(&scene, agent.registry(), input.cell_m, &folder)
        .map_err(|e| e.with_file(&input.scene))?;
    let dir = out
        .parent()
        .map(|p| p.join(&folder))
        .unwrap_or_else(|| folder.clone().into());
    std::fs::create_dir_all(&dir).map_err(|e| {
        Errors::from(Diagnostic::error(
            engine_core::error::codes::IO_WRITE,
            format!("cannot make {folder}: {e}"),
        ))
    })?;
    let mut written: BTreeMap<String, ()> = BTreeMap::new();
    for (c, s) in &baked.cells {
        let name = engine_cells::bake::file_name(*c);
        let shown = format!("{folder}/{name}");
        write_atomic(&dir.join(&name), &shown, s.to_text().as_bytes())?;
        written.insert(name, ());
    }
    let stale_files = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    n.ends_with(".cell.json") && !written.contains_key(&n)
                })
                .count()
        })
        .unwrap_or(0);
    write_atomic(&out, &out_rel, baked.main.to_text().as_bytes())?;
    Ok(BakeOutput {
        out: out_rel,
        folder,
        cells: baked.cells.len(),
        moved: baked.moved,
        kept_in_main: baked.main.entities.len(),
        groups: baked.groups,
        largest_cell: baked.largest,
        stale_files,
    })
}
