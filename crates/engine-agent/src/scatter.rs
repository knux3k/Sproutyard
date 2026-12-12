//! Scatter operations. `scatter_preview` (decision 0431) answers how many copies a `Scatter`
//! places and where they thin out, in counts, never positions, so an agent can tune density,
//! limits and the mask in a few calls.
//!
//! Scatter as state (package WLD-17, decision 0581), for a scatter with a `ScatterState`:
//! `scatter_take` and `scatter_put` take a copy out as an entity and make one a row again (or
//! plant a new one), `scatter_set_stage` moves rows between stages and sets a row's numbers,
//! `scatter_find` names rows near a point or the first along a ray, `scatter_count` counts
//! rows by item and stage. Edits act on a live session; finding and counting read a session
//! or a scene run for some ticks.
//!
//! A scatter is written with the entity operations (`entity_add` with a `Scatter`).
//!
//! Ownership: the world is borrowed from the session or from the temporary world
//! `with_world` builds; the answers are owned values.

use crate::edit::load_pending;
use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, codes, op};
use engine_core::module::{ScatterFilter, ScatterPlant, ScatterRowView};
use engine_core::scene::SceneId;
use engine_core::{Diagnostic, Errors, Sim};
use engine_scatter::copies::{self, Counts};
use engine_scatter::{Scatter, ScatterInfo};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Most scatters one preview reports.
const MAX_SCATTERS: usize = 4;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "scatter_preview",
            "Counts of a Scatter (or the first 4): grid points, copies per item, candidates dropped \
             (no surface, height, slope, mask), colliders, copies per block of cells, and a hash \
             of the placement. Counts only, never positions.",
            false,
            scatter_preview,
        ),
        op(
            "scatter_take",
            "Take copy `row` out of a session's scatter (with a ScatterState) as an entity, at its \
             place, to carry, cut or throw.",
            true,
            take,
        ),
        op(
            "scatter_put",
            "Make the copy entity `put` stands for a row again where it stands, or plant a new copy \
             of `item` at `at` (stage, turn_degrees, scale). Returns the row.",
            true,
            put,
        ),
        op(
            "scatter_set_stage",
            "Move a session's scatter rows that pass the filter (`item`, `from_stage`, `near` \
             [x, z, r], `cells`) to `stage`, at most `limit`; or set row `row`'s two numbers `data`.",
            true,
            set_stage,
        ),
        op(
            "scatter_find",
            "Scatter rows nearest `near` [x, y, z, r] across the ground (paged), or the first copy \
             along `ray` {origin, direction, max}: row, item, stage, numbers, place.",
            false,
            find,
        ),
        op(
            "scatter_count",
            "Rows of a scatter with a ScatterState that pass the filter, per item and per stage, \
             with changed cells and planted rows.",
            false,
            count,
        ),
    ]
}

fn bad(message: impl Into<String>) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, message.into())
        .fix("`scatter_count` and `scatter_find` show a scatter's rows; edits need a ScatterState")
        .into()
}

/// Runs a scatter edit on a live session.
fn in_session<T>(
    agent: &mut Agent,
    session: &str,
    what: &str,
    f: impl FnOnce(&mut Sim) -> Result<T, String>,
) -> Result<T, Errors> {
    load_pending(agent, session)?;
    let s = crate::session::get_mut(agent, session)?;
    engine_scatter::refresh(&mut s.sim.world);
    let out = f(&mut s.sim).map_err(bad)?;
    s.log("edit", format!("scatter: {what}"));
    Ok(out)
}

/// Which rows: every condition given must hold.
#[derive(Deserialize, JsonSchema, Default, Clone, Copy)]
pub struct Filter {
    pub item: Option<u32>,
    pub from_stage: Option<u32>,
    /// World x, z and radius across the ground.
    pub near: Option<[f32; 3]>,
    /// Cell indexes `from..to`.
    pub cells: Option<[u32; 2]>,
}

impl Filter {
    fn get(&self) -> ScatterFilter {
        ScatterFilter {
            item: self.item,
            stage: self.from_stage,
            near: self.near,
            cells: self.cells,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct TakeInput {
    pub session: String,
    /// The entity with the `Scatter` and `ScatterState`.
    pub scatter: u64,
    pub row: u64,
}

#[derive(Serialize, JsonSchema)]
pub struct TakeOutput {
    pub entity: u64,
    pub row: u64,
}

fn take(agent: &mut Agent, input: TakeInput) -> Result<TakeOutput, Errors> {
    let entity = in_session(agent, &input.session, "take", |sim| {
        // The prefab spawn needs the registry while the world changes: the world is moved out
        // for the call (an empty world is a few small allocations) and back after.
        let mut world = std::mem::take(&mut sim.world);
        let out = copies::take(&mut world, Some(sim.registry()), input.scatter, input.row);
        sim.world = world;
        out
    })?;
    Ok(TakeOutput {
        entity,
        row: input.row,
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct PlantInput {
    pub item: u32,
    pub stage: Option<u32>,
    pub at: [f32; 3],
    pub turn_degrees: Option<f32>,
    pub scale: Option<f32>,
}

#[derive(Deserialize, JsonSchema)]
pub struct PutInput {
    pub session: String,
    /// The entity a copy was taken out as.
    pub put: Option<u64>,
    /// Or: plant a new copy in this scatter.
    pub scatter: Option<u64>,
    pub plant: Option<PlantInput>,
}

#[derive(Serialize, JsonSchema)]
pub struct RowOutput {
    pub row: u64,
}

fn put(agent: &mut Agent, input: PutInput) -> Result<RowOutput, Errors> {
    let row = match (input.put, input.scatter, input.plant) {
        (Some(e), None, None) => {
            in_session(agent, &input.session, "put", |sim| copies::put(&mut sim.world, e))?
        }
        (None, Some(s), Some(p)) => in_session(agent, &input.session, "plant", |sim| {
            copies::plant(
                &mut sim.world,
                s,
                ScatterPlant {
                    item: p.item,
                    stage: p.stage.unwrap_or(0),
                    at: p.at,
                    turn_degrees: p.turn_degrees.unwrap_or(0.0),
                    scale: p.scale.unwrap_or(1.0),
                },
            )
        })?,
        _ => {
            return Err(bad(
                "give `put` (an entity) to put a copy back, or `scatter` and `plant`",
            ));
        }
    };
    Ok(RowOutput { row })
}

#[derive(Deserialize, JsonSchema)]
pub struct StageInput {
    pub session: String,
    pub scatter: u64,
    /// With `limit` and the filter: the stage to move rows to (0 to 255).
    pub stage: Option<u32>,
    /// Most rows to move (default 10,000).
    pub limit: Option<u64>,
    #[serde(flatten)]
    pub filter: Filter,
    /// Or: set this row's two numbers to `data`.
    pub row: Option<u64>,
    pub data: Option<[i32; 2]>,
}

#[derive(Serialize, JsonSchema)]
pub struct StageOutput {
    /// Rows changed.
    pub rows: u64,
}

fn set_stage(agent: &mut Agent, input: StageInput) -> Result<StageOutput, Errors> {
    let rows = match (input.stage, input.row, input.data) {
        (Some(stage), None, None) => in_session(agent, &input.session, "stage", |sim| {
            copies::set_stage(
                &mut sim.world,
                input.scatter,
                input.filter.get(),
                stage,
                input.limit.unwrap_or(10_000),
            )
        })?,
        (None, Some(row), Some(data)) => {
            in_session(agent, &input.session, "data", |sim| {
                copies::set_data(&mut sim.world, input.scatter, row, data)
            })?;
            1
        }
        _ => {
            return Err(bad(
                "give `stage` (and a filter) to move rows, or `row` and `data`",
            ));
        }
    };
    Ok(StageOutput { rows })
}

#[derive(Deserialize, JsonSchema)]
pub struct Ray {
    pub origin: [f32; 3],
    pub direction: [f32; 3],
    /// Metres (default 100).
    pub max: Option<f32>,
}

#[derive(Deserialize, JsonSchema)]
pub struct FindInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    /// One scatter; every scatter with a state when left out.
    pub scatter: Option<u64>,
    /// World x, y, z and a radius across the ground.
    pub near: Option<[f32; 4]>,
    pub ray: Option<Ray>,
    /// Rows per page (default 16, at most 64) and the page (from 0).
    pub limit: Option<usize>,
    pub page: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct Found {
    pub scatter: u64,
    pub row: u64,
    pub item: u32,
    pub stage: u32,
    pub age: u32,
    pub data: [i32; 2],
    pub at: [f64; 3],
    pub turn_degrees: f64,
    pub scale: f64,
    pub distance: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct FindOutput {
    pub rows: Vec<Found>,
    /// More rows on later pages.
    pub more: bool,
}

fn found(v: ScatterRowView) -> Found {
    // Millimetres and tenths of a degree are all an agent needs, in fewer tokens.
    let r = |x: f32, k: f64| (f64::from(x) * k).round() / k;
    let r3 = |a: [f32; 3]| a.map(|x| r(x, 1000.0));
    Found {
        scatter: v.scatter,
        row: v.row,
        item: v.item,
        stage: v.stage,
        age: v.age,
        data: v.data,
        at: r3(v.position),
        turn_degrees: r(v.turn_degrees, 10.0),
        scale: r(v.scale, 1000.0),
        distance: r(v.distance, 1000.0),
    }
}

fn find(agent: &mut Agent, input: FindInput) -> Result<FindOutput, Errors> {
    let scatter = input.scatter.unwrap_or(0);
    with_world(agent, &input.target, |_, sim, _| {
        let world = &mut sim.world;
        engine_scatter::refresh(world);
        match (input.near, &input.ray) {
            (Some([x, y, z, r]), None) => {
                let limit = input.limit.unwrap_or(16).clamp(1, copies::MAX_FOUND);
                let skip = input.page.unwrap_or(0) * limit;
                let mut rows = copies::near(world, scatter, [x, y, z], r, limit + 1, skip);
                let more = rows.len() > limit;
                rows.truncate(limit);
                Ok(FindOutput {
                    rows: rows.into_iter().map(found).collect(),
                    more,
                })
            }
            (None, Some(ray)) => {
                let hit = copies::ray(
                    world,
                    scatter,
                    ray.origin,
                    ray.direction,
                    ray.max.unwrap_or(100.0),
                );
                Ok(FindOutput {
                    rows: hit.into_iter().map(found).collect(),
                    more: false,
                })
            }
            _ => Err(bad("give `near` [x, y, z, r] or `ray`")),
        }
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct CountInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub scatter: u64,
    #[serde(flatten)]
    pub filter: Filter,
}

fn count(agent: &mut Agent, input: CountInput) -> Result<CountOutput, Errors> {
    with_world(agent, &input.target, |_, sim, _| {
        let world = &mut sim.world;
        engine_scatter::refresh(world);
        let c = copies::counts(world, input.scatter, &input.filter.get()).map_err(bad)?;
        Ok(CountOutput { counts: c })
    })
}

#[derive(Serialize, JsonSchema)]
pub struct CountOutput {
    /// Rows, per item and per stage, changed cells, planted rows, stage-pass moves.
    #[schemars(with = "serde_json::Value")]
    #[serde(flatten)]
    pub counts: Counts,
}

#[derive(Deserialize, JsonSchema)]
pub struct PreviewInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    /// Scene id of the scatter; all (up to 4) when left out.
    pub entity: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
pub struct PreviewOutput {
    pub scatters: Vec<Preview>,
    /// More scatters than were reported.
    pub more: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct Preview {
    pub entity: u64,
    pub candidates: u64,
    pub copies: u64,
    pub per_item: Vec<u64>,
    /// No surface, height, slope, mask.
    pub dropped: [u64; 4],
    /// Cells along x and z.
    pub cells: [u32; 2],
    pub cell_m: f64,
    pub colliders: usize,
    pub colliders_capped: bool,
    /// Cells per block side, blocks along x and z.
    pub blocks: [u32; 3],
    /// Copies per block, row after row along +Z.
    pub counts: Vec<u64>,
    pub hash: String,
}

fn preview(entity: u64, i: ScatterInfo) -> Preview {
    Preview {
        entity,
        candidates: i.candidates,
        copies: i.copies,
        per_item: i.per_item,
        dropped: [
            i.dropped.no_surface,
            i.dropped.height,
            i.dropped.slope,
            i.dropped.mask,
        ],
        cells: i.cells,
        cell_m: (i.cell_m * 1000.0).round() / 1000.0,
        colliders: i.colliders,
        colliders_capped: i.colliders_capped,
        blocks: i.blocks,
        counts: i.counts,
        hash: i.hash,
    }
}

fn scatter_preview(agent: &mut Agent, input: PreviewInput) -> Result<PreviewOutput, Errors> {
    with_world(agent, &input.target, |_, sim, shown| {
        let world = &mut sim.world;
        let mut ids: Vec<u64> = {
            let mut q = world.query_filtered::<&SceneId, bevy_ecs::query::With<Scatter>>();
            q.iter(world).map(|s| s.0).collect()
        };
        ids.sort_unstable();
        if let Some(id) = input.entity {
            if !ids.contains(&id) {
                return Err(Diagnostic::error(
                    codes::NO_ENTITY,
                    format!("{shown} has no entity {id} with a Scatter"),
                )
                .entity(id)
                .fix("`observe_tree` lists the entities; add a `Scatter` with `entity_add`")
                .into());
            }
            ids = vec![id];
        }
        let errors = engine_scatter::refresh(world);
        if let Some(d) = errors
            .into_iter()
            .find(|d| d.entity.is_some_and(|e| ids.contains(&e)))
        {
            return Err(d.into());
        }
        let more = ids.len() > MAX_SCATTERS;
        let scatters = ids
            .iter()
            .take(MAX_SCATTERS)
            .filter_map(|id| engine_scatter::info(world, *id).map(|i| preview(*id, i)))
            .collect();
        Ok(PreviewOutput { scatters, more })
    })
}
