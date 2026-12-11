//! Time (decision 0357): what speed a world was asked for and reached, and its game time.

use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, op};
use engine_core::Errors;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "time_info",
        "Tick, game time, pause, speed asked, its limit and the speed a real-time loop reached.",
        false,
        info,
    )]
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TimeInfoInput {
    #[serde(flatten)]
    pub target: WorldTarget,
}

// Field notes live in the skill `sproutyard-write-script` (time page), not in the schema:
// every listed byte is read on each request (decision 0657).
#[derive(Serialize, JsonSchema)]
pub struct TimeInfoOutput {
    pub tick: u64,
    pub game_tick: u64,
    pub game_seconds: f64,
    pub paused: bool,
    pub asked: f64,
    pub max_scale: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reached: Option<f64>,
}

fn info(agent: &mut Agent, input: TimeInfoInput) -> Result<TimeInfoOutput, Errors> {
    with_world(agent, &input.target, |_, sim, _| {
        let t = engine_core::time::info(&sim.world);
        Ok(TimeInfoOutput {
            tick: t.tick,
            game_tick: t.game_tick,
            game_seconds: t.game_seconds,
            paused: t.paused,
            asked: t.asked,
            max_scale: t.max_scale,
            reached: t.reached,
        })
    })
}
