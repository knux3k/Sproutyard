//! Player bindings for agents (decision 0510): see a scene's effective bindings and prompt
//! labels, rebind or reset an action in a bindings file with the same conflict rules a
//! window's capture uses, and the headless run with `bindings` (device events pass through
//! the host's capture, as in a window).

use crate::{Agent, Op, op};
use engine_core::{Diagnostic, Errors, Sim};
use engine_input::bindings::{self, DeviceKind};
use engine_input::host::{HostBindings, Report};
use engine_input::{ActionMap, Binding, InputEvent, rebind_result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "input_bindings",
            "A scene's action bindings with a player's bindings file laid over them, and the \
             `{bind:<action>}` prompt label of each action.",
            false,
            show,
        ),
        op(
            "input_rebind",
            "Bind an input to slot `slot` of an action in a player's bindings file, with the \
             conflict rules of a rebind (refused, or `swap`).",
            true,
            rebind,
        ),
        op(
            "input_bindings_reset",
            "Put an action (`*`: every action) back to the shipped bindings in a player's \
             bindings file.",
            true,
            reset,
        ),
    ]
}

/// Most actions listed by `input_bindings` (output stays within the default budget).
const MAX_ACTIONS: usize = 24;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShowInput {
    /// Scene whose `InputConfig` names the action map.
    pub scene: String,
    /// A player's bindings file, relative to the project root (missing file: no changes).
    pub bindings: Option<String>,
    /// Labels for `keyboard` (default) or `pad`.
    #[serde(default)]
    pub device: Option<String>,
    /// Only these actions (default: all, at most 24).
    #[serde(default)]
    pub actions: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct ActionOut {
    pub action: String,
    /// The prompt `{bind:<action>}` draws for the device.
    pub label: String,
    /// Each binding as text: `key:KeyS`, `key:ControlLeft+key:KeyS`, `hold 10 key:KeyE`.
    pub bindings: Vec<String>,
    /// From the player's file rather than the shipped map.
    pub changed: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct ShowOutput {
    pub actions: Vec<ActionOut>,
    /// Actions not listed (over the limit).
    pub more: usize,
    /// Names in the player's file that the action map does not have.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unknown_in_file: Vec<String>,
}

fn binding_text(b: &Binding) -> String {
    let mut s = String::new();
    if b.hold_ticks > 0 {
        s.push_str(&format!("hold {} ", b.hold_ticks));
    }
    if b.double_tap_ticks > 0 {
        s.push_str(&format!("double-tap {} ", b.double_tap_ticks));
    }
    for m in &b.modifiers {
        s.push_str(m);
        s.push('+');
    }
    s.push_str(&b.input);
    if b.scale != 1.0 {
        s.push_str(&format!(" x{}", b.scale));
    }
    s
}

/// The scene's shipped action map (the scene is loaded once, nothing simulated).
fn shipped_map(agent: &Agent, scene: &str) -> Result<ActionMap, Errors> {
    let sim = agent.load_sim(scene, 0)?;
    // Copied out of the throwaway simulation that owns it.
    sim.world.get_resource::<ActionMap>().cloned().ok_or_else(|| {
        Diagnostic::error(
            engine_input::codes::MAP,
            format!("scene {scene} has no action map"),
        )
        .file(scene)
        .fix("add an InputConfig resource naming an *.actions.json file")
        .into()
    })
}

fn show(agent: &mut Agent, input: ShowInput) -> Result<ShowOutput, Errors> {
    let mut map = shipped_map(agent, &input.scene)?;
    let file = match &input.bindings {
        Some(b) => bindings::read(&agent.resolve(b)?, b)?,
        None => bindings::BindingsFile::default(),
    };
    let unknown_in_file = bindings::apply(&mut map, &file);
    let kind = match input.device.as_deref() {
        None | Some("keyboard") => DeviceKind::KeyboardMouse,
        Some("pad") => DeviceKind::Pad,
        Some(other) => {
            return Err(Diagnostic::error(
                crate::codes::BAD_INPUT,
                format!("device must be keyboard or pad, not {other}"),
            )
            .into());
        }
    };
    let labels = bindings::labels(&map, kind);
    let wanted = |name: &String| input.actions.is_empty() || input.actions.contains(name);
    let all: Vec<ActionOut> = map
        .actions
        .iter()
        .filter(|(name, _)| wanted(name))
        .map(|(name, def)| ActionOut {
            action: name.clone(),
            label: labels.get(name).cloned().unwrap_or_default(),
            bindings: def.bindings.iter().map(binding_text).collect(),
            changed: file.actions.contains_key(name),
        })
        .collect();
    let more = all.len().saturating_sub(MAX_ACTIONS);
    Ok(ShowOutput {
        actions: all.into_iter().take(MAX_ACTIONS).collect(),
        more,
        unknown_in_file,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RebindInput {
    pub scene: String,
    /// The player's bindings file to change, relative to the project root.
    pub bindings: String,
    pub action: String,
    /// Index of the binding to replace; past the end adds one.
    #[serde(default)]
    pub slot: u32,
    /// The input, as in an action map (`key:KeyK`, `pad:South`, `axis:LeftStickX`).
    pub input: String,
    /// Inputs held with it (`key:ControlLeft`).
    #[serde(default)]
    pub modifiers: Vec<String>,
    /// -1 for the negative direction of an axis.
    #[serde(default = "one")]
    pub scale: f32,
    /// On a conflict, give the other action this slot's old binding instead of refusing.
    #[serde(default)]
    pub swap: bool,
}

fn one() -> f32 {
    1.0
}

/// The outcome of a rebind or reset (the answer value the game would read).
#[derive(Serialize, JsonSchema, Debug)]
pub struct RebindOutput {
    pub action: String,
    /// The `input.rebind` answer: 1 bound, 2 swapped, 3 reset, -1 conflict, -2 cancelled,
    /// -3 unknown action, -4 not saved.
    pub answer: f32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub input: String,
    /// The other action of a swap or conflict.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other: Option<String>,
}

impl From<&Report> for RebindOutput {
    fn from(r: &Report) -> Self {
        Self {
            action: r.action.clone(),
            answer: r.answer,
            input: r.input.clone(),
            other: r.other.clone(),
        }
    }
}

/// A host over the scene's map and the player's file, in a loaded (not simulated) scene.
fn host_for(agent: &Agent, scene: &str, file: &str) -> Result<(Sim, HostBindings), Errors> {
    let mut sim = agent.load_sim(scene, 0)?;
    if sim.world.get_resource::<ActionMap>().is_none() {
        shipped_map(agent, scene)?;
    }
    let mut host = HostBindings::new(Some(agent.resolve(file)?));
    host.attach(&mut sim.world);
    if let Some(p) = host.problems.first() {
        return Err(Diagnostic::error(engine_input::codes::BINDINGS, p.clone())
            .file(file)
            .fix("fix or delete the bindings file")
            .into());
    }
    Ok((sim, host))
}

/// Turns a refused answer into its stable error; other answers pass.
fn checked(report: Option<&Report>, input: &str, file: &str) -> Result<RebindOutput, Errors> {
    let Some(r) = report else {
        return Err(Diagnostic::error(crate::codes::BAD_INPUT, "nothing was rebound").into());
    };
    let refused = if r.answer == rebind_result::CONFLICT {
        Some(bindings::Refused::Conflict {
            with: r.other.clone().unwrap_or_default(),
            slot: 0,
        })
    } else if r.answer == rebind_result::UNKNOWN_ACTION {
        Some(bindings::Refused::UnknownAction)
    } else {
        None
    };
    if let Some(refused) = refused {
        let mut e = refused.to_errors(&r.action, input);
        if let bindings::Refused::Conflict { with, .. } = &refused {
            e.0[0].message = format!("`{input}` is already bound to `{with}` in the same action set");
        }
        return Err(e);
    }
    if r.answer == rebind_result::NOT_SAVED {
        return Err(
            Diagnostic::error(engine_input::codes::BINDINGS, format!("cannot write {file}"))
                .file(file)
                .into(),
        );
    }
    Ok(RebindOutput::from(r))
}

fn rebind(agent: &mut Agent, input: RebindInput) -> Result<RebindOutput, Errors> {
    engine_input::check_input(&input.action, &input.input)?;
    for m in &input.modifiers {
        engine_input::check_input(&input.action, m)?;
    }
    let (mut sim, mut host) = host_for(agent, &input.scene, &input.bindings)?;
    let mut b = Binding::new(&input.input);
    b.modifiers = input.modifiers;
    b.scale = input.scale;
    host.bind(
        &mut sim.world,
        0,
        &input.action,
        input.slot as usize,
        input.swap,
        b,
    );
    checked(host.last.as_ref(), &input.input, &input.bindings)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResetInput {
    pub scene: String,
    pub bindings: String,
    /// The action, or `*` for all.
    pub action: String,
}

fn reset(agent: &mut Agent, input: ResetInput) -> Result<RebindOutput, Errors> {
    let (mut sim, mut host) = host_for(agent, &input.scene, &input.bindings)?;
    host.reset(&mut sim.world, 0, &input.action);
    checked(host.last.as_ref(), "", &input.bindings)
}

/// `scene_run` with a bindings file, a settings file or a save folder: each tick the hosts look at the game's
/// rebind and settings requests, then the tick's device events pass through the rebind
/// capture, then the tick runs, then the save host acts (decision 0370). Action events are queued at once, as without hosts. Without a
/// bindings file rebinds last for this run only. Returns the bindings host for its report.
pub(crate) fn run_with_bindings(
    agent: &Agent,
    sim: &mut Sim,
    input: &crate::project::RunInput,
    file: Option<&Path>,
    mut settings: Option<&mut engine_settings::HostSettings>,
    mut saves: Option<&mut crate::save_host::Saves>,
    mut asks: Option<&mut crate::ask_host::Asks>,
) -> Result<HostBindings, Errors> {
    let mut all = Vec::new();
    if let Some(f) = &input.input {
        all.extend(engine_input::load_events(&agent.resolve(f)?, f)?);
    }
    all.extend_from_slice(&input.events);
    engine_input::check_events(&all)?;
    let (devices, direct): (Vec<InputEvent>, Vec<InputEvent>) =
        all.into_iter().partition(|e| e.input.is_some());
    engine_input::feed(&mut sim.world, &direct)?;
    // Device events by tick, in file order within a tick.
    let mut by_tick: BTreeMap<u64, Vec<InputEvent>> = BTreeMap::new();
    for e in devices {
        by_tick.entry(e.tick).or_default().push(e);
    }
    let mut host = HostBindings::new(file.map(Path::to_path_buf));
    host.attach(&mut sim.world);
    if let Some(s) = settings.as_deref() {
        s.attach(&mut sim.world);
    }
    for _ in 0..input.ticks {
        let tick = sim.tick();
        let mut queued = host.poll(&mut sim.world, tick);
        if let Some(s) = settings.as_deref_mut() {
            queued.extend(s.poll(&mut sim.world, tick));
        }
        for e in by_tick.remove(&tick).unwrap_or_default() {
            if let Some(name) = &e.input {
                queued.extend(host.device(&mut sim.world, tick, name, e.value));
            }
        }
        if !queued.is_empty() {
            engine_input::feed(&mut sim.world, &queued)?;
        }
        sim.step();
        if let Some(s) = saves.as_deref_mut() {
            s.after_step(sim)?;
        }
        if let Some(a) = asks.as_deref_mut() {
            a.after_step(sim)?;
        }
    }
    Ok(host)
}

#[cfg(test)]
mod tests {
    /// The picture characters of `{bind:..}` labels (engine-input) and the sets that draw them
    /// (engine-assets) keep the same list in the same order (decision 0757).
    #[test]
    fn prompt_names_match_the_assets_list() {
        assert_eq!(
            engine_input::bindings::PAD_PROMPT_NAMES,
            engine_assets::prompts::PAD_PROMPTS
        );
    }
}
