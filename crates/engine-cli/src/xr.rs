//! `sproutyard xr`: run a scene on a headset through OpenXR, or probe for one (decision 0190).

use crate::render::{Live, LiveSetup};
use engine_agent::{Engine, engine};
use engine_core::{Errors, Sim};
use engine_openxr::{XrHooks, XrOptions};
use engine_render::window::WindowHooks;
use engine_settings::HostSettings;
use engine_xr::gaze::{self, Gaze, GazeScript, GazeWatch};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub struct XrRun<'a> {
    pub engine: &'a Engine,
    pub path: &'a str,
    pub seed: u64,
    pub camera: Option<u64>,
    pub msaa: u32,
    pub frames: Option<u64>,
    pub ticks: Option<u64>,
    pub scale: f32,
    pub input: Option<&'a str>,
    pub record: Option<&'a str>,
    pub mute: bool,
    pub frame_list: bool,
    /// Make things from prompts in the headset (decision 0730): the prompt list, or `None`.
    pub create: Option<Create<'a>>,
    /// The player's files, as a window run takes them (decisions 0076, 0510, 0611).
    pub saves: Option<&'a str>,
    pub bindings: Option<&'a str>,
    pub settings: Option<&'a str>,
    /// Packaged games: what a crash folder needs. Given back when the run fails, for the
    /// window a game without a headset opens instead.
    pub crash: Option<&'a mut Option<crate::packaged::Crash>>,
    /// Show the engine's start card first (decision 0940).
    pub title_card: bool,
    /// A gaze script instead of the player's eyes (decision 0990).
    pub gaze: Option<&'a str>,
}

/// `--create` and its flags.
pub struct Create<'a> {
    /// A JSON file with a list of prompt strings (default: the built-in list).
    pub prompts: Option<&'a str>,
    /// Pick this prompt by itself at tick 30 (scripted checks without a person).
    pub pick: Option<usize>,
}

/// The headset's side of a run: the same between-ticks work as the window's ([`Live`]), and
/// making things from prompts.
struct Headset {
    live: Live,
    /// The game's eye gaze function, when it registered one (decision 0990).
    gaze: Option<GazeWatch>,
    #[cfg(feature = "studio")]
    create: Option<crate::xr_create::Creator>,
}

/// The label a settings screen shows as `{setting:xr.eye_gaze.status}`: on, off, or why the
/// headset gives none. Labels are presentation, as the settings are.
const GAZE_LABEL: &str = "xr.eye_gaze.status";

impl XrHooks for Headset {
    fn inputs(&mut self, sim: &mut Sim, events: &[engine_input::InputEvent]) -> Result<(), Errors> {
        // Buttons and sticks may be captured by a rebind; poses are set directly.
        let (buttons, poses): (Vec<_>, Vec<_>) = events.iter().cloned().partition(|e| e.input.is_some());
        for e in &buttons {
            if let Some(name) = &e.input {
                self.live.device(sim, name, e.value);
            }
        }
        self.live.queue(sim, &poses)
    }
    fn run_tick(&mut self, sim: &mut Sim, due: bool) -> bool {
        WindowHooks::run_tick(&mut self.live, sim, due)
    }
    fn tick(&mut self, sim: &mut Sim) {
        WindowHooks::tick(&mut self.live, sim);
        #[cfg(feature = "studio")]
        if let Some(c) = self.create.as_mut() {
            c.tick(sim);
        }
    }
    fn gaze_wanted(&self) -> bool {
        self.live.eye_gaze_on()
    }
    fn gaze(&mut self, sim: &mut Sim, gaze: &Gaze) -> Result<(), Errors> {
        let Some(watch) = self.gaze.as_mut() else {
            return Ok(());
        };
        let word = gaze.status.word();
        if let Some(mut l) = sim.world.get_resource_mut::<engine_core::tokens::SettingLabels>()
            && l.labels.get(GAZE_LABEL).is_none_or(|w| w != word)
        {
            l.labels.insert(GAZE_LABEL.into(), word.into());
        }
        let tick = sim.tick();
        let (choices, refused) = watch.frame(&mut sim.world, gaze, tick);
        if let Some(d) = refused {
            self.live.gaze_refused(&d);
        }
        // Choices go the way of the buttons, crash folder included; the gaze itself stops here.
        if choices.is_empty() {
            return Ok(());
        }
        self.live.queue(sim, &choices)
    }
    fn head(&mut self, position: [f32; 3], rotation: [f32; 4]) {
        self.live.set_head(position, rotation);
    }
    fn problem(&mut self, problem: &engine_core::Diagnostic) {
        self.live.problem(problem);
    }
    fn after_ticks(&mut self, sim: &mut Sim) {
        #[cfg(feature = "studio")]
        if let Some(c) = self.create.as_mut() {
            c.frame(sim);
        }
        self.live.after_ticks(sim);
    }
}

pub fn probe() -> Result<Value, Errors> {
    let found = engine_openxr::probe()?;
    Ok(json!({ "ok": true, "command": "xr", "probe": found }))
}

pub fn run(r: XrRun) -> Result<Value, Errors> {
    let watch = r.engine.eye_gaze().map(GazeWatch::new);
    let gaze_script = match r.gaze {
        Some(file) if watch.is_some() => Some(GazeScript::read(Path::new(file), file)?),
        Some(_) => {
            return Err(engine_core::Diagnostic::error(
                gaze::codes::NO_HOOK,
                "this game has no eye gaze function, so --gaze would do nothing",
            )
            .fix("register one with `Engine::builder().eye_gaze(...)` in the game's own binary")
            .into());
        }
        None => None,
    };
    let dir = Path::new(r.path)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let mut sim = r.engine.load_file(Path::new(r.path), r.path, r.seed)?;
    if let Some(f) = r.input {
        engine::feed_file(&mut sim, Path::new(f), f)?;
    }
    let settings =
        HostSettings::for_project(r.settings.map(PathBuf::from), &crate::render::project_of(r.path));
    // With a settings file, the player's anti-aliasing choice wins, as in the window.
    let msaa = r.settings.map_or(r.msaa, |_| settings.window().msaa);
    let mut crash = r.crash;
    let live = Live::open(
        LiveSetup {
            engine: r.engine,
            path: r.path,
            saves: r.saves,
            bindings: r.bindings,
            settings,
            // A provider's answer is waited for between frames, which would freeze the headset.
            ask: engine_agent::ask_host::opted_in(&sim).then_some("fallback"),
            crash: crash.as_mut().and_then(|c| c.take()),
            mute: r.mute,
            watch: false,
            record: r.record.is_some(),
            replaying: r.input.is_some(),
        },
        &mut sim,
    )?;
    let mut hooks = Headset {
        live,
        gaze: watch,
        #[cfg(feature = "studio")]
        create: None,
    };
    if let Some(c) = &r.create {
        start_create(&mut hooks, &mut sim, r.path, c)?;
    }
    let opts = XrOptions {
        camera: r.camera,
        sample_count: msaa,
        max_frames: r.frames,
        max_ticks: r.ticks,
        resolution_scale: r.scale,
        base_dir: dir,
        app_name: format!(
            "Sproutyard - {}",
            std::path::Path::new(&r.path)
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        ),
        frame_list: r.frame_list,
        title_card: r.title_card,
        eye_gaze: hooks.gaze.is_some(),
        gaze_script,
    };
    let ran = crate::render::while_drawn(|| engine_openxr::run(sim, opts, &mut hooks));
    let (sim, report) = match ran {
        Ok(done) => done,
        Err(e) => {
            if let Some(slot) = crash {
                *slot = hooks.live.crash.take();
            }
            return Err(e.with_file(r.path));
        }
    };
    #[cfg(feature = "studio")]
    let created = hooks.create.as_mut().map(|c| {
        c.finish();
        json!({
            "status": c.status_words(),
            "turns": c.counts.turns,
            "followed_in_place": c.counts.in_place,
            "reloads": c.counts.reloads,
            "undos": c.counts.undos,
            "problems": c.problems,
        })
    });
    let recorded = match r.record {
        Some(out) => Some(engine::save_recording(&sim, Path::new(out), out)?),
        None => None,
    };
    let mut sim = sim;
    let mut out = json!({
        "ok": true,
        "command": "xr",
        "file": r.path,
        "seed": r.seed,
        "state_hash": sim.state_hash(),
        "headset": report,
    });
    hooks.live.finish(&mut out);
    if let Some(n) = recorded {
        out["recorded_events"] = json!(n);
    }
    #[cfg(feature = "studio")]
    if let Some(c) = created {
        out["create"] = c;
    }
    Ok(out)
}

#[cfg(feature = "studio")]
fn start_create(hooks: &mut Headset, sim: &mut Sim, path: &str, c: &Create) -> Result<(), Errors> {
    use crate::xr_create::{AgentSetup, Creator, DEFAULT_PROMPTS};
    let fail = |m: String| Errors::from(engine_core::Diagnostic::error("xr.create", m));
    let prompts: Vec<String> = match c.prompts {
        Some(file) => {
            let text = std::fs::read_to_string(file).map_err(|e| fail(format!("cannot read {file}: {e}")))?;
            serde_json::from_str(&text)
                .map_err(|e| fail(format!("{file}: a list of prompt strings is expected: {e}")))?
        }
        None => DEFAULT_PROMPTS.iter().map(|p| p.to_string()).collect(),
    };
    let root = std::env::current_dir().map_err(|e| fail(format!("no working folder: {e}")))?;
    let setup = AgentSetup {
        scene: path.to_string(),
        root,
        mcp: None,
    };
    let pick_at = c.pick.map(|i| (30, i));
    let mut creator = Creator::new(Path::new(path), prompts, setup, start_agent, pick_at).map_err(fail)?;
    creator.attach(sim).map_err(fail)?;
    hooks.create = Some(creator);
    Ok(())
}

#[cfg(not(feature = "studio"))]
fn start_create(_: &mut Headset, _: &mut Sim, _: &str, c: &Create) -> Result<(), Errors> {
    let asked = if c.prompts.is_some() || c.pick.is_some() {
        " (--prompts and --create-pick too)"
    } else {
        ""
    };
    Err(engine_core::Diagnostic::error(
        "xr.create",
        format!("this build has no agent bridge for --create{asked}: build with feature studio"),
    )
    .into())
}

/// Starts the coding agent the way Sproutyard Studio does (decision 0131).
#[cfg(feature = "studio")]
fn start_agent(
    setup: &mut crate::xr_create::AgentSetup,
    prompt: &str,
    resume: Option<&str>,
) -> Result<engine_studio::agent::AgentRun, String> {
    use engine_studio::agent;
    if setup.mcp.is_none() {
        let dir =
            engine_host::temp_dir("xr-create").map_err(|e| format!("cannot make a temporary folder: {e}"))?;
        let exe = std::env::current_exe().map_err(|e| format!("cannot find the sproutyard program: {e}"))?;
        let path = agent::write_mcp_config(dir.path(), &exe)?;
        setup.mcp = Some((dir, path));
    }
    let Some((_, mcp)) = &setup.mcp else {
        return Err("no MCP config".into());
    };
    let (cmd, stdin) = agent::command(prompt, &setup.scene, mcp, resume, &setup.root);
    agent::AgentRun::start(cmd, stdin)
}
