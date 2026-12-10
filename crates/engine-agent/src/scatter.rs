//! Scatter operation (decision 0431): `scatter_preview` answers how many copies a `Scatter`
//! places and where they thin out, in counts, never positions, so an agent can tune density,
//! limits and the mask in a few calls.
//!
//! A scatter is written with the entity operations (`entity_add` with a `Scatter`); one
//! operation keeps the tool listing small.
//!
//! Ownership: the world is borrowed from the session or from the temporary world
//! `with_world` builds; the answer is owned counts.

use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, codes, op};
use engine_core::scene::SceneId;
use engine_core::{Diagnostic, Errors};
use engine_scatter::{Scatter, ScatterInfo};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Most scatters one preview reports.
const MAX_SCATTERS: usize = 4;

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "scatter_preview",
        "Counts of a Scatter (or the first 4): grid points, copies per item, candidates dropped \
         (no surface, height, slope, mask), colliders, copies per block of cells, and a hash \
         of the placement. Counts only, never positions.",
        false,
        scatter_preview,
    )]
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
