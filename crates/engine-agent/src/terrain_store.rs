//! Ground store operations (package WLD-16, decisions 0579 and 0580): define stores on a
//! ground, change their amounts exactly, read them back.
//!
//! Every change goes through the terrain module's own [`stores::edit`], so a file, a live
//! session, a script and a Rust module make the same bytes. A scene file is changed by loading
//! it into a world, editing there and writing back only the `GroundStores` component.
//!
//! Ownership: inputs are owned by the operation; the world is borrowed from the session or
//! from the temporary world `with_world` builds.

use crate::edit::{EditTarget, apply, load_pending};
use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, codes, op};
use bevy_ecs::entity::Entity;
use bevy_ecs::world::World;
use engine_core::ground::{GroundRead, StoreEdit, StoreEditMode, to_mm};
use engine_core::scene::SceneId;
use engine_core::{Diagnostic, Errors};
use engine_terrain::stores::{self, GroundStore, GroundStores};
use engine_terrain::{Terrain, TerrainTiles, tiles};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "terrain_store_edit",
            "Define ground stores on a Terrain or TerrainTiles (`define`: [{name, unit, cell_mm, \
             cap, spread, cm3_per_unit, thresholds, start}]), then apply `edits`: give, take, \
             move (`to`), soak or spring (fluid `kind`) `amount` per cell in a circle (`x`, `z`, \
             `radius` m). Returns the units each edit moved.",
            true,
            terrain_store_edit,
        ),
        op(
            "terrain_store_read",
            "Read a ground store over up to 32 x 32 samples of `cell_m` (default its cell) \
             from `x`, `z`: amounts, sum, version.",
            false,
            terrain_store_read,
        ),
        op(
            "terrain_store_info",
            "Read a ground's stores: cells, caps, ledgers, loaded sum, tiles, bytes.",
            false,
            terrain_store_info,
        ),
    ]
}

fn bad(message: impl Into<String>, fix: impl Into<String>) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, message).fix(fix).into()
}

fn no_ground(id: u64, target: &str) -> Errors {
    Diagnostic::error(
        codes::NO_ENTITY,
        format!("{target} has no entity {id} with a Terrain or TerrainTiles"),
    )
    .entity(id)
    .fix("`terrain_create` or `terrain_tiles_create` adds ground")
    .into()
}

/// Most edits per call, and most samples per read.
const MAX_EDITS: usize = 256;
const MAX_READ: usize = 32;

/// The ground entity with scene id `id` and whether it is tiled.
fn find(world: &mut World, id: u64) -> Option<(Entity, bool)> {
    let mut q = world.query::<(Entity, &SceneId, Option<&Terrain>, Option<&TerrainTiles>)>();
    q.iter(world)
        .find(|(_, s, one, tiled)| s.0 == id && (one.is_some() || tiled.is_some()))
        .map(|(e, _, _, tiled)| (e, tiled.is_some()))
}

#[derive(Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Give,
    Take,
    Move,
    Soak,
    Spring,
}

#[derive(Deserialize, JsonSchema)]
pub struct EditRow {
    pub mode: Mode,
    pub store: String,
    #[serde(default)]
    pub to: String,
    #[serde(default)]
    pub kind: String,
    pub x: f64,
    pub z: f64,
    #[serde(default)]
    pub radius: f64,
    pub amount: u64,
}

#[derive(Deserialize, JsonSchema)]
pub struct EditInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub entity: u64,
    #[serde(default)]
    pub define: Vec<Value>,
    #[serde(default)]
    pub edits: Vec<EditRow>,
}

#[derive(Serialize, JsonSchema)]
pub struct EditOutput {
    pub target: String,
    pub moved: Vec<u64>,
}

fn row(r: &EditRow) -> StoreEdit {
    StoreEdit {
        mode: match r.mode {
            Mode::Give => StoreEditMode::Give,
            Mode::Take => StoreEditMode::Take,
            Mode::Move => StoreEditMode::Move,
            Mode::Soak => StoreEditMode::Soak,
            Mode::Spring => StoreEditMode::Spring,
        },
        store: r.store.clone(), // the edit owns its names
        to: r.to.clone(),
        kind: r.kind.clone(),
        x: r.x,
        z: r.z,
        radius: r.radius,
        amount: r.amount,
    }
}

/// Adds or replaces the defined stores on `e`, keeping the module-written lists.
fn define(world: &mut World, e: Entity, list: &[Value]) -> Result<(), Errors> {
    if list.is_empty() {
        return Ok(());
    }
    let mut defs = Vec::with_capacity(list.len());
    for (i, v) in list.iter().enumerate() {
        let d: GroundStore = serde_json::from_value(v.clone()) // serde reads an owned value
            .map_err(|m| {
                bad(
                    format!("define {i}: {m}"),
                    "see terrain_store_edit for the fields",
                )
            })?;
        defs.push(d);
    }
    let mut g = world.get::<GroundStores>(e).cloned().unwrap_or_default();
    for d in defs {
        match g.stores.iter_mut().find(|s| s.name == d.name) {
            Some(s) => *s = d,
            None => g.stores.push(d),
        }
    }
    world.entity_mut(e).insert(g);
    Ok(())
}

/// Defines and applies the edits in one world; what each edit moved.
fn run_edits(
    world: &mut World,
    id: u64,
    (e, tiled): (Entity, bool),
    input: &EditInput,
    load: bool,
) -> Result<Vec<u64>, Errors> {
    define(world, e, &input.define)?;
    if world.get::<GroundStores>(e).is_none() {
        return Err(bad(
            format!("entity {id} has no GroundStores"),
            "add stores with `define`",
        ));
    }
    let errors = engine_terrain::refresh(world);
    if let Some(d) = errors.into_iter().find(|d| d.entity == Some(id)) {
        return Err(d.into());
    }
    stores::ensure(world);
    if stores::info(world, id).is_none() {
        let msg = stores_error(world, id).unwrap_or_else(|| "the stores could not be built".into());
        return Err(Diagnostic::error(engine_terrain::codes::STORE, msg)
            .entity(id)
            .fix("fix the store the message names")
            .into());
    }
    let mut moved = Vec::with_capacity(input.edits.len());
    for (i, r) in input.edits.iter().enumerate() {
        if tiled && load {
            tiles::load_around(world, e, r.x, r.z, r.radius + 16.0)
                .map_err(|m| bad(format!("edit {i}: {m}"), "check the tile files"))?;
            let _ = engine_terrain::refresh(world);
        }
        let m = stores::edit(world, Some(id), &row(r)).map_err(|m| {
            let code = if m.starts_with(engine_terrain::codes::TILE_UNLOADED) {
                engine_terrain::codes::TILE_UNLOADED
            } else {
                codes::BAD_INPUT
            };
            Errors::from(Diagnostic::error(code, format!("edit {i}: {m}")).fix(
                "a store edit needs its tiles loaded; a soak or spring needs cm3_per_unit and a FluidField",
            ))
        })?;
        moved.push(m);
    }
    Ok(moved)
}

/// The newest store error of ground `id` in the event log.
fn stores_error(world: &World, id: u64) -> Option<String> {
    let log = world.get_resource::<engine_core::module::EventLog>()?;
    log.events
        .iter()
        .rev()
        .find(|ev| ev.kind == "terrain_error" && ev.entity == Some(id))
        .and_then(|ev| {
            ev.detail
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
}

fn terrain_store_edit(agent: &mut Agent, input: EditInput) -> Result<EditOutput, Errors> {
    if input.edits.len() > MAX_EDITS || (input.edits.is_empty() && input.define.is_empty()) {
        return Err(bad(
            "give 1 to 256 edits, or stores to define",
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
            let found = find(world, id).ok_or_else(|| no_ground(id, &shown))?;
            let moved = run_edits(world, id, found, &input, false)?;
            session.log(
                "edit",
                format!("ground stores of entity {id}: {} edits", moved.len()),
            );
            Ok(EditOutput { target: shown, moved })
        }
        (Some(scene), None) => {
            let target = WorldTarget {
                session: None,
                scene: Some(scene.clone()),
                seed: 0,
                ticks: 0,
                input: None,
            };
            let (moved, value) = with_world(agent, &target, |_, sim, shown| {
                let world = &mut sim.world;
                let found = find(world, id).ok_or_else(|| no_ground(id, shown))?;
                let moved = run_edits(world, id, found, &input, true)?;
                stores::flush(world);
                let g = world
                    .get::<GroundStores>(found.0)
                    .ok_or_else(|| no_ground(id, shown))?;
                let value = serde_json::to_value(g).map_err(|m| bad(m.to_string(), "report this"))?;
                Ok((moved, value))
            })?;
            let (shown, _) = apply(agent, &input.target, |s, shown| {
                let ent = s
                    .entities
                    .iter_mut()
                    .find(|x| x.id == id)
                    .ok_or_else(|| no_ground(id, shown))?;
                ent.components.insert("GroundStores".into(), value);
                Ok(())
            })?;
            Ok(EditOutput { target: shown, moved })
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
pub struct ReadInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub entity: u64,
    pub store: String,
    pub x: f64,
    pub z: f64,
    pub columns: usize,
    pub rows: usize,
    pub cell_m: Option<f64>,
}

#[derive(Serialize, JsonSchema)]
pub struct ReadOutput {
    pub values: Vec<u64>,
    pub sum: u64,
    pub on: usize,
    pub version: u64,
}

fn terrain_store_read(agent: &mut Agent, input: ReadInput) -> Result<ReadOutput, Errors> {
    if input.columns == 0 || input.rows == 0 || input.columns > MAX_READ || input.rows > MAX_READ {
        return Err(bad(
            "columns and rows are 1 to 32",
            "read a large area in several calls",
        ));
    }
    with_world(agent, &input.target, |_, sim, shown| {
        let world = &mut sim.world;
        find(world, input.entity).ok_or_else(|| no_ground(input.entity, shown))?;
        let _ = engine_terrain::refresh(world);
        let info = stores::info(world, input.entity).ok_or_else(|| {
            bad(
                format!("entity {} has no working ground stores", input.entity),
                "terrain_store_info says why",
            )
        })?;
        let cell_m = match input.cell_m {
            Some(c) if c > 0.0 => c,
            Some(_) => return Err(bad("cell_m must be above 0", "leave it out for the store's cell")),
            None => info
                .stores
                .iter()
                .find(|s| s.name == input.store)
                .map(|s| s.cell_m)
                .ok_or_else(|| {
                    bad(
                        format!("no store `{}`", input.store),
                        "terrain_store_info lists the stores",
                    )
                })?,
        };
        let read = GroundRead {
            x_mm: to_mm(input.x),
            z_mm: to_mm(input.z),
            cell_mm: to_mm(cell_m).max(1),
            columns: input.columns,
            rows: input.rows,
        };
        let mut values = vec![0u64; read.len()];
        let on = stores::read(world, Some(input.entity), &input.store, &read, &mut values);
        Ok(ReadOutput {
            sum: values.iter().sum(),
            on,
            version: stores::version(world, &input.store, read.x_mm, read.z_mm),
            values,
        })
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct InfoInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub entity: u64,
}

#[derive(Serialize, JsonSchema)]
pub struct StoreRow {
    pub name: String,
    pub cap: u32,
    pub cell_m: f64,
    pub cells_per_tile: [usize; 2],
    pub spread: u32,
    pub started: u64,
    pub given: u64,
    pub taken: u64,
    pub total: u64,
    pub loaded_sum: u64,
}

#[derive(Serialize, JsonSchema)]
pub struct InfoOutput {
    pub stores: Vec<StoreRow>,
    pub tiles_loaded: usize,
    pub tiles_made: usize,
    pub bytes: usize,
    pub dropped_events: u64,
}

fn terrain_store_info(agent: &mut Agent, input: InfoInput) -> Result<InfoOutput, Errors> {
    with_world(agent, &input.target, |_, sim, shown| {
        let world = &mut sim.world;
        find(world, input.entity).ok_or_else(|| no_ground(input.entity, shown))?;
        let _ = engine_terrain::refresh(world);
        let i = stores::info(world, input.entity).ok_or_else(|| {
            let msg = stores_error(world, input.entity)
                .unwrap_or_else(|| format!("entity {} has no GroundStores", input.entity));
            Errors::from(
                Diagnostic::error(engine_terrain::codes::STORE, msg)
                    .entity(input.entity)
                    .fix("terrain_store_edit with `define` adds stores"),
            )
        })?;
        Ok(InfoOutput {
            stores: i
                .stores
                .into_iter()
                .map(|s| StoreRow {
                    name: s.name,
                    cap: s.cap,
                    cell_m: s.cell_m,
                    cells_per_tile: s.cells_per_tile,
                    spread: s.spread,
                    started: s.started,
                    given: s.given,
                    taken: s.taken,
                    total: s.total,
                    loaded_sum: s.loaded_sum,
                })
                .collect(),
            tiles_loaded: i.tiles_loaded,
            tiles_made: i.tiles_made,
            bytes: i.bytes,
            dropped_events: i.dropped_events,
        })
    })
}
