//! Hands operations (decisions 0517, 0518): what each hand points at and holds, grab and
//! let go from outside (`hand_grab`, entity 0 lets go), and `input_script`, which turns hand steps ("aim here, close the
//! grip") into the recorded input a mouse, a pad or a tracked hand would give.

use crate::observe::{WorldTarget, with_world};
use crate::session::get_mut;
use crate::{Agent, Op, codes, op, write_atomic};
use engine_core::scene::SceneId;
use engine_core::{Diagnostic, Errors};
use engine_hands::gesture_steps::{self, Device, GestureStep};
use engine_hands::steps::{self, Step};
use engine_hands::{
    GestureTemplates, Hand, HandCommand, HandGestureState, HandGestures, HandSource, HandState, HandTarget,
};
use engine_input::{EventsFile, InputEvent};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "hand_state",
            "Each Hand: source, grip, what it holds and points at.",
            false,
            state,
        ),
        op(
            "hand_grab",
            "Session: hand takes Grabbable `entity` next step and holds it; `entity` 0 lets go (throws).",
            true,
            grab,
        ),
        op(
            "input_script",
            "Hand steps (aim, grip, trigger, depth, or a named gesture) to an input events file.",
            true,
            input_script,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
pub struct StateInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub hand: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
pub struct TargetRow {
    pub entity: u64,
    pub kind: String,
    pub distance: f32,
    pub grabbable: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct GestureRow {
    pub tick: u64,
    pub name: String,
    pub stage: String,
}

#[derive(Serialize, JsonSchema)]
pub struct HandRow {
    pub id: u64,
    pub source: String,
    pub grip: f32,
    pub holding: u64,
    pub straining: bool,
    pub target: Option<TargetRow>,
    /// With `HandGestures`: the grip band and the latest gestures (at most 4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub band: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gestures: Vec<GestureRow>,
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
        let mut q = world.query::<(
            &SceneId,
            &Hand,
            Option<&HandState>,
            Option<&HandTarget>,
            Option<&HandGestureState>,
        )>();
        let mut rows: Vec<HandRow> = q
            .iter(world)
            .filter(|(id, ..)| input.hand.is_none_or(|h| h == id.0))
            .map(|(id, hand, st, t, g)| {
                let st = st.cloned().unwrap_or_default();
                let gestures = g.map_or(Vec::new(), |g| {
                    let skip = g.recent.len().saturating_sub(4);
                    g.recent
                        .iter()
                        .skip(skip)
                        .map(|r| GestureRow {
                            tick: r.tick,
                            name: r.name.clone(),
                            stage: r.stage.name().into(),
                        })
                        .collect()
                });
                HandRow {
                    id: id.0,
                    source: source_name(&hand.source).into(),
                    grip: st.grip,
                    holding: st.holding,
                    straining: st.straining,
                    target: t.filter(|t| t.entity != 0).map(|t| TargetRow {
                        entity: t.entity,
                        kind: t.kind.name().into(),
                        distance: t.distance,
                        grabbable: t.grabbable,
                    }),
                    band: g.map(|g| g.band.name().into()),
                    gestures,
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
        let limit = 8;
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

#[derive(Serialize, JsonSchema)]
pub struct CommandOutput {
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
    let cmd = HandCommand {
        grab: input.entity,
        release: input.entity == 0,
    };
    command(agent, &input.session, input.hand, cmd)
}

#[derive(Deserialize, JsonSchema, Clone)]
#[serde(deny_unknown_fields)]
pub struct ScriptStep {
    pub tick: u64,
    pub hand: u64,
    /// World point to aim at.
    pub aim: Option<[f32; 3]>,
    #[serde(default)]
    pub over: u64,
    pub grip: Option<f32>,
    pub trigger: Option<f32>,
    pub depth: Option<f32>,
    pub roll: Option<f32>,
    pub push: Option<f32>,
    pub cup: Option<f32>,
    pub air: Option<f32>,
    pub both: Option<f32>,
    /// Gesture made at `aim` (takes 120 ticks).
    pub gesture: Option<String>,
    pub toward: Option<[f32; 3]>,
    pub normal: Option<[f32; 3]>,
    pub size: Option<f32>,
}

#[derive(Deserialize, JsonSchema)]
pub struct ScriptInput {
    pub scene: String,
    /// Events file to write.
    pub path: String,
    pub steps: Vec<ScriptStep>,
}

#[derive(Serialize, JsonSchema)]
pub struct ScriptOutput {
    pub path: String,
    pub events: usize,
    pub last_tick: u64,
}

fn bad(msg: String) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, msg).into()
}

fn input_script(agent: &mut Agent, input: ScriptInput) -> Result<ScriptOutput, Errors> {
    let target = WorldTarget {
        session: None,
        scene: Some(input.scene.clone()),
        seed: 0,
        ticks: 0,
        input: None,
    };
    let mut events: Vec<InputEvent> = with_world(agent, &target, |_, sim, _| {
        let world = &mut sim.world;
        let by_hand = hand_steps(world, &input.steps)?;
        let mut out = Vec::new();
        for (id, steps) in &by_hand {
            let (hand, cursor, config) = hand_of(world, *id)?;
            let moved = match &hand.source {
                HandSource::Pointer { camera, .. } => {
                    steps::cursors(world, *camera, steps).map(|c| steps::pointer_cursor_events(&c))
                }
                HandSource::Pad { camera, .. } => steps::cursors(world, *camera, steps)
                    .and_then(|c| steps::pad_cursor_events(world, &hand, cursor, &c)),
                #[cfg(feature = "xr")]
                HandSource::Tracked { follow, .. } => {
                    engine_xr::steps::tracked_pose_events(world, follow.0, &steps::poses(steps))
                }
                #[cfg(not(feature = "xr"))]
                HandSource::Tracked { .. } => Err("tracked hands need the `xr` feature".to_string()),
            }
            .map_err(|m| bad(format!("hand {id}: {m}")))?;
            out.extend(moved);
            out.extend(steps::button_events(&hand, steps));
            out.extend(
                steps::gesture_action_events(config.as_ref(), steps)
                    .map_err(|m| bad(format!("hand {id}: {m}")))?,
            );
        }
        Ok(out)
    })?;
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

/// A hand's component, its cursor and its gesture settings.
type HandParts = (Hand, (f32, f32), Option<HandGestures>);

fn hand_of(world: &mut bevy_ecs::world::World, id: u64) -> Result<HandParts, Errors> {
    let mut q = world.query::<(&SceneId, &Hand, Option<&HandState>, Option<&HandGestures>)>();
    q.iter(world)
        .find(|(s, ..)| s.0 == id)
        .map(|(_, h, st, g)| {
            (
                h.clone(),
                st.map_or((0.5, 0.5), |s| (s.cursor_x, s.cursor_y)),
                g.cloned(),
            )
        })
        .ok_or_else(|| {
            Diagnostic::error(codes::NO_ENTITY, format!("entity {id} has no Hand"))
                .entity(id)
                .into()
        })
}

/// The steps of each hand, with every gesture step expanded into the steps that make it on
/// the hand's device (and on its pair hand, for a tracked two-hand gesture).
fn hand_steps(
    world: &mut bevy_ecs::world::World,
    input: &[ScriptStep],
) -> Result<BTreeMap<u64, Vec<Step>>, Errors> {
    let templates = world.get_resource::<GestureTemplates>().cloned();
    let mut by_hand: BTreeMap<u64, Vec<Step>> = BTreeMap::new();
    for s in input {
        let Some(name) = &s.gesture else {
            by_hand.entry(s.hand).or_default().push(Step {
                tick: s.tick,
                aim: s.aim,
                over: s.over,
                grip: s.grip,
                trigger: s.trigger,
                depth: s.depth,
                roll: s.roll,
                cursor: None,
                push: s.push,
                cup: s.cup,
                air: s.air,
                both: s.both,
            });
            continue;
        };
        let at = s.aim.ok_or_else(|| {
            bad(format!(
                "tick {}: gesture `{name}` needs `aim`, where it is made",
                s.tick
            ))
        })?;
        let (hand, _, config) = hand_of(world, s.hand)?;
        let device = match &hand.source {
            HandSource::Tracked { .. } => {
                let (right, up, back) = engine_hands::viewer_axes(world, &hand);
                Device::Tracked { right, up, back }
            }
            HandSource::Pointer { camera, .. } | HandSource::Pad { camera, .. } => {
                let on = |p: [f32; 3]| {
                    steps::on_screen(world, *camera, p).map_err(|m| bad(format!("hand {}: {m}", s.hand)))
                };
                let c = on(at)?;
                let toward = match s.toward {
                    Some(d) => {
                        let e = on([at[0] + d[0], at[1] + d[1], at[2] + d[2]])?;
                        let (dx, dy) = (e.0 - c.0, e.1 - c.1);
                        let l = (dx * dx + dy * dy).sqrt();
                        if l > 1e-6 { (dx / l, dy / l) } else { (0.0, 0.0) }
                    }
                    None => (0.0, 0.0),
                };
                Device::Screen { at: c, toward }
            }
        };
        let g = GestureStep {
            tick: s.tick,
            gesture: name.clone(),
            at,
            toward: s.toward,
            normal: s.normal,
            size: s.size,
        };
        let e = gesture_steps::expand(&g, &device, templates.as_ref())
            .map_err(|m| bad(format!("tick {}: {m}", s.tick)))?;
        if !e.second.is_empty() {
            let pair = config.as_ref().map_or(0, |c| c.pair);
            if pair == 0 {
                return Err(bad(format!(
                    "tick {}: `{name}` needs two hands: give hand {} a HandGestures with `pair`",
                    s.tick, s.hand
                )));
            }
            by_hand.entry(pair).or_default().extend(e.second);
        }
        by_hand.entry(s.hand).or_default().extend(e.first);
    }
    Ok(by_hand)
}
