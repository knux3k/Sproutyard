//! `observe_physics` (package PHY-6, decision 0478): what the physics world holds and what it
//! costs, as numbers: bodies awake and asleep, islands, contacts, joints, the time of the
//! physics stage, the numbers it steps with and the ten costliest bodies.
//!
//! Ownership: the answer owns its few rows; the world is only read. For a `scene` target the
//! scratch simulation is made here, profiled for the run and dropped at the end.

use crate::observe::WorldTarget;
use crate::{Agent, Op, codes, op};
use engine_core::profile::ProfileSettings;
use engine_core::{Diagnostic, Errors, Sim};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "observe_physics",
        "What physics holds and costs (decision 0478): bodies awake/asleep, islands, contacts, joints, \
         physics-stage ms, the tuning in force, the costliest bodies. A `scene` runs `ticks` first.",
        false,
        observe_physics,
    )]
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PhysicsInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    /// Costliest bodies listed (10; max 20).
    pub top: Option<usize>,
}

// Field notes live in the skill `sproutyard-find-slowdown` (decision 0657).
#[derive(Serialize, JsonSchema)]
pub struct PhysicsOutput {
    pub tick: u64,
    pub dims: u8,
    pub dynamic: u32,
    pub awake: u32,
    pub kinematic: u32,
    pub fixed: u32,
    pub islands: u32,
    pub awake_islands: u32,
    pub pairs: u32,
    pub points: u32,
    pub joints: u32,
    pub tuning: Tuning,
    /// Average ms per tick of the physics stage; absent when nothing was profiled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_ms: Option<f64>,
    pub top: Vec<Load>,
}

#[derive(Serialize, JsonSchema)]
pub struct Tuning {
    pub substeps: u32,
    pub pgs: u32,
    pub sleep_speed: f32,
    pub sleep_time: f32,
}

#[derive(Serialize, JsonSchema)]
pub struct Load {
    pub id: u64,
    /// True when `id` is a game body's key, not a scene id.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub game: bool,
    pub awake: bool,
    pub pairs: u32,
    pub points: u32,
    #[serde(skip_serializing_if = "is_zero")]
    pub joints: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

const TOP_DEFAULT: usize = 10;
const TOP_MAX: usize = 20;
/// Index of the `physics` stage in `engine_core::profile::STAGE_NAMES`.
const PHYSICS_STAGE: usize = 3;

fn observe_physics(agent: &mut Agent, input: PhysicsInput) -> Result<PhysicsOutput, Errors> {
    let top = input.top.unwrap_or(TOP_DEFAULT).min(TOP_MAX);
    match (&input.target.session, &input.target.scene) {
        (Some(id), None) => {
            let s = crate::session::get_mut(agent, id)?;
            read(&s.sim, top)
        }
        (None, Some(scene)) => {
            let mut sim = crate::project::load_sim(agent, scene, input.target.seed)?;
            crate::engine::feed(agent, &mut sim, input.target.input.as_deref(), &[])?;
            sim.profile_start(ProfileSettings::default());
            sim.run(input.target.ticks);
            read(&sim, top)
        }
        _ => Err(Diagnostic::error(
            codes::TARGET,
            "observe_physics needs exactly one of `session` and `scene`",
        )
        .fix("pass `session`, or `scene` with `ticks`")
        .into()),
    }
}

fn read(sim: &Sim, top: usize) -> Result<PhysicsOutput, Errors> {
    let Some((stats, applied)) = engine_physics::observe(&sim.world, top) else {
        return Err(
            Diagnostic::error(codes::NOT_FOUND, "the scene has no physics world")
                .fix("add the `PhysicsSettings` resource, or ask a scene that has it")
                .into(),
        );
    };
    let step_ms = sim.profile().map(|p| {
        let r = p.report(None, None, 0, 0);
        (r.stages_ms[PHYSICS_STAGE] * 1000.0).round() / 1000.0
    });
    Ok(PhysicsOutput {
        tick: sim.world.resource::<engine_core::builtin::SimClock>().tick,
        dims: if stats.two_d { 2 } else { 3 },
        dynamic: stats.dynamic,
        awake: stats.awake,
        kinematic: stats.kinematic,
        fixed: stats.fixed,
        islands: stats.islands,
        awake_islands: stats.awake_islands,
        pairs: stats.pairs,
        points: stats.points,
        joints: stats.joints,
        tuning: Tuning {
            substeps: applied.substeps,
            pgs: applied.pgs_iterations,
            sleep_speed: applied.sleep_speed,
            sleep_time: applied.sleep_time,
        },
        step_ms,
        top: stats
            .top
            .into_iter()
            .map(|b| Load {
                id: b.id,
                game: b.game,
                awake: b.awake,
                pairs: b.pairs,
                points: b.points,
                joints: b.joints,
            })
            .collect(),
    })
}
