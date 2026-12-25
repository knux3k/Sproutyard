//! Structure operations (decisions 0626 and 0627, package PHY-16): `structure_set_stage`
//! (a stage, or single pieces up and away), `structure_break` (named pieces or a blow) and
//! `structure_info` (stages, standing pieces, freed bodies). Each acts on a live session and
//! applies at once, as the next tick would, so its answer shows the result; freed pieces get
//! their bodies in the next step.
//!
//! Ownership: requests are built here and moved into the world's `StructureRequests`; the
//! answer is built from `engine_physics::structure::info`, owned rows.

use crate::bad_input as bad;
use crate::{Agent, Op, codes, op};
use engine_core::scene::SceneId;
use engine_core::spatial::Vec3;
use engine_core::{Diagnostic, Errors, EventLog};
use engine_physics::structure::{self, StructureInfo};
use engine_physics::{Structure, StructureRequest, StructureRequests};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Most structures `structure_info` lists without an `entity` (keeps the answer under 2 KB).
const MAX_LISTED: usize = 16;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "structure_set_stage",
            "Set a Structure's `stage` (its pieces and earlier stages' stand), or put pieces up \
             (`add`) and take them away (`remove`) by name.",
            true,
            set_stage,
        ),
        op(
            "structure_break",
            "Break a Structure's pieces loose into bodies: named `pieces`, or a blow (`at`, \
             `radius` m, `strength` falling to 0 at the radius); support rule frees what rested \
             on them.",
            true,
            break_pieces,
        ),
        op(
            "structure_info",
            "A Structure's stages, standing pieces and freed bodies (`entity`), or a short row per \
             structure.",
            false,
            info,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
pub struct SetStageInput {
    pub session: String,
    pub entity: u64,
    pub stage: Option<u32>,
    #[serde(default)]
    pub add: Vec<String>,
    #[serde(default)]
    pub remove: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct BreakInput {
    pub session: String,
    pub entity: u64,
    #[serde(default)]
    pub pieces: Vec<String>,
    pub at: Option<[f32; 3]>,
    #[serde(default)]
    pub radius: f32,
    #[serde(default)]
    pub strength: f32,
}

#[derive(Deserialize, JsonSchema)]
pub struct InfoInput {
    pub session: String,
    pub entity: Option<u64>,
}

/// One structure in an answer.
#[derive(Serialize, JsonSchema)]
pub struct Row {
    pub entity: u64,
    pub file: String,
    pub stage: u32,
    /// Stage names from the file (with `entity`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<String>,
    pub pieces: usize,
    pub standing: usize,
    /// Names of the standing pieces (with `entity`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub standing_names: Vec<String>,
    pub freed: u32,
    /// Freed bodies still alive, scene ids (with `entity`; at most 64).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bodies: Vec<u64>,
}

#[derive(Serialize, JsonSchema)]
pub struct InfoOutput {
    pub structures: Vec<Row>,
    /// Structures in the session.
    pub total: usize,
}

fn row(i: StructureInfo, full: bool) -> Row {
    let standing = i.standing.len();
    Row {
        entity: i.id,
        file: i.file,
        stage: i.stage,
        stages: if full { i.stages } else { Vec::new() },
        pieces: i.pieces,
        standing,
        standing_names: if full { i.standing } else { Vec::new() },
        freed: i.freed,
        bodies: if full {
            i.bodies.into_iter().take(64).collect()
        } else {
            Vec::new()
        },
    }
}

/// The structure `entity` of a session, or an error naming what is there.
fn find(world: &mut bevy_ecs::world::World, entity: u64) -> Result<(), Errors> {
    let mut q = world.query::<(&SceneId, &Structure)>();
    if q.iter(world).any(|(id, _)| id.0 == entity) {
        return Ok(());
    }
    Err(
        Diagnostic::error(codes::NO_ENTITY, format!("entity {entity} has no Structure"))
            .fix("`structure_info` without `entity` lists the session's structures")
            .into(),
    )
}

fn one(world: &mut bevy_ecs::world::World, entity: u64) -> Result<InfoOutput, Errors> {
    let rows = structure::info(world, Some(entity))
        .map_err(|m| Errors::from(Diagnostic::error(engine_physics::structure_plan::codes::FILE, m)))?;
    let total = world.query::<&Structure>().iter(world).count();
    Ok(InfoOutput {
        structures: rows.into_iter().map(|i| row(i, true)).collect(),
        total,
    })
}

/// Absolute position after the last event of the world's log.
fn log_end(world: &bevy_ecs::world::World) -> u64 {
    world.get_resource::<EventLog>().map_or(0, EventLog::end)
}

/// The `structure_error` events of `entity` since `from` as an error: a request that named a
/// piece the structure lacks did not do what was asked.
fn refused(world: &bevy_ecs::world::World, from: u64, entity: u64) -> Result<(), Errors> {
    let Some(log) = world.get_resource::<EventLog>() else {
        return Ok(());
    };
    let found: Vec<Diagnostic> = log
        .since(from)
        .filter(|e| e.kind == structure::ERROR && e.entity == Some(entity))
        .map(|e| {
            let message = e.detail["message"].as_str().unwrap_or("the request was refused");
            let code = e.detail["code"].as_str().unwrap_or("");
            let code = if code == engine_physics::structure_plan::codes::PIECE {
                engine_physics::structure_plan::codes::PIECE
            } else {
                codes::BAD_INPUT
            };
            Diagnostic::error(code, message)
                .fix("the other names were applied; `structure_info` with `entity` lists the standing pieces")
        })
        .collect();
    if found.is_empty() {
        Ok(())
    } else {
        Err(Errors(found))
    }
}

fn set_stage(agent: &mut Agent, input: SetStageInput) -> Result<InfoOutput, Errors> {
    if input.stage.is_none() && input.add.is_empty() && input.remove.is_empty() {
        return Err(bad("nothing to change", "give `stage`, `add` or `remove`"));
    }
    let session = crate::session::get_mut(agent, &input.session)?;
    let world = &mut session.sim.world;
    find(world, input.entity)?;
    if let Some(stage) = input.stage {
        let mut q = world.query::<(&SceneId, &mut Structure)>();
        for (id, mut s) in q.iter_mut(world) {
            if id.0 == input.entity {
                s.stage = stage;
            }
        }
    }
    if !input.add.is_empty() || !input.remove.is_empty() {
        world
            .get_resource_or_insert_with(StructureRequests::default)
            .list
            .push(StructureRequest {
                structure: input.entity,
                add: input.add,
                remove: input.remove,
                ..Default::default()
            });
    }
    let from = log_end(world);
    structure::apply_requests(world);
    let unknown = refused(world, from, input.entity);
    let out = one(world, input.entity)?;
    session.log(
        "edit",
        format!("structure {} stage {:?}", input.entity, input.stage),
    );
    unknown?;
    Ok(out)
}

fn break_pieces(agent: &mut Agent, input: BreakInput) -> Result<InfoOutput, Errors> {
    let blow = input.at.is_some();
    let finite = input.at.unwrap_or_default().iter().all(|v| v.is_finite())
        && input.radius.is_finite()
        && input.strength.is_finite();
    if !finite || input.radius < 0.0 || input.strength < 0.0 || (blow && input.radius <= 0.0) {
        return Err(bad(
            "the blow's numbers are not usable",
            "give a finite `at`, a `radius` above 0 and a `strength` of 0 or more",
        ));
    }
    if !blow && input.pieces.is_empty() {
        return Err(bad(
            "nothing to break",
            "give `pieces` by name, or a blow with `at` and `radius`",
        ));
    }
    let session = crate::session::get_mut(agent, &input.session)?;
    let world = &mut session.sim.world;
    find(world, input.entity)?;
    let at = input.at.unwrap_or_default();
    world
        .get_resource_or_insert_with(StructureRequests::default)
        .list
        .push(StructureRequest {
            structure: input.entity,
            free: input.pieces,
            at: Vec3::new(at[0], at[1], at[2]),
            radius: if blow { input.radius } else { 0.0 },
            strength: input.strength,
            ..Default::default()
        });
    let from = log_end(world);
    structure::apply_requests(world);
    let unknown = refused(world, from, input.entity);
    let out = one(world, input.entity)?;
    session.log("edit", format!("structure {} break", input.entity));
    unknown?;
    Ok(out)
}

fn info(agent: &mut Agent, input: InfoInput) -> Result<InfoOutput, Errors> {
    let session = crate::session::get_mut(agent, &input.session)?;
    let world = &mut session.sim.world;
    if let Some(e) = input.entity {
        find(world, e)?;
        return one(world, e);
    }
    let rows = structure::info(world, None)
        .map_err(|m| Errors::from(Diagnostic::error(engine_physics::structure_plan::codes::FILE, m)))?;
    let total = rows.len();
    Ok(InfoOutput {
        structures: rows.into_iter().take(MAX_LISTED).map(|i| row(i, false)).collect(),
        total,
    })
}
