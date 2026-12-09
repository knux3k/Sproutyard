//! Live sessions: a loaded world that stays in memory between calls (start, step, observe,
//! edit, step again). Sessions live as long as the agent process (the MCP server); the CLI
//! starts a fresh process per call, so from the CLI use `scene_run` or the `scene`+`ticks`
//! form of the observe operations instead.

use crate::{Agent, Op, codes, op, write_atomic};
use engine_core::{Diagnostic, Errors, Sim};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::time::Instant;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "session_start",
            "Load a scene into a live headless world (optionally pre-stepped). Returns the session id.",
            true,
            start,
        ),
        op(
            "session_step",
            "Advance a live session by `ticks` fixed ticks. Returns the state hash.",
            true,
            step,
        ),
        op("session_stop", "Discard a live session.", true, stop),
        op("session_list", "List live sessions.", false, list),
        op(
            "session_snapshot",
            "Keep a complete copy of a live session's state (including physics and input) under a name.",
            true,
            snapshot,
        ),
        op(
            "session_restore",
            "Return a live session to a snapshot taken with session_snapshot.",
            true,
            restore,
        ),
        op(
            "session_record_save",
            "Write every input action change of a live session so far as a replayable *.inputs.json file.",
            true,
            record_save,
        ),
        op(
            "session_save",
            "Write a live session's current world to a scene file (default: the file it was loaded from).",
            true,
            save,
        ),
    ]
}

#[derive(Serialize, JsonSchema, Clone)]
pub struct LogEntry {
    pub seq: usize,
    pub tick: u64,
    pub kind: String,
    pub message: String,
}

/// Wall-clock timings of simulation steps. Measured around the simulation, never read by it.
#[derive(Default, Clone, Copy)]
pub struct Stats {
    pub steps: u64,
    pub total_ms: f64,
    pub max_ms: f64,
    pub last_ms: f64,
    pub last_render_ms: Option<f64>,
}

pub struct Session {
    pub sim: Sim,
    pub snapshots: std::collections::BTreeMap<String, engine_core::SimSnapshot>,
    pub scene: String,
    pub seed: u64,
    /// The most recent log entries (at most `LOG_KEEP`; older ones are dropped so a
    /// long-lived session keeps steady memory, decision 0032).
    pub logs: std::collections::VecDeque<LogEntry>,
    /// Entries ever logged; the next entry's `seq`.
    pub logged: usize,
    pub stats: Stats,
    /// The world's scene kept indexed between edits (decision 0270). Dropped whenever anything
    /// but an edit reaches the session, since the world may then change.
    pub(crate) edits: Option<crate::edit::SessionEdits>,
    /// The world's entities by scene id for edits made in place (decision 0350). Dropped
    /// with `edits`, and whenever the world is built again.
    pub(crate) live: Option<engine_core::live_edit::LiveIds>,
    /// The renderer of this session's screenshots, kept between them like a window keeps its
    /// own, so an asset reload replaces GPU copies in place and a file that fails to reload
    /// keeps drawing the old version (decision 0540). Made at the first screenshot.
    pub(crate) view: Option<engine_render::Offscreen>,
    /// Files of the scene folder as last seen, for `assets_reload` without paths (decision
    /// 0540). The baseline is taken when the session starts.
    pub(crate) watch: Option<crate::assets_reload::AssetWatch>,
}

/// Log entries a session keeps after trimming.
pub const LOG_KEEP: usize = 1_000;

impl Session {
    pub fn log(&mut self, kind: &str, message: String) {
        let seq = self.logged;
        self.logged += 1;
        if self.logs.len() >= LOG_KEEP {
            self.logs.pop_front();
        }
        let tick = self.sim.tick();
        self.logs.push_back(LogEntry {
            seq,
            tick,
            kind: kind.into(),
            message,
        });
    }

    pub fn step(&mut self, ticks: u64) {
        for _ in 0..ticks {
            let t = Instant::now();
            self.sim.step();
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            self.stats.steps += 1;
            self.stats.total_ms += ms;
            self.stats.max_ms = self.stats.max_ms.max(ms);
            self.stats.last_ms = ms;
        }
    }
}

pub(crate) fn get_mut<'a>(agent: &'a mut Agent, id: &str) -> Result<&'a mut Session, Errors> {
    if !agent.sessions.contains_key(id) {
        return Err(no_session(agent, id));
    }
    let s = agent.sessions.get_mut(id).ok_or_else(Errors::default)?;
    debug_assert!(
        s.edits.as_ref().is_none_or(|e| !e.pending()),
        "pending session edits are loaded before anything else uses the session"
    );
    s.edits = None;
    s.live = None;
    Ok(s)
}

/// Removes session `id` and hands it over (the caller owns it from now on).
pub(crate) fn take(agent: &mut Agent, id: &str) -> Result<Session, Errors> {
    get_mut(agent, id)?;
    agent.sessions.remove(id).ok_or_else(|| no_session(agent, id))
}

/// `NO_SESSION` for `id`, listing the live sessions.
fn no_session(agent: &Agent, id: &str) -> Errors {
    let known: Vec<&str> = agent.sessions.keys().map(String::as_str).collect();
    Errors::from(
        Diagnostic::error(codes::NO_SESSION, format!("no live session `{id}`")).fix(if known.is_empty() {
            "start one with session_start".to_string()
        } else {
            format!("live sessions: {}", known.join(", "))
        }),
    )
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StartInput {
    pub scene: String,
    #[serde(default)]
    pub seed: u64,
    /// Ticks to simulate before returning (default 0).
    #[serde(default)]
    pub ticks: u64,
    /// Scripted input or a recording to replay (relative to the project root).
    pub input: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct StepOutput {
    pub session: String,
    pub tick: u64,
    pub state_hash: String,
}

fn start(agent: &mut Agent, input: StartInput) -> Result<StepOutput, Errors> {
    let mut sim = crate::project::load_sim(agent, &input.scene, input.seed)?;
    crate::engine::feed(agent, &mut sim, input.input.as_deref(), &[])?;
    let line = format!("loaded {} with seed {}", input.scene, input.seed);
    let id = insert(agent, &input.scene, input.seed, sim, line);
    let session = get_mut(agent, &id)?;
    session.step(input.ticks);
    Ok(StepOutput {
        tick: session.sim.tick(),
        state_hash: session.sim.state_hash(),
        session: id,
    })
}

/// Makes a live session of `sim`, loaded from `scene` (relative to the project root) with
/// `seed`, logs `line` as its start, and returns its id. The session owns `sim` from now on.
pub(crate) fn insert(agent: &mut Agent, scene: &str, seed: u64, sim: Sim, line: String) -> String {
    let dir = agent
        .resolve(scene)
        .ok()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_default();
    let id = format!("s{}", agent.next_session);
    agent.next_session += 1;
    let mut session = Session {
        sim,
        snapshots: Default::default(),
        scene: scene.into(),
        seed,
        logs: Default::default(),
        logged: 0,
        stats: Stats::default(),
        edits: None,
        live: None,
        view: None,
        watch: Some(crate::assets_reload::AssetWatch::new(dir)),
    };
    session.log("start", line);
    agent.sessions.insert(id.clone(), session); // the id is both the key and the answer
    id
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StepInput {
    pub session: String,
    pub ticks: u64,
    /// Input events to apply during these ticks (absolute tick numbers, not in the past).
    #[serde(default)]
    pub events: Vec<engine_input::InputEvent>,
}

fn step(agent: &mut Agent, input: StepInput) -> Result<StepOutput, Errors> {
    let s = get_mut(agent, &input.session)?;
    if !input.events.is_empty() {
        engine_input::feed(&mut s.sim.world, &input.events)?;
    }
    s.step(input.ticks);
    s.log("step", format!("stepped {} ticks", input.ticks));
    Ok(StepOutput {
        session: input.session,
        tick: s.sim.tick(),
        state_hash: s.sim.state_hash(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionInput {
    pub session: String,
}

#[derive(Serialize, JsonSchema)]
pub struct StopOutput {
    pub session: String,
    pub stopped: bool,
}

fn stop(agent: &mut Agent, input: SessionInput) -> Result<StopOutput, Errors> {
    get_mut(agent, &input.session)?;
    agent.sessions.remove(&input.session);
    Ok(StopOutput {
        session: input.session,
        stopped: true,
    })
}

#[derive(Serialize, JsonSchema)]
pub struct SessionInfo {
    pub session: String,
    pub scene: String,
    pub seed: u64,
    pub tick: u64,
}

#[derive(Serialize, JsonSchema)]
pub struct ListOutput {
    pub sessions: Vec<SessionInfo>,
}

fn list(agent: &mut Agent, _: crate::project::Empty) -> Result<ListOutput, Errors> {
    Ok(ListOutput {
        sessions: agent
            .sessions
            .iter()
            .map(|(id, s)| SessionInfo {
                session: id.clone(),
                scene: s.scene.clone(),
                seed: s.seed,
                tick: s.sim.tick(),
            })
            .collect(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveInput {
    pub session: String,
    /// Scene file to write (default: the file the session was loaded from).
    pub scene: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct SaveOutput {
    pub session: String,
    pub scene: String,
    pub tick: u64,
}

fn save(agent: &mut Agent, input: SaveInput) -> Result<SaveOutput, Errors> {
    let s = get_mut(agent, &input.session)?;
    let scene = input.scene.clone().unwrap_or_else(|| s.scene.clone());
    let text = s.sim.snapshot().to_text();
    let tick = s.sim.tick();
    s.log("save", format!("saved tick {tick} to {scene}"));
    let path = agent.resolve(&scene)?;
    write_atomic(&path, &scene, text.as_bytes())?;
    Ok(SaveOutput {
        session: input.session,
        scene,
        tick,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SnapshotInput {
    pub session: String,
    /// Name to store it under (default: `t<tick>`).
    pub name: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct SnapshotOutput {
    pub session: String,
    pub snapshot: String,
    pub tick: u64,
    pub state_hash: String,
    /// `state_hash` without the tick counter: equal for worlds reached in different numbers
    /// of ticks (decision 0354).
    pub content_hash: String,
}

fn snapshot(agent: &mut Agent, input: SnapshotInput) -> Result<SnapshotOutput, Errors> {
    let s = get_mut(agent, &input.session)?;
    let snap = s.sim.save_state();
    let name = input.name.unwrap_or_else(|| format!("t{}", snap.tick));
    let tick = snap.tick;
    s.snapshots.insert(name.clone(), snap);
    s.log("snapshot", format!("saved snapshot {name} at tick {tick}"));
    let (state_hash, content_hash) = s.sim.hashes();
    Ok(SnapshotOutput {
        session: input.session,
        snapshot: name,
        tick,
        state_hash,
        content_hash,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RestoreInput {
    pub session: String,
    pub snapshot: String,
}

fn restore(agent: &mut Agent, input: RestoreInput) -> Result<StepOutput, Errors> {
    let s = get_mut(agent, &input.session)?;
    let Some(snap) = s.snapshots.get(&input.snapshot).cloned() else {
        let names: Vec<String> = s.snapshots.keys().cloned().collect();
        return Err(
            Diagnostic::error(codes::NOT_FOUND, format!("no snapshot `{}`", input.snapshot))
                .fix(format!("snapshots: {}", names.join(", ")))
                .into(),
        );
    };
    s.sim.restore(&snap)?;
    s.log(
        "restore",
        format!("restored snapshot {} (tick {})", input.snapshot, snap.tick),
    );
    Ok(StepOutput {
        session: input.session,
        tick: s.sim.tick(),
        state_hash: s.sim.state_hash(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecordSaveInput {
    pub session: String,
    /// Output file, e.g. `tests/walk.inputs.json`.
    pub path: String,
}

#[derive(Serialize, JsonSchema)]
pub struct RecordSaveOutput {
    pub path: String,
    pub events: usize,
}

fn record_save(agent: &mut Agent, input: RecordSaveInput) -> Result<RecordSaveOutput, Errors> {
    let file = {
        let s = get_mut(agent, &input.session)?;
        engine_input::recording(&s.sim.world)
    };
    let path = agent.resolve(&input.path)?;
    write_atomic(&path, &input.path, file.to_text().as_bytes())?;
    Ok(RecordSaveOutput {
        path: input.path,
        events: file.events.len(),
    })
}
