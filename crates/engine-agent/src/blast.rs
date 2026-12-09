//! `physics_blast` (decision 0479, package PHY-7): the same blast `engine.blast` asks for, put
//! into a live session so a test or an agent can try one. It joins the `Blasts` list; the
//! next physics step applies it to the bodies in scene id order.

use crate::{Agent, Op, codes, op};
use engine_core::spatial::Vec3;
use engine_core::wind::{Blast, BlastFalloff, Blasts};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "physics_blast",
        "Push dynamic bodies within `radius` m of `at` away from it in the next step: `impulse` N s \
         at the centre, falling to 0 at the edge.",
        true,
        blast,
    )]
}

#[derive(Deserialize, JsonSchema)]
pub struct BlastInput {
    pub session: String,
    pub at: [f32; 3],
    pub radius: f32,
    pub impulse: f32,
    /// `linear` (default), `sharp` or `flat`.
    pub falloff: Option<String>,
    /// Tilts the push upward (0 none).
    #[serde(default)]
    pub lift: f32,
}

#[derive(Serialize, JsonSchema)]
pub struct BlastOutput {
    /// Blasts waiting for the next step, this one included.
    pub waiting: usize,
}

fn blast(agent: &mut Agent, input: BlastInput) -> Result<BlastOutput, Errors> {
    let bad = |m: &str| -> Errors {
        Diagnostic::error(codes::BAD_INPUT, m.to_string())
            .fix("give a finite `at`, a `radius` above 0, a finite `impulse` and `lift`")
            .into()
    };
    let falloff = match input.falloff.as_deref().unwrap_or("linear") {
        "linear" => BlastFalloff::Linear,
        "sharp" => BlastFalloff::Sharp,
        "flat" => BlastFalloff::Flat,
        _ => return Err(bad("`falloff` is linear, sharp or flat")),
    };
    let finite = input
        .at
        .iter()
        .chain([&input.impulse, &input.lift])
        .all(|v| v.is_finite());
    if !finite || !input.radius.is_finite() || input.radius <= 0.0 {
        return Err(bad("the blast's numbers are not usable"));
    }
    let session = crate::session::get_mut(agent, &input.session)?;
    let mut blasts = session.sim.world.get_resource_or_insert_with(Blasts::default);
    blasts.list.push(Blast {
        at: Vec3::new(input.at[0], input.at[1], input.at[2]),
        radius: input.radius,
        impulse: input.impulse,
        falloff,
        lift: input.lift,
    });
    let waiting = blasts.list.len();
    session.log("edit", format!("blast at {:?} radius {}", input.at, input.radius));
    Ok(BlastOutput { waiting })
}
