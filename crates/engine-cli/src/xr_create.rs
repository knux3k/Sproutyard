//! `sproutyard xr <scene> --create`: make things from prompts while wearing the headset
//! (decision 0730). A panel of preset prompts floats in front of the play space; each
//! controller has a laser (`UiRay`) whose trigger presses a prompt. A picked prompt goes to the
//! same coding agent bridge as Sproutyard Studio (`engine_studio::agent`: Claude Code by
//! default, with the engine's MCP server), which changes the scene file through operations.
//! The running world follows the file (`engine_core::live_edit::follow`): changes go in place,
//! so the player, bodies in flight and everything the agent did not touch keep going.
//!
//! Ownership: [`Creator`] owns the agent run (child process and its channel), the undo texts
//! and the last scene it applied. It borrows the simulation only for the length of each call.
//! The panel and the lasers are plain scene entities made through `LiveWorld`, so this file
//! names no module types: the registry checks them like any scene edit. Their scene ids start
//! at [`FIRST_ID`], far above anything a scene file holds, and are never written to the file.

use engine_core::Sim;
use engine_core::live_edit::{Followed, LiveIds, LiveWorld, follow};
use engine_core::scene::{self, Scene, SceneEntity};
use engine_studio::agent::{AgentEvent, AgentRun};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Scene id of the panel; the two lasers follow it. Above the ids scene files use (and below
/// 2^53, so JSON numbers keep them exact).
pub const FIRST_ID: u64 = 1 << 40;
/// The input actions the lasers press with, bound here to each controller's trigger.
const PRESS_LEFT: &str = "sproutyard.create.press_left";
const PRESS_RIGHT: &str = "sproutyard.create.press_right";
/// Each panel button sets one of these actions when clicked.
const PICK: &str = "sproutyard.create.pick.";
const UNDO: &str = "sproutyard.create.undo";
const STOP: &str = "sproutyard.create.stop";
/// At most this many prompts on the panel (two columns of four).
pub const MAX_PROMPTS: usize = 8;
/// A prompt longer than this is refused when the list is read.
pub const MAX_PROMPT_CHARS: usize = 120;
/// Scene texts kept for undo (memory rule: bounded).
const UNDO_KEEP: usize = 16;
/// Characters of agent text shown on the panel.
const STATUS_CHARS: usize = 140;
/// How often the scene file is looked at.
const LOOK_EVERY: Duration = Duration::from_millis(250);

/// The prompts offered when no list is given: things that read well in any room-scale scene.
pub const DEFAULT_PROMPTS: [&str; 6] = [
    "Add a crate I can pick up in front of me",
    "Add a warm lamp light above me",
    "Make the sky a sunset",
    "Add a ramp and a ball that rolls down it",
    "Add a small tree next to me",
    "Make it night with soft moonlight",
];

/// What the panel says, which also decides which buttons it shows.
#[derive(Debug, Clone, PartialEq)]
enum Status {
    Ready,
    Working(String),
    Done(String),
    Problem(String),
}

/// Counts for the run's report.
#[derive(Debug, Default, Clone, Copy)]
pub struct Counts {
    pub turns: u32,
    pub in_place: u32,
    pub reloads: u32,
    pub undos: u32,
}

/// Starts the agent for one prompt; the CLI's starts the real program, tests a scripted run.
pub type StartAgent = fn(&mut AgentSetup, &str, Option<&str>) -> Result<AgentRun, String>;

/// What the agent needs to run: where the project is and how to reach the engine.
pub struct AgentSetup {
    pub scene: String,
    pub root: PathBuf,
    /// Temporary folder holding the MCP config (removed when dropped) and the config path.
    pub mcp: Option<(engine_host::TempDir, PathBuf)>,
}

pub struct Creator {
    path: PathBuf,
    prompts: Vec<String>,
    setup: AgentSetup,
    start: StartAgent,
    /// The scene as last applied to the world, and its text.
    applied: Scene,
    applied_text: String,
    rig: u64,
    head: Option<u64>,
    run: Option<AgentRun>,
    session: Option<String>,
    undo: Vec<String>,
    status: Status,
    /// The status the panel shows now (to rebuild it only on change).
    shown: Option<Status>,
    looked: Instant,
    /// Pick a prompt by itself at this tick (scripted checks, `--create-pick`).
    pick_at: Option<(u64, usize)>,
    pub counts: Counts,
    pub problems: Vec<String>,
}

impl Creator {
    /// Reads the scene file and finds its rig. Errors are plain sentences for the report.
    pub fn new(
        path: &Path,
        prompts: Vec<String>,
        setup: AgentSetup,
        start: StartAgent,
        pick_at: Option<(u64, usize)>,
    ) -> Result<Self, String> {
        let text =
            std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let applied = scene::parse(&text).map_err(|e| e.to_string())?;
        let has = |e: &SceneEntity, c: &str| e.components.contains_key(c);
        let rig = applied
            .entities
            .iter()
            .find(|e| has(e, "XrRig"))
            .map(|e| e.id)
            .ok_or("--create needs a VR scene: no entity has XrRig")?;
        let head = applied
            .entities
            .iter()
            .find(|e| e.components.get("XrTracked").and_then(|t| t.get("source")) == Some(&json!("Head")))
            .map(|e| e.id);
        if prompts.is_empty() || prompts.len() > MAX_PROMPTS {
            return Err(format!("give 1 to {MAX_PROMPTS} prompts"));
        }
        if let Some(p) = prompts.iter().find(|p| p.chars().count() > MAX_PROMPT_CHARS) {
            return Err(format!(
                "a prompt is longer than {MAX_PROMPT_CHARS} characters: {p}"
            ));
        }
        Ok(Self {
            path: path.to_path_buf(),
            prompts,
            setup,
            start,
            applied,
            applied_text: text,
            rig,
            head,
            run: None,
            session: None,
            undo: Vec::new(),
            status: Status::Ready,
            shown: None,
            looked: Instant::now(),
            pick_at,
            counts: Counts::default(),
            problems: Vec::new(),
        })
    }

    /// Puts the lasers, the trigger bindings and the panel into the world (again after a
    /// reload, which builds the world from the file alone).
    pub fn attach(&mut self, sim: &mut Sim) -> Result<(), String> {
        bind_triggers(sim);
        let mut ids = LiveIds::of(&mut sim.world);
        let mut live = LiveWorld::new(sim, &mut ids);
        for e in [
            self.laser(1, "LeftAim", PRESS_LEFT),
            self.laser(2, "RightAim", PRESS_RIGHT),
        ] {
            if live.entity(e.id).is_none() && live.create(&e).is_none() {
                return Err("this build cannot make controller lasers (UiRay, XrTracked, Line)".into());
            }
        }
        self.shown = None;
        self.show(&mut live)
    }

    /// After each tick: buttons pressed this tick.
    pub fn tick(&mut self, sim: &mut Sim) {
        let mut picked = None;
        let mut undo = false;
        let mut stop = false;
        if let Some(a) = sim.world.get_resource::<engine_core::actions::ActionState>() {
            for i in 0..self.prompts.len() {
                if a.just_pressed(&format!("{PICK}{i}")) {
                    picked = Some(i);
                }
            }
            undo = a.just_pressed(UNDO);
            stop = a.just_pressed(STOP);
        }
        if let Some((at, i)) = self.pick_at
            && sim.tick() >= at
        {
            self.pick_at = None;
            picked = Some(i);
        }
        if stop && let Some(run) = self.run.as_mut() {
            run.stop();
        }
        if self.run.is_some() {
            return;
        }
        if let Some(i) = picked {
            self.begin(sim, i);
        } else if undo {
            self.undo();
        }
    }

    /// Each frame: the agent's news, then the scene file.
    pub fn frame(&mut self, sim: &mut Sim) {
        let mut ended = false;
        if let Some(run) = self.run.as_mut() {
            for ev in run.poll() {
                match ev {
                    AgentEvent::Session(id) => self.session = Some(id),
                    AgentEvent::Step(s) => self.status = Status::Working(s),
                    AgentEvent::Text(_) => {}
                    AgentEvent::Done { ok: true, text } => {
                        self.status = Status::Done(if text.is_empty() { "Done.".into() } else { text });
                        ended = true;
                    }
                    AgentEvent::Done { ok: false, text } | AgentEvent::Failed(text) => {
                        self.status = Status::Problem(text);
                        ended = true;
                    }
                }
            }
        }
        if ended {
            self.run = None;
        }
        if ended || self.looked.elapsed() >= LOOK_EVERY {
            self.looked = Instant::now();
            self.follow_file(sim);
        }
        if self.shown.as_ref() != Some(&self.status) {
            let mut ids = LiveIds::of(&mut sim.world);
            if let Err(m) = self.show(&mut LiveWorld::new(sim, &mut ids)) {
                self.note(m);
            }
        }
    }

    /// Ends a running agent (the headset session is over).
    pub fn finish(&mut self) {
        if let Some(mut run) = self.run.take() {
            run.stop();
        }
    }

    pub fn status_words(&self) -> String {
        status_text(&self.status)
    }

    fn begin(&mut self, sim: &mut Sim, i: usize) {
        let Some(prompt) = self.prompts.get(i) else { return };
        let request = format!("{prompt}.{}", self.where_player_is(sim));
        match (self.start)(&mut self.setup, &request, self.session.as_deref()) {
            Ok(run) => {
                self.undo.push(self.applied_text.clone()); // kept as it was before this turn
                if self.undo.len() > UNDO_KEEP {
                    self.undo.remove(0);
                }
                self.run = Some(run);
                self.counts.turns += 1;
                self.status = Status::Working(format!("Asked: {prompt}"));
            }
            Err(m) => self.status = Status::Problem(m),
        }
    }

    fn undo(&mut self) {
        let Some(text) = self.undo.pop() else {
            self.status = Status::Problem("Nothing to undo yet.".into());
            return;
        };
        match engine_host::write_replacing(&self.path, text.as_bytes(), None) {
            Ok(_) => {
                self.counts.undos += 1;
                self.status = Status::Done("Undone: the scene is as it was before the last prompt.".into());
                // The next look applies it.
                self.looked = Instant::now() - LOOK_EVERY;
            }
            Err(e) => self.status = Status::Problem(format!("cannot write the scene: {e}")),
        }
    }

    /// Where the head is, in words the agent can place things by.
    fn where_player_is(&self, sim: &mut Sim) -> String {
        let Some(head) = self.head else {
            return String::new();
        };
        let mut ids = LiveIds::of(&mut sim.world);
        let live = LiveWorld::new(sim, &mut ids);
        let Some(t) = live
            .entity(head)
            .and_then(|e| e.components.get("Transform").cloned())
        else {
            return String::new();
        };
        let n = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let (p, q) = (&t["translation"], &t["rotation"]);
        let (qx, qy, qz, qw) = (n(q, "x"), n(q, "y"), n(q, "z"), n(q, "w"));
        // The head's -Z axis rotated into the world, flattened onto the ground.
        let fx = -2.0 * (qx * qz + qw * qy);
        let fz = -(1.0 - 2.0 * (qx * qx + qy * qy));
        let len = (fx * fx + fz * fz).sqrt().max(1e-6);
        format!(
            " The player's head is at x {:.2}, y {:.2}, z {:.2} (meters, world space) and they face \
             x {:.2}, z {:.2} on the ground; \"in front of me\" means about 1.5 m that way. Keep \
             new things within a few meters.",
            n(p, "x"),
            n(p, "y"),
            n(p, "z"),
            fx / len,
            fz / len
        )
    }

    /// Applies the scene file to the world when it changed.
    fn follow_file(&mut self, sim: &mut Sim) {
        let Ok(text) = std::fs::read_to_string(&self.path) else {
            return;
        };
        if text == self.applied_text {
            return;
        }
        let new = match scene::parse(&text) {
            Ok(s) => s,
            Err(e) => {
                self.status = Status::Problem(first_line(&e.to_string()));
                return;
            }
        };
        match follow(sim, &self.applied, &new) {
            Ok(f) => {
                self.applied = new;
                self.applied_text = text;
                match f {
                    Followed::Same => {}
                    Followed::InPlace(_) => self.counts.in_place += 1,
                    Followed::Reloaded => {
                        self.counts.reloads += 1;
                        if let Err(m) = self.attach(sim) {
                            self.note(m);
                        }
                    }
                }
            }
            Err(e) => self.status = Status::Problem(first_line(&e.to_string())),
        }
    }

    fn note(&mut self, m: String) {
        if self.problems.len() < 20 && !self.problems.contains(&m) {
            self.problems.push(m);
        }
    }

    fn laser(&self, n: u64, source: &str, press: &str) -> SceneEntity {
        entity(
            FIRST_ID + n,
            "create laser",
            json!({
                "XrTracked": { "rig": self.rig, "source": source },
                "UiRay": { "pointer": 900 + n, "press": press, "scroll": "" },
                "Transform": transform([0.0, 0.0, 0.0]),
                "Line": {
                    "points": [{ "x": 0.0, "y": 0.0, "z": -0.02 }, { "x": 0.0, "y": 0.0, "z": -1.6 }],
                    "width": 0.004,
                    "color": warm(),
                    "end_color": { "r": 0.95, "g": 0.66, "b": 0.3, "a": 0.0 },
                    "closed": false
                }
            }),
        )
    }

    /// Makes or replaces the panel for the current status.
    fn show(&mut self, live: &mut LiveWorld) -> Result<(), String> {
        let panel = self.panel();
        let taken = if live.entity(FIRST_ID).is_some() {
            live.replace(&panel)
        } else {
            live.create(&panel)
        };
        taken.ok_or("this build cannot make world panels (UiPanel)")?;
        self.shown = Some(self.status.clone());
        Ok(())
    }

    /// The panel: a title, the status, then one full-width button per prompt and undo; while
    /// the agent works only a stop button, so nothing else can be pressed by mistake.
    fn panel(&self) -> SceneEntity {
        let mut items = vec![
            label("title", "Create", TITLE_SIZE),
            label("status", &status_text(&self.status), STATUS_SIZE),
            // Groups sit further apart than items inside them.
            json!({ "id": "", "span": 1, "height": GAP, "widget": "Spacer" }),
        ];
        if matches!(self.status, Status::Working(_)) {
            items.push(button("stop", "Stop", STOP));
        } else {
            for (i, p) in self.prompts.iter().enumerate() {
                items.push(button(
                    &format!("prompt.{i}"),
                    &short(p, BUTTON_CHARS),
                    &format!("{PICK}{i}"),
                ));
            }
            items.push(button("undo", "Undo last change", UNDO));
        }
        let buttons = items.len() - 3;
        let height = 2.0 * PAD
            + TITLE_SIZE * 1.3
            + STATUS_SIZE * 1.3 * 2.0
            + buttons as f32 * BUTTON_HEIGHT
            + GAP
            + (items.len() - 1) as f32 * GAP;
        entity(
            FIRST_ID,
            "create panel",
            json!({
                "Transform": transform([0.0, 1.4, -0.7]),
                "UiAnchor": { "target": self.rig, "offset": { "x": 0.0, "y": 1.4, "z": -0.7 },
                              "relative": true, "smoothing": 0.0 },
                "UiPanel": {
                    "size": { "x": 0.72, "y": height },
                    "columns": 1,
                    "padding": PAD,
                    "gap": GAP,
                    "text_size": 0.022,
                    "face": "Yaw",
                    "max_distance": 0.0,
                    "interactive": true,
                    "background": { "r": 0.071, "g": 0.075, "b": 0.09, "a": 0.94 },
                    "text_color": { "r": 0.93, "g": 0.92, "b": 0.89, "a": 1.0 },
                    "widget": { "r": 0.15, "g": 0.16, "b": 0.19, "a": 1.0 },
                    "hover": { "r": 0.23, "g": 0.25, "b": 0.3, "a": 1.0 },
                    "accent": warm()
                },
                "UiContent": { "items": items }
            }),
        )
    }
}

/// Panel spacing on one scale (meters): the gap inside the list is half the edge padding.
const PAD: f32 = 0.024;
const GAP: f32 = 0.012;
const TITLE_SIZE: f32 = 0.04;
const STATUS_SIZE: f32 = 0.02;
const BUTTON_HEIGHT: f32 = 0.056;
/// Characters a button shows of its prompt at the panel's text size; the agent gets it all.
const BUTTON_CHARS: usize = 40;

/// The lasers' colour and the panel's accent: one warm hue, so what can be pressed reads as one.
fn warm() -> Value {
    json!({ "r": 0.95, "g": 0.63, "b": 0.25, "a": 1.0 })
}

fn status_text(s: &Status) -> String {
    let (head, body) = match s {
        Status::Ready => return "Point at a prompt and pull the trigger.".into(),
        Status::Working(t) => ("Working", t.as_str()),
        Status::Done(t) => ("Done", t.as_str()),
        Status::Problem(t) => ("Problem", t.as_str()),
    };
    format!("{head}: {}", short(&first_line(body), STATUS_CHARS))
}

/// `s` cut to `n` characters, with "..." when cut.
fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let cut: String = s.chars().take(n.saturating_sub(3)).collect();
    format!("{}...", cut.trim_end())
}

fn first_line(s: &str) -> String {
    s.lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim()
        .to_string()
}

fn entity(id: u64, name: &str, components: Value) -> SceneEntity {
    SceneEntity {
        id,
        name: Some(name.into()),
        components: match components {
            Value::Object(m) => m.into_iter().collect(),
            _ => Default::default(),
        },
    }
}

fn transform(at: [f32; 3]) -> Value {
    json!({ "translation": { "x": at[0], "y": at[1], "z": at[2] },
            "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
            "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } })
}

fn label(id: &str, text: &str, size: f32) -> Value {
    json!({ "id": id, "span": 1, "height": 0.0,
            "widget": { "Label": { "text": text, "size": size, "align": "Left" } } })
}

fn button(id: &str, text: &str, action: &str) -> Value {
    json!({ "id": id, "span": 1, "height": BUTTON_HEIGHT,
            "widget": { "Button": { "text": text, "action": action } } })
}

/// Each controller's trigger presses its laser.
fn bind_triggers(sim: &mut Sim) {
    use engine_input::{ActionDef, ActionMap, Binding, MAP_FORMAT};
    let mut map = sim.world.remove_resource::<ActionMap>().unwrap_or(ActionMap {
        format: MAP_FORMAT.into(),
        version: 1,
        actions: Default::default(),
    });
    for (action, input) in [(PRESS_LEFT, "xr:left/trigger"), (PRESS_RIGHT, "xr:right/trigger")] {
        map.actions.insert(
            action.into(),
            ActionDef {
                bindings: vec![Binding::new(input)],
                set: String::new(),
            },
        );
    }
    sim.world.insert_resource(map);
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = "../../examples/xr.scene.json";

    /// Stands in for the agent: adds one crate to the scene file, as `entity_create` would,
    /// and ends its turn.
    fn fake_agent(setup: &mut AgentSetup, prompt: &str, _: Option<&str>) -> Result<AgentRun, String> {
        assert!(prompt.contains("The player's head is at"), "{prompt}");
        let path = setup.root.join(&setup.scene);
        let mut s: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        s["entities"].as_array_mut().unwrap().push(json!({
            "id": 500, "name": "made",
            "components": { "Transform": transform([0.0, 1.0, -1.5]), "Model": { "asset": "primitive:cube" } }
        }));
        std::fs::write(&path, s.to_string()).unwrap();
        Ok(AgentRun::scripted(
            vec![
                AgentEvent::Step("Entity create".into()),
                AgentEvent::Done {
                    ok: true,
                    text: "Added a crate in front of you.".into(),
                },
            ],
            false,
        ))
    }

    fn has(sim: &mut Sim, id: u64) -> bool {
        let mut ids = LiveIds::of(&mut sim.world);
        LiveWorld::new(sim, &mut ids).entity(id).is_some()
    }

    fn press(sim: &mut Sim, action: &str) {
        let t = sim.tick();
        let ev = |tick, value| engine_input::InputEvent {
            tick,
            input: None,
            action: Some(action.into()),
            value,
            ..engine_input::InputEvent::default()
        };
        engine_input::feed(&mut sim.world, &[ev(t, 1.0), ev(t + 1, 0.0)]).unwrap();
    }

    fn step(sim: &mut Sim, c: &mut Creator, n: u32) {
        for _ in 0..n {
            sim.step();
            c.tick(sim);
        }
        c.looked = Instant::now() - LOOK_EVERY;
        c.frame(sim);
    }

    #[test]
    fn a_picked_prompt_changes_the_running_world_and_undo_takes_it_back() {
        let dir = engine_host::temp_dir("xr-create-test").unwrap();
        let path = dir.path().join("xr.scene.json");
        std::fs::copy(EXAMPLE, &path).unwrap();
        std::fs::copy(
            "../../examples/xr.actions.json",
            dir.path().join("xr.actions.json"),
        )
        .unwrap();
        let mut sim = engine_agent::engine::load_file(&path, "xr.scene.json", 1).unwrap();
        let setup = AgentSetup {
            scene: "xr.scene.json".into(),
            root: dir.path().to_path_buf(),
            mcp: None,
        };
        let prompts = DEFAULT_PROMPTS.iter().map(|p| p.to_string()).collect();
        let mut c = Creator::new(&path, prompts, setup, fake_agent, None).unwrap();
        c.attach(&mut sim).unwrap();
        assert!(has(&mut sim, FIRST_ID) && has(&mut sim, FIRST_ID + 1) && has(&mut sim, FIRST_ID + 2));
        step(&mut sim, &mut c, 5);
        let ticks = sim.tick();

        // The panel's first button sets its action; the agent runs and the world follows.
        press(&mut sim, &format!("{PICK}0"));
        step(&mut sim, &mut c, 2);
        assert_eq!(c.counts.turns, 1);
        step(&mut sim, &mut c, 1);
        assert!(has(&mut sim, 500), "the crate is in the running world");
        assert_eq!((c.counts.in_place, c.counts.reloads), (1, 0));
        assert_eq!(c.status, Status::Done("Added a crate in front of you.".into()));
        assert!(sim.tick() > ticks, "the world kept running");
        assert!(has(&mut sim, FIRST_ID), "the panel stays");

        // Undo writes the scene as it was and the world follows again.
        press(&mut sim, UNDO);
        step(&mut sim, &mut c, 2);
        step(&mut sim, &mut c, 1);
        assert!(!has(&mut sim, 500));
        assert_eq!(c.counts.undos, 1);
        assert!(c.problems.is_empty(), "{:?}", c.problems);
    }

    #[test]
    fn a_scene_without_a_rig_or_too_many_prompts_is_refused() {
        let setup = || AgentSetup {
            scene: String::new(),
            root: PathBuf::new(),
            mcp: None,
        };
        let drift = Path::new("../../examples/drift.scene.json");
        let one = vec!["Add a crate".to_string()];
        assert!(Creator::new(drift, one, setup(), fake_agent, None).is_err());
        let many = vec!["Add a crate".to_string(); MAX_PROMPTS + 1];
        assert!(Creator::new(Path::new(EXAMPLE), many, setup(), fake_agent, None).is_err());
    }
}
