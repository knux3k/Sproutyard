//! World cell operations (package WLD-11, decisions 0377 and 0378): what is loaded around the
//! anchors, and cutting one large scene into cell files.
//!
//! Ownership: `world_cells_info` borrows the target world for one call and copies numbers
//! out; `world_cells_bake` owns the scenes the bake returns and writes each to its file.

use crate::bad_input as bad;
use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, op, read_text, write_atomic};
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
             band and face, members, kept cells, counters; `x`,`z` (`face`) adds one cell's state.",
            false,
            info,
        ),
        op(
            "world_cells_bake",
            "Cut a scene into `<folder>/<x>_<z>.cell.json` by position; linked entities stay \
             together, anchors and unplaced groups stay in `out`. `far`: also bake far stand-ins.",
            true,
            bake,
        ),
        op(
            "world_cells_far",
            "Bake far stand-ins of a cut world (per cell, 4x4 and 16x16 cells: models as boxes, \
             tiled ground) into `<folder>/far`; adds `FarViews` to the scene if missing.",
            true,
            far_bake,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
pub struct InfoInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub x: Option<i32>,
    pub z: Option<i32>,
    /// Round world: `x` is a column of this face.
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

/// The face grids of a scene's round world (its first entity with `RoundWorld`, by id) for
/// cells of `cell_m`: `None` on flat ground, an error when the sizes do not fit.
fn scene_faces(
    agent: &Agent,
    scene: &engine_core::scene::Scene,
    cell_m: f32,
) -> Result<Option<engine_cells::round::Faces>, Errors> {
    let Some(e) = scene
        .entities
        .iter()
        .filter(|e| e.components.contains_key("RoundWorld"))
        .min_by_key(|e| e.id)
    else {
        return Ok(None);
    };
    let rw = agent
        .registry()
        .value_from_json::<engine_core::round::RoundWorld>("RoundWorld", &e.components["RoundWorld"])
        .map_err(|m| bad(m, "fix RoundWorld"))?;
    match engine_cells::round::Faces::of(&rw, f64::from(cell_m)) {
        Some(f) => Ok(Some(f)),
        None => Err(bad(
            engine_core::round::check(&rw, f64::from(cell_m)).unwrap_or_default(),
            "make face_cells * cell_m a quarter great circle (radius_m * pi / 2) within 2%",
        )),
    }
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
    /// Also bake far stand-ins and add `FarViews` (as `world_cells_far`).
    pub far: Option<bool>,
    /// Write over cell files that exist. What only they hold is lost.
    #[serde(default)]
    pub replace: bool,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub far: Option<FarOutput>,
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
    let faces = scene_faces(agent, &scene, input.cell_m).map_err(|e| e.with_file(&input.scene))?;
    let baked = engine_cells::bake::bake(&scene, agent.registry(), input.cell_m, &folder, faces.as_ref())
        .map_err(|e| e.with_file(&input.scene))?;
    let dir = out
        .parent()
        .map(|p| p.join(&folder))
        .unwrap_or_else(|| folder.clone().into());
    // A cut scene no longer holds what its cells hold: cutting it again would write cells with
    // only what was added since, and with another `cell_m` move the old ones (decision 0772).
    // So any cell file counts, not only those this cut would write.
    if !input.replace {
        let mut there: Vec<String> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".cell.json"))
            .collect();
        there.sort_unstable();
        if let Some(first) = there.first() {
            return Err(bad(
                format!(
                    "{} cell files exist, `{folder}/{first}` first, and would be replaced or misplaced",
                    there.len()
                ),
                "add entities to the cell files themselves, name another `folder`, or give `replace: true` when the scene still holds everything they do",
            ));
        }
    }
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
    let far = match input.far {
        Some(true) => Some(far_bake(
            agent,
            FarInput {
                scene: out_rel.clone(),
            },
        )?),
        _ => None,
    };
    Ok(BakeOutput {
        out: out_rel,
        folder,
        cells: baked.cells.len(),
        moved: baked.moved,
        kept_in_main: baked.main.entities.len(),
        groups: baked.groups,
        largest_cell: baked.largest,
        stale_files,
        far,
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct FarInput {
    /// A scene with `WorldCells` whose cell files are written.
    pub scene: String,
}

#[derive(Serialize, JsonSchema)]
pub struct FarOutput {
    /// Stand-ins written: cells, 4x4 groups, 16x16 groups.
    pub written: [usize; engine_cells::far::LEVELS],
    pub triangles: usize,
    pub bytes: usize,
    pub ground_cells: usize,
    /// Why there is no ground, when the scene has tiled terrain that could not be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ground_skipped: Option<String>,
    /// Older `.far` files left in the folder.
    pub stale_files: usize,
    /// True when `FarViews` was added to the scene.
    pub added_far_views: bool,
}

/// Bakes far stand-ins (WLD-13, decision 0448) from the scene's cell files and its tiled
/// ground. Ownership: the parsed scene and the ground sampler live for this call; the bake
/// holds one 16 by 16 group of cells at a time.
fn far_bake(agent: &mut Agent, input: FarInput) -> Result<FarOutput, Errors> {
    let path = agent.resolve(&input.scene)?;
    let text = read_text(&path, &input.scene)?;
    let mut scene = engine_core::scene::parse(&text).map_err(|e| e.with_file(&input.scene))?;
    let Some(wc) = scene.resources.get("WorldCells") else {
        return Err(bad(
            "the scene has no WorldCells",
            "cut it first: world_cells_bake (with far: true does both)",
        ));
    };
    let cells = agent
        .registry()
        .value_from_json::<WorldCells>("WorldCells", wc)
        .map_err(|e| bad(e, "fix WorldCells"))?;
    let scene_dir = path
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_default();
    let cells_dir = {
        let p = std::path::Path::new(&cells.folder);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            scene_dir.join(p)
        }
    };
    let faces = scene_faces(agent, &scene, cells.cell_m).map_err(|e| e.with_file(&input.scene))?;
    let (mut ground, ground_skipped) = ground_of(agent, &scene, &scene_dir);
    let far_dir = engine_cells::far::folder(&cells_dir);
    std::fs::create_dir_all(&far_dir).map_err(|e| {
        Errors::from(Diagnostic::error(
            engine_core::error::codes::IO_WRITE,
            format!("cannot make {}/far: {e}", cells.folder),
        ))
    })?;
    let folder = cells.folder.clone();
    let mut write = |p: &std::path::Path, bytes: &[u8]| -> Result<(), String> {
        let shown = format!(
            "{folder}/far/{}",
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        );
        write_atomic(p, &shown, bytes).map_err(|e| e.0.first().map_or(String::new(), |d| d.message.clone()))
    };
    let baked = engine_cells::far::bake(
        &cells_dir,
        &scene_dir,
        cells.cell_m,
        faces.as_ref(),
        ground
            .as_mut()
            .map(|g| g as &mut dyn engine_cells::far::GroundSource),
        &mut write,
    )
    .map_err(|e| {
        Errors::from(Diagnostic::error(engine_core::error::codes::IO_WRITE, e).file(&input.scene))
    })?;
    let added_far_views = !scene.resources.contains_key("FarViews");
    if added_far_views {
        let d = engine_cells::FarViews::default();
        scene.resources.insert(
            "FarViews".into(),
            serde_json::json!({
                "range_m": d.range_m,
                "detail": d.detail,
                "fade_ticks": d.fade_ticks,
                "loads_per_frame": d.loads_per_frame,
                "rebuilds_per_frame": d.rebuilds_per_frame,
            }),
        );
        write_atomic(&path, &input.scene, scene.to_text().as_bytes())?;
    }
    Ok(FarOutput {
        written: baked.written,
        triangles: baked.triangles,
        bytes: baked.bytes,
        ground_cells: baked.ground_cells,
        ground_skipped,
        stale_files: baked.stale_files,
        added_far_views,
    })
}

/// The ground of the first entity with `TerrainTiles` (by id), as a bake reads it.
#[cfg(feature = "terrain")]
struct TileGround(engine_terrain::tiles::FarGround);

#[cfg(feature = "terrain")]
impl engine_cells::far::GroundSource for TileGround {
    fn sample(&mut self, x: f64, z: f64) -> Option<(f32, [f32; 4])> {
        self.0.sample(x, z)
    }

    fn extent(&self) -> [f64; 4] {
        self.0.extent()
    }

    fn on_face(&mut self, face: usize, u: f64, v: f64) -> Option<(f32, [f32; 4])> {
        self.0.on_face(face, u, v)
    }
}

#[cfg(feature = "terrain")]
fn ground_of(
    agent: &Agent,
    scene: &engine_core::scene::Scene,
    dir: &std::path::Path,
) -> (Option<TileGround>, Option<String>) {
    let mut list: Vec<&engine_core::scene::SceneEntity> = scene
        .entities
        .iter()
        .filter(|e| e.components.contains_key("TerrainTiles"))
        .collect();
    list.sort_by_key(|e| e.id);
    let Some(e) = list.first() else {
        return (None, None);
    };
    let made = (|| -> Result<TileGround, String> {
        let rw = match e.components.get("RoundWorld") {
            Some(v) => Some(
                agent
                    .registry()
                    .value_from_json::<engine_core::round::RoundWorld>("RoundWorld", v)?,
            ),
            None => None,
        };
        let t = agent
            .registry()
            .value_from_json::<engine_terrain::TerrainTiles>("TerrainTiles", &e.components["TerrainTiles"])?;
        let at = e
            .components
            .get("Transform")
            .and_then(|t| t.get("translation"))
            .map_or([0.0; 3], |p| {
                let f = |k: &str| p.get(k).and_then(serde_json::Value::as_f64).unwrap_or(0.0) as f32;
                [f("x"), f("y"), f("z")]
            });
        let recipe = match e
            .components
            .get("WorldRecipe")
            .and_then(|r| r.get("file"))
            .and_then(serde_json::Value::as_str)
        {
            Some(file) => {
                Some(std::fs::read_to_string(dir.join(file)).map_err(|err| format!("{file}: {err}"))?)
            }
            None => None,
        };
        engine_terrain::tiles::FarGround::new(&t, at, dir, recipe.as_deref(), rw.as_ref()).map(TileGround)
    })();
    match made {
        Ok(g) => (Some(g), None),
        Err(e) => (None, Some(e)),
    }
}

#[cfg(not(feature = "terrain"))]
struct TileGround;

#[cfg(not(feature = "terrain"))]
impl engine_cells::far::GroundSource for TileGround {
    fn sample(&mut self, _: f64, _: f64) -> Option<(f32, [f32; 4])> {
        None
    }

    fn extent(&self) -> [f64; 4] {
        [0.0; 4]
    }
}

#[cfg(not(feature = "terrain"))]
fn ground_of(
    _: &Agent,
    scene: &engine_core::scene::Scene,
    _: &std::path::Path,
) -> (Option<TileGround>, Option<String>) {
    let tiled = scene
        .entities
        .iter()
        .any(|e| e.components.contains_key("TerrainTiles"));
    (None, tiled.then(|| "built without the terrain feature".into()))
}
