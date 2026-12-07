//! Hands operations (decisions 0517, 0518): what each hand points at and holds, grab and
//! release from outside, and `input_script`, which turns hand steps ("aim here, close the
//! grip") into the recorded input a mouse, a pad or a tracked hand would give.

use crate::observe::{WorldTarget, with_world};
use crate::session::get_mut;
use crate::{Agent, Op, codes, op, write_atomic};
use engine_core::builtin::SceneRef;
use engine_core::scene::SceneId;
use engine_core::{Diagnostic, Errors};
use engine_hands::steps::{self, Step};
use engine_hands::{Hand, HandCommand, HandSource, HandState, HandTarget, HeldSecond};
use engine_input::{EventsFile, InputEvent};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "hand_state",
            "Every Hand (or one): source, position, grip, what it holds and what it points at \
             (entity, kind, distance, grabbable).",
            false,
            state,
        ),
        op(
            "hand_grab",
            "In a session, hand `hand` takes `entity` (Grabbable; reach does not apply) at the next \
             step and holds it until hand_release.",
            true,
            grab,
        ),
        op(
            "hand_release",
            "In a session, hand `hand` lets go at the next step, throwing with its motion.",
            true,
            release,
        ),
        op(
            "input_script",
            "Write an input events file from steps: hand steps (aim at a world point, grip, trigger, \
             depth) become pointer, pad or tracked-pose input; plain action or input steps pass through.",
            true,
            input_script,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
pub struct StateInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    /// One hand's id; all hands when left out.
    pub hand: Option<u64>,
    /// Most hands to list. Default 8.
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct TargetRow {
    pub entity: u64,
    pub kind: String,
    pub distance: f32,
    pub point: [f32; 3],
    pub grabbable: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct HandRow {
    pub id: u64,
    /// `pointer`, `pad` or `tracked`.
    pub source: String,
    pub position: [f32; 3],
    pub grip: f32,
    pub trigger: f32,
    /// The entity held, 0 for none.
    pub holding: u64,
    /// Held together with another hand.
    pub two_handed: bool,
    pub straining: bool,
    pub target: Option<TargetRow>,
}

#[derive(Serialize, JsonSchema)]
pub struct StateOutput {
    pub tick: u64,
    pub hands: Vec<HandRow>,
    pub more: usize,
}

fn source_name(s: &HandSource) -> &'static str {
    match s {
        HandSource::Pointer { .. } => "pointer",
        HandSource::Pad { .. } => "pad",
        HandSource::Tracked { .. } => "tracked",
    }
}

fn state(agent: &mut Agent, input: StateInput) -> Result<StateOutput, Errors> {
    with_world(agent, &input.target, |_, sim, _| {
        let tick = sim.tick();
        let world = &mut sim.world;
        let mut held_twice = std::collections::BTreeSet::new();
        let mut q2 = world.query::<(&SceneId, &HeldSecond)>();
        for (id, h) in q2.iter(world) {
            held_twice.insert(id.0);
            held_twice.insert(h.hand.0);
        }
        let mut q = world.query::<(&SceneId, &Hand, Option<&HandState>, Option<&HandTarget>)>();
        let mut rows: Vec<HandRow> = q
            .iter(world)
            .filter(|(id, ..)| input.hand.is_none_or(|h| h == id.0))
            .map(|(id, hand, st, t)| {
                let st = st.cloned().unwrap_or_default();
                let p = st.position;
                HandRow {
                    id: id.0,
                    source: source_name(&hand.source).into(),
                    position: [p.x, p.y, p.z],
                    grip: st.grip,
                    trigger: st.trigger,
                    holding: st.holding.0,
                    two_handed: st.holding.0 != 0 && held_twice.contains(&st.holding.0),
                    straining: st.straining,
                    target: t.filter(|t| t.entity.0 != 0).map(|t| TargetRow {
                        entity: t.entity.0,
                        kind: t.kind.name().into(),
                        distance: t.distance,
                        point: [t.point.x, t.point.y, t.point.z],
                        grabbable: t.grabbable,
                    }),
                }
            })
            .collect();
        if let Some(h) = input.hand
            && rows.is_empty()
        {
            return Err(
                Diagnostic::error(codes::NO_ENTITY, format!("entity {h} has no Hand"))
                    .entity(h)
                    .fix("add a Hand component (source Pointer, Pad or Tracked)")
                    .into(),
            );
        }
        rows.sort_by_key(|r| r.id);
        let limit = input.limit.unwrap_or(8);
        let more = rows.len().saturating_sub(limit);
        rows.truncate(limit);
        Ok(StateOutput {
            tick,
            hands: rows,
            more,
        })
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct GrabInput {
    pub session: String,
    pub hand: u64,
    pub entity: u64,
}

#[derive(Deserialize, JsonSchema)]
pub struct ReleaseInput {
    pub session: String,
    pub hand: u64,
}

#[derive(Serialize, JsonSchema)]
pub struct CommandOutput {
    /// The step that acts on it.
    pub at_tick: u64,
}

fn command(agent: &mut Agent, session: &str, hand: u64, cmd: HandCommand) -> Result<CommandOutput, Errors> {
    let s = get_mut(agent, session)?;
    let world = &mut s.sim.world;
    let mut q = world.query::<(bevy_ecs::entity::Entity, &SceneId, &Hand)>();
    let Some(e) = q.iter(world).find(|(_, id, _)| id.0 == hand).map(|(e, ..)| e) else {
        return Err(
            Diagnostic::error(codes::NO_ENTITY, format!("entity {hand} has no Hand"))
                .entity(hand)
                .into(),
        );
    };
    world.entity_mut(e).insert(cmd);
    Ok(CommandOutput {
        at_tick: s.sim.tick(),
    })
}

fn grab(agent: &mut Agent, input: GrabInput) -> Result<CommandOutput, Errors> {
    command(
        agent,
        &input.session,
        input.hand,
        HandCommand {
            grab: SceneRef(input.entity),
            release: false,
        },
    )
}

fn release(agent: &mut Agent, input: ReleaseInput) -> Result<CommandOutput, Errors> {
    command(
        agent,
        &input.session,
        input.hand,
        HandCommand {
            grab: SceneRef(0),
            release: true,
        },
    )
}

/// One step: a hand step (with `hand`) or a plain input event (with `action` or `input`).
#[derive(Deserialize, JsonSchema, Clone)]
#[serde(deny_unknown_fields)]
pub struct ScriptStep {
    pub tick: u64,
    /// The hand this step moves.
    pub hand: Option<u64>,
    /// A world point: the cursor goes over it (pointer, pad) or the hand goes there (tracked).
    pub aim: Option<[f32; 3]>,
    /// Ticks to glide from the previous aim to this one.
    #[serde(default)]
    pub over: u64,
    pub grip: Option<f32>,
    pub trigger: Option<f32>,
    pub depth: Option<f32>,
    /// A plain step: set this action directly ...
    pub action: Option<String>,
    /// ... or press this device input (`key:Space`).
    pub input: Option<String>,
    pub value: Option<f32>,
}

#[derive(Deserialize, JsonSchema)]
pub struct ScriptInput {
    /// The scene the steps are for (cameras, rigs and hands are read from it at `ticks`).
    #[serde(flatten)]
    pub target: WorldTarget,
    /// Where to write the events file (relative to the project root), e.g. `tests/grab.inputs.json`.
    pub path: String,
    pub steps: Vec<ScriptStep>,
}

#[derive(Serialize, JsonSchema)]
pub struct ScriptOutput {
    pub path: String,
    pub events: usize,
    /// The last tick with an event.
    pub last_tick: u64,
}

fn bad(msg: String) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, msg).into()
}

fn input_script(agent: &mut Agent, input: ScriptInput) -> Result<ScriptOutput, Errors> {
    let mut events: Vec<InputEvent> = Vec::new();
    let mut by_hand: BTreeMap<u64, Vec<Step>> = BTreeMap::new();
    for s in &input.steps {
        match (s.hand, &s.action, &s.input) {
            (Some(h), None, None) => by_hand.entry(h).or_default().push(Step {
                tick: s.tick,
                aim: s.aim,
                over: s.over,
                grip: s.grip,
                trigger: s.trigger,
                depth: s.depth,
            }),
            (None, Some(_), None) | (None, None, Some(_)) => events.push(InputEvent {
                tick: s.tick,
                input: s.input.clone(),
                action: s.action.clone(),
                value: s.value.unwrap_or(1.0),
            }),
            _ => {
                return Err(bad(format!(
                    "step at tick {} needs exactly one of `hand`, `action` or `input`",
                    s.tick
                )));
            }
        }
    }
    let hand_events = with_world(agent, &input.target, |_, sim, _| {
        let world = &mut sim.world;
        let mut out = Vec::new();
        for (id, steps) in &by_hand {
            let mut q = world.query::<(&SceneId, &Hand, Option<&HandState>)>();
            let Some((hand, cursor)) = q
                .iter(world)
                .find(|(s, ..)| s.0 == *id)
                .map(|(_, h, st)| (h.clone(), st.map_or((0.5, 0.5), |s| (s.cursor_x, s.cursor_y))))
            else {
                return Err(
                    Diagnostic::error(codes::NO_ENTITY, format!("entity {id} has no Hand"))
                        .entity(*id)
                        .into(),
                );
            };
            let aims = steps::aims(steps);
            let moved = match &hand.source {
                HandSource::Pointer { camera, .. } => steps::pointer_events(world, camera.0, &aims),
                HandSource::Pad { .. } => steps::pad_events(world, &hand, cursor, &aims),
                #[cfg(feature = "xr")]
                HandSource::Tracked { follow, .. } => {
                    engine_xr::steps::tracked_events(world, follow.0, &aims)
                }
                #[cfg(not(feature = "xr"))]
                HandSource::Tracked { .. } => Err("tracked hands need the `xr` feature".to_string()),
            }
            .map_err(|m| bad(format!("hand {id}: {m}")))?;
            out.extend(moved);
            out.extend(steps::button_events(&hand, steps));
        }
        Ok(out)
    })?;
    events.extend(hand_events);
    // Stable: by tick, then in the order made.
    events.sort_by_key(|e| e.tick);
    let last_tick = events.last().map_or(0, |e| e.tick);
    let file = EventsFile::new(events);
    let path = agent.resolve(&input.path)?;
    write_atomic(&path, &input.path, file.to_text().as_bytes())?;
    Ok(ScriptOutput {
        path: input.path,
        events: file.events.len(),
        last_tick,
    })
}
