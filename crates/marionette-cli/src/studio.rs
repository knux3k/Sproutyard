//! `marionette studio`: the chat-first window (decision 0131). The AI edits the scene through
//! the engine's MCP server; the studio's own undo and checks go through the same operation
//! table in this process.
//!
//! Ownership: `Host` borrows the CLI's `Agent` (operation table) for the whole run and owns
//! the temporary folder that holds the agent's MCP config (removed when the host drops).

use marionette_agent::{Agent, engine};
use marionette_core::{Diagnostic, Errors, Sim};
use marionette_editor::Editor;
use marionette_studio::agent::{self, AgentEvent, AgentRun};
use marionette_studio::settings::{self, Settings};
use marionette_studio::shot::{ShotOptions, shot};
use marionette_studio::studio::{Screen, Tab};
use marionette_studio::window::{StudioOptions, run};
use marionette_studio::{Check, Studio, StudioHost};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Ticks the scene runs as the check when the project has no tests (two seconds at 60 Hz).
const CHECK_TICKS: u64 = 120;

struct Host<'a> {
    agent: &'a mut Agent,
    scene: String,
    seed: u64,
    player: Option<engine::SoundPlayer>,
    mcp: Option<(marionette_host::TempDir, PathBuf)>,
    demo: Option<Demo>,
    name: String,
}

/// A scripted agent turn for screenshots: the edits are made through real operations, so the
/// card, check and undo that follow are the real ones.
struct Demo {
    ops: Vec<(String, Value)>,
    events: Vec<AgentEvent>,
    open: bool,
}

impl marionette_editor::Host for Host<'_> {
    fn load(&mut self) -> Result<Sim, Errors> {
        self.agent.load_sim(&self.scene, self.seed)
    }
    fn call(&mut self, op: &str, input: Value) -> Result<Value, Errors> {
        self.agent.call(op, input)
    }
    fn device(&mut self, sim: &mut Sim, input: &str, value: f32) {
        let tick = sim.tick();
        let _ = engine::queue_live(sim, tick, input, false, value);
    }
    fn after_ticks(&mut self, sim: &mut Sim) {
        if let Some(p) = self.player.as_mut() {
            let _ = p.frame(&mut sim.world, 0.0);
        }
    }
}

impl StudioHost for Host<'_> {
    fn scene_text(&mut self) -> Result<String, Errors> {
        let path = self.agent.resolve(&self.scene)?;
        std::fs::read_to_string(&path).map_err(|e| io_error(&path, e))
    }

    fn restore(&mut self, text: &str) -> Result<(), Errors> {
        let path = self.agent.resolve(&self.scene)?;
        marionette_host::write_replacing(&path, text.as_bytes(), None)
            .map(|_| ())
            .map_err(|e| io_error(&path, e))
    }

    fn check(&mut self) -> Check {
        if self.agent.root().join("tests").is_dir() {
            return match self.agent.call("test_run", json!({ "path": "tests" })) {
                Ok(v) => {
                    let passed = v["passed"].as_u64().unwrap_or(0) as u32;
                    let failed = v["failed"].as_u64().unwrap_or(0) as u32;
                    if failed == 0 {
                        Check::Passed(passed)
                    } else {
                        Check::Failed {
                            passed,
                            failed,
                            first: first_failure(&v),
                        }
                    }
                }
                Err(e) => Check::Broken(first_line(&e)),
            };
        }
        match self.agent.call(
            "scene_run",
            json!({ "scene": self.scene, "ticks": CHECK_TICKS, "seed": self.seed }),
        ) {
            Ok(_) => Check::Ran(CHECK_TICKS),
            Err(e) => Check::Broken(first_line(&e)),
        }
    }

    fn start_agent(&mut self, prompt: &str, resume: Option<&str>) -> Result<AgentRun, String> {
        if let Some(d) = self.demo.take() {
            for (op, input) in d.ops {
                self.agent.call(&op, input).map_err(|e| first_line(&e))?;
            }
            return Ok(AgentRun::scripted(d.events, d.open));
        }
        if self.mcp.is_none() {
            let dir = marionette_host::temp_dir("studio")
                .map_err(|e| format!("cannot make a temporary folder: {e}"))?;
            let exe =
                std::env::current_exe().map_err(|e| format!("cannot find the marionette program: {e}"))?;
            let path = agent::write_mcp_config(dir.path(), &exe)?;
            self.mcp = Some((dir, path));
        }
        let Some((_, mcp)) = &self.mcp else {
            return Err("no MCP config".into());
        };
        let (cmd, stdin) = agent::command(prompt, &self.scene, mcp, resume, self.agent.root());
        AgentRun::start(cmd, stdin)
    }

    fn agent_name(&self) -> &str {
        &self.name
    }
}

fn first_failure(v: &Value) -> String {
    let Some(r) = v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["passed"] == json!(false))
    else {
        return "a test failed".into();
    };
    let name = r["name"].as_str().unwrap_or("a test");
    if let Some(a) = r["assertions"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| a["passed"] == json!(false))
    {
        return format!("{name}: {}", a["message"].as_str().unwrap_or("failed"));
    }
    if let Some(e) = r["errors"].as_array().and_then(|e| e.first()) {
        return format!("{name}: {}", e["message"].as_str().unwrap_or("could not run"));
    }
    format!("{name} failed")
}

fn first_line(e: &Errors) -> String {
    e.to_string().lines().next().unwrap_or("").to_string()
}

fn io_error(path: &Path, e: std::io::Error) -> Errors {
    Errors::from(Diagnostic::error("E_IO", format!("{}: {e}", path.display())))
}

/// The `marionette studio` flags (see `Command::Studio` for why they are a struct).
#[derive(clap::Args, Debug)]
pub struct StudioArgs {
    pub scene: String,
    #[arg(long, default_value_t = 0)]
    pub seed: u64,
    /// Window (or picture) size in pixels, e.g. 1600x900.
    #[arg(long, default_value = "1600x900")]
    pub size: String,
    /// Do not open the audio device.
    #[arg(long)]
    pub mute: bool,
    /// Close after this many frames (for scripted checks).
    #[arg(long)]
    pub frames: Option<u64>,
    /// Start in the dark theme (the default; a choice made in Settings is remembered).
    #[arg(long, conflicts_with = "light")]
    pub dark: bool,
    /// Start in the light theme.
    #[arg(long)]
    pub light: bool,
    /// Show the AI's changes only when its turn ends, not live as it edits.
    #[arg(long)]
    pub no_live: bool,
    /// Start in focus mode (game view only, one input bar).
    #[arg(long)]
    pub focus: bool,
    /// Start on this tab: scene, assets, tests or settings.
    #[arg(long)]
    pub tab: Option<String>,
    /// Save a picture of the studio to this PNG instead of opening a window.
    #[arg(long)]
    pub shot: Option<String>,
    /// Pixels per UI point for --shot (2 for a sharp picture).
    #[arg(long, default_value_t = 1.0)]
    pub scale: f32,
    /// Simulation ticks to run before --shot.
    #[arg(long, default_value_t = 0)]
    pub ticks: u64,
    /// Play one scripted AI turn first (screenshots): change, working, problem or
    /// history. It edits the scene file through operations: use a copy.
    #[arg(long)]
    pub demo: Option<String>,
}

/// Options of `marionette studio`.
pub struct StudioRun<'a> {
    pub scene: &'a str,
    pub seed: u64,
    pub width: u32,
    pub height: u32,
    pub mute: bool,
    pub frames: Option<u64>,
    /// Theme from a flag (`Some(true)` is dark); `None` uses the saved choice.
    pub dark: Option<bool>,
    /// `Some(false)` from `--no-live`; `None` uses the saved choice.
    pub live: Option<bool>,
    pub focus: bool,
    pub tab: Option<&'a str>,
    /// Save a picture of the studio to this PNG instead of opening a window.
    pub shot: Option<&'a str>,
    pub scale: f32,
    pub ticks: u64,
    /// Scripted turn for screenshots: `change`, `working`, `problem` or `history`.
    pub demo: Option<&'a str>,
}

pub fn studio(agent: &mut Agent, o: StudioRun) -> Result<Value, Errors> {
    let base = agent
        .resolve(o.scene)?
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let sim = agent.load_sim(o.scene, o.seed)?;
    let name = match std::env::var(agent::AGENT_ENV) {
        Ok(t) if !t.trim().is_empty() => t.split_whitespace().next().unwrap_or("Agent").to_string(),
        _ => "Claude".to_string(),
    };
    let mut host = Host {
        agent,
        scene: o.scene.to_string(),
        seed: o.seed,
        player: None,
        mcp: None,
        demo: None,
        name,
    };
    let text = host.scene_text()?;
    let mut s = Studio::new(Editor::new(o.scene, sim), &text);
    // Pictures use the defaults so they look the same on every machine; a window starts
    // from the person's saved choices.
    let file = if o.shot.is_some() { None } else { settings::path() };
    let saved = file.as_deref().map(settings::load).unwrap_or_default();
    s.dark = o.dark.unwrap_or(saved.dark);
    s.live = o.live.unwrap_or(saved.live);
    let start = Settings {
        dark: s.dark,
        live: s.live,
    };
    if o.focus {
        s.screen = Screen::Focus;
    }
    s.tab = match o.tab {
        Some("assets") => Tab::Assets,
        Some("tests") => Tab::Tests,
        Some("settings") => Tab::Settings,
        _ => Tab::Scene,
    };
    if let Some(kind) = o.demo {
        run_demo(&mut s, &mut host, &text, kind)?;
    }

    if let Some(out) = o.shot {
        let opts = ShotOptions {
            width: o.width,
            height: o.height,
            scale: o.scale,
            sample_count: 4,
            base_dir: base,
            ticks: o.ticks,
        };
        shot(&mut s, &mut host, &opts, Path::new(out)).map_err(|e| e.with_file(o.scene))?;
        return Ok(
            json!({ "ok": true, "command": "studio", "file": o.scene, "shot": out, "cards": s.cards().count() }),
        );
    }

    if !o.mute {
        // The sound player and the window each keep the folder.
        host.player = engine::SoundPlayer::new(base.clone()).ok();
    }
    let opts = StudioOptions {
        title: format!("Marionette Studio - {}", o.scene),
        width: o.width,
        height: o.height,
        sample_count: 4,
        base_dir: base,
        max_frames: o.frames,
    };
    let s = run(s, opts, &mut host).map_err(|e| e.with_file(o.scene))?;
    // Only what the person changed in the window is saved, not a one-off flag.
    let end = Settings {
        dark: s.dark,
        live: s.live,
    };
    let mut warning = Value::Null;
    if end != start
        && let Some(f) = &file
        && let Err(e) = settings::save(f, end)
    {
        warning = json!(first_line(&e));
    }
    Ok(json!({
        "ok": true,
        "command": "studio",
        "file": o.scene,
        "cards": s.cards().count(),
        "busy": s.busy(),
        "settings_not_saved": warning,
    }))
}

/// Plays one scripted turn so a screenshot shows a real card: the edit is a real operation
/// on the scene file, chosen from what the scene holds. The scene file is changed; run it on
/// a copy.
fn run_demo(s: &mut Studio, host: &mut Host, text: &str, kind: &str) -> Result<(), Errors> {
    let scene: Value =
        serde_json::from_str(text).map_err(|e| Errors::from(Diagnostic::error("E_JSON", e.to_string())))?;
    let (request, ops, reply) = demo_change(&host.scene, &scene);
    let steps: Vec<AgentEvent> = ops
        .iter()
        .map(|(op, input)| AgentEvent::Step(agent::step_words(op, Some(input))))
        .collect();
    let mut events = vec![AgentEvent::Step("Observe tree".into())];
    events.extend(steps);
    let open = kind == "working";
    match kind {
        "working" => {}
        "problem" => events.push(AgentEvent::Failed(
            "The agent stopped before it finished (demo of the problem card): an operation was refused because the scene would not validate.".into(),
        )),
        _ => events.push(AgentEvent::Done { ok: true, text: reply }),
    }
    host.demo = Some(Demo { ops, events, open });
    s.send(host, &request);
    s.poll(host);
    if kind == "history" {
        // A second turn, so the history list has more than one change.
        let (request2, ops2, reply2) = demo_second(&host.scene, &scene);
        host.demo = Some(Demo {
            events: vec![AgentEvent::Done {
                ok: true,
                text: reply2,
            }],
            ops: ops2,
            open: false,
        });
        let newest = s.cards().next().map(|c| c.id);
        if let Some(c) = newest {
            s.keep(c);
        }
        s.send(host, &request2);
        s.poll(host);
        s.history_open = true;
    }
    Ok(())
}

/// The first demo edit: brighten a named light, else raise the first named thing.
fn demo_change(scene: &str, v: &Value) -> (String, Vec<(String, Value)>, String) {
    let list = v["entities"].as_array().cloned().unwrap_or_default(); // owned copy to edit
    for e in &list {
        if let Some(cc) = e["components"].get("CharacterController")
            && let Some(j) = cc["jump_speed"].as_f64()
        {
            let name = e["name"].as_str().unwrap_or("player").to_string();
            let mut c = cc.clone(); // edited copy of the component
            c["jump_speed"] = json!((j * 1.25 * 10.0).round() / 10.0);
            if let Some(g) = c["gravity"].as_f64() {
                c["gravity"] = json!((g * 0.8 * 10.0).round() / 10.0);
            }
            let input = json!({ "scene": scene, "id": e["id"], "set": { "CharacterController": c } });
            return (
                format!("make the {name} jump higher"),
                vec![("entity_update".into(), input)],
                format!("Done. The {name} now jumps higher and lands softer."),
            );
        }
    }
    for e in &list {
        for (ty, field) in [
            ("PointLight", "intensity"),
            ("SpotLight", "intensity"),
            ("DirectionalLight", "illuminance"),
        ] {
            if let Some(light) = e["components"].get(ty) {
                let name = e["name"].as_str().unwrap_or("light").to_string();
                let mut l = light.clone(); // edited copy of the component
                let i = l[field].as_f64().unwrap_or(1.0);
                l[field] = json!((i * 1.6 * 100.0).round() / 100.0);
                let input = json!({ "scene": scene, "id": e["id"], "set": { ty: l } });
                return (
                    format!("make the {name} brighter"),
                    vec![("entity_update".into(), input)],
                    format!("Done. The {name} is brighter now."),
                );
            }
        }
    }
    for e in &list {
        if let (Some(name), Some(p)) = (e["name"].as_str(), e["components"].get("Transform")) {
            let mut t = p.clone(); // edited copy of the component
            let y = t["translation"]["y"].as_f64().unwrap_or(0.0);
            t["translation"]["y"] = json!(y + 1.0);
            let input = json!({ "scene": scene, "id": e["id"], "set": { "Transform": t } });
            return (
                format!("lift the {name} up a bit"),
                vec![("entity_update".into(), input)],
                format!("Done. The {name} sits one meter higher."),
            );
        }
    }
    (
        "add fog".into(),
        vec![(
            "resource_set".into(),
            json!({ "scene": scene, "resource": "Fog", "value": fog(0.02) }),
        )],
        "Done. There is a light fog now.".into(),
    )
}

fn demo_second(scene: &str, v: &Value) -> (String, Vec<(String, Value)>, String) {
    let _ = v;
    (
        "add a soft fog".into(),
        vec![(
            "resource_set".into(),
            json!({ "scene": scene, "resource": "Fog", "value": fog(0.015) }),
        )],
        "Done. A soft fog fills the distance.".into(),
    )
}

fn fog(density: f64) -> Value {
    json!({ "color": { "r": 0.78, "g": 0.83, "b": 0.88, "a": 1.0 }, "density": density })
}
