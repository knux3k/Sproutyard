//! Replay files and ghost tracks (decision 0573, package NET-6).
//!
//! A replay file (`*.replay.json`, format `sproutyard.replay`) is a whole run in a few
//! kilobytes: the scene, the seed, the engine version, a content id, the input events and the
//! state hash the run ended in. Because the simulation is deterministic, playing the events
//! into a fresh world reaches that hash on any machine; a different hash means the build or
//! the content is not the one that recorded it, and the report says which.
//!
//! - `replay_record` runs a scene (optionally with an input file) and writes the replay.
//! - `replay_play` plays a replay headless and says whether the hash came back.
//! - The packaged game binary plays one in a window (`--replay <file>`) or, with `--headless`,
//!   checks it ([`verify_file`] is what both use).
//! - `ghost_save` writes what a recording `GhostTrack` kept; `ghost_check` reads a track file.
//!
//! Ownership: a [`ReplayFile`] owns its input events (one `Vec`); [`verify`] borrows the file
//! and a fresh `Sim` the caller made, and returns plain data.

use crate::{Agent, Op, codes, op, write_atomic};
use engine_core::ghost::{GhostRecordings, GhostTrack, Track};
use engine_core::scene::SceneId;
use engine_core::{Diagnostic, Errors, Sim};
use engine_input::InputEvent;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Format tag of a replay file.
pub const FORMAT: &str = "sproutyard.replay";
/// Largest replay file read (a recording of many hours stays far below it).
pub const MAX_BYTES: u64 = 16 * 1024 * 1024;
/// Most input events in one replay.
pub const MAX_EVENTS: usize = 400_000;

/// Stable error codes of this module.
pub mod errors {
    /// The file cannot be read or is not a version 1 replay.
    pub const FILE: &str = "replay.file";
    /// The replay needs more than the limits allow.
    pub const LIMIT: &str = "replay.limit";
}

/// A recorded run. `content` is `scene:<sha256 of the scene file>` for a run made from a
/// project and `package:<sha256 of game.package.json>` for a packaged game (that manifest
/// lists every file's own hash).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplayFile {
    pub format: String,
    pub version: u32,
    pub engine_version: String,
    pub content: String,
    /// The scene, relative to the project root (or the game folder when packaged).
    pub scene: String,
    pub seed: u64,
    /// Ticks the run lasted.
    pub ticks: u64,
    /// `state_hash` after the last tick.
    pub state_hash: String,
    pub inputs: Vec<InputEvent>,
}

/// What playing a replay found.
#[derive(Serialize, Debug, Clone, PartialEq, JsonSchema)]
pub struct Verdict {
    /// The state hash after the last tick equals the one in the file.
    pub verified: bool,
    pub tick: u64,
    pub state_hash: String,
    pub expected_hash: String,
    pub inputs: usize,
    /// Why a mismatch may be expected (another engine version, other content).
    pub notes: Vec<String>,
}

fn bad(code: &'static str, message: String, file: &str, fix: &str) -> Errors {
    Diagnostic::error(code, message).file(file).fix(fix).into()
}

/// `sha256` of `bytes` as lower-case hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

impl ReplayFile {
    /// Reads and checks a replay file (size, format, events). Never panics on any content.
    pub fn read(path: &Path, shown: &str) -> Result<Self, Errors> {
        let size = std::fs::metadata(path)
            .map_err(|e| {
                bad(
                    errors::FILE,
                    format!("cannot read {shown}: {e}"),
                    shown,
                    "name a *.replay.json file",
                )
            })?
            .len();
        if size > MAX_BYTES {
            return Err(bad(
                errors::LIMIT,
                format!("{shown} is {size} bytes, over the {MAX_BYTES} byte limit"),
                shown,
                "a replay this large was not made by the engine",
            ));
        }
        let text = std::fs::read_to_string(path).map_err(|e| {
            bad(
                errors::FILE,
                format!("cannot read {shown}: {e}"),
                shown,
                "name a *.replay.json file",
            )
        })?;
        let file: Self = serde_json::from_str(&text).map_err(|e| {
            bad(
                errors::FILE,
                format!("{shown} is not a replay file: {e}"),
                shown,
                "write one with the replay_record operation",
            )
        })?;
        if file.format != FORMAT || file.version != 1 {
            return Err(bad(
                errors::FILE,
                format!("{shown} is not a version 1 {FORMAT} file"),
                shown,
                "write one with the replay_record operation",
            ));
        }
        if file.inputs.len() > MAX_EVENTS {
            return Err(bad(
                errors::LIMIT,
                format!(
                    "{shown} has {} input events, over the {MAX_EVENTS} limit",
                    file.inputs.len()
                ),
                shown,
                "a replay this long was not made by the engine",
            ));
        }
        engine_input::check_events(&file.inputs).map_err(|e| e.with_file(shown))?;
        Ok(file)
    }

    /// The file's text.
    pub fn to_text(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }
}

/// Runs `ticks` ticks of `sim` (a freshly loaded world) with `inputs` queued, and returns the
/// state hash. The simulation is only given the same events a player would have caused.
pub fn run(sim: &mut Sim, inputs: &[InputEvent], ticks: u64) -> Result<String, Errors> {
    let start = sim.tick();
    // Feeding even an empty list adds the input queue to the world and so changes its hash:
    // a run that had no input must be played the same way.
    if !inputs.is_empty() {
        engine_input::feed(&mut sim.world, inputs)?;
    }
    let end = start.saturating_add(ticks);
    while sim.tick() < end {
        sim.step();
    }
    Ok(sim.state_hash())
}

/// Plays `file` into `sim` (a world freshly loaded from `file.scene` with `file.seed`) and
/// compares the hash. `content` is this machine's id of the same kind as the file's.
pub fn verify(sim: &mut Sim, file: &ReplayFile, content: &str) -> Result<Verdict, Errors> {
    let hash = run(sim, &file.inputs, file.ticks)?;
    let mut notes = Vec::new();
    if file.engine_version != env!("CARGO_PKG_VERSION") {
        notes.push(format!(
            "recorded by engine {}, played by {}",
            file.engine_version,
            env!("CARGO_PKG_VERSION")
        ));
    }
    if file.content != content {
        notes.push("the scene or game content is not the one that was recorded".into());
    }
    Ok(Verdict {
        verified: hash == file.state_hash,
        tick: sim.tick(),
        state_hash: hash,
        expected_hash: file.state_hash.clone(),
        inputs: file.inputs.len(),
        notes,
    })
}

/// Reads the replay at `path`, loads its scene from `scene_path` with the engine, and plays
/// it. `content_kind` is `scene` or `package`; `content_bytes` are the bytes that kind hashes.
pub fn verify_file(
    engine: &crate::Engine,
    path: &Path,
    scene_path: &Path,
    content_kind: &str,
    content_bytes: &[u8],
) -> Result<(ReplayFile, Verdict), Errors> {
    let shown = path.display().to_string();
    let file = ReplayFile::read(path, &shown)?;
    let mut sim = engine.load_file(scene_path, &file.scene, file.seed)?;
    let content = format!("{content_kind}:{}", sha256_hex(content_bytes));
    let verdict = verify(&mut sim, &file, &content)?;
    Ok((file, verdict))
}

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "replay_record",
            "Run a scene for `ticks` ticks (optionally with an input file to feed) and write a replay file: the scene, seed, engine version, content id, every input event and the final state hash. The file replays to the same hash on any machine.",
            true,
            record,
        ),
        op(
            "replay_play",
            "Play a replay file headless into a fresh world and report whether the state hash after the last tick equals the recorded one (`verified`), with notes when the engine version or content differs.",
            false,
            play,
        ),
        op(
            "ghost_save",
            "Write the track a recording `GhostTrack` entity kept in a live session to a *.ghost file (default: the component's `file`), so another entity's `GhostTrack` with mode `play` can race it.",
            true,
            ghost_save,
        ),
        op(
            "ghost_check",
            "Read a *.ghost track file and report its frames, length in seconds, first and last placement, or why it is refused.",
            false,
            ghost_check,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecordInput {
    /// Scene file, relative to the project root.
    pub scene: String,
    #[serde(default)]
    pub seed: u64,
    /// Ticks to run (1 to 10,000,000).
    pub ticks: u64,
    /// Scripted input or a recording to feed (`*.inputs.json`), relative to the project root.
    pub input: Option<String>,
    /// The replay file to write, e.g. `replays/lap1.replay.json`.
    pub path: String,
    /// Keep a snapshot every this many ticks in `<name>.replay.snapshots/` beside the file,
    /// so `replay_seek` can start near any tick (decision 0578). None by default.
    pub snapshot_every: Option<u64>,
    /// Most snapshots kept (default 64, at most 1,024); the oldest are thinned first.
    pub snapshot_max: Option<usize>,
    /// Most bytes all snapshots together keep (default 64 MiB, at most 1 GiB).
    pub snapshot_bytes: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
pub struct RecordOutput {
    pub path: String,
    pub ticks: u64,
    pub events: usize,
    pub state_hash: String,
    /// Snapshots kept beside the file, with `snapshot_every`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshots: Option<usize>,
}

fn record(agent: &mut Agent, input: RecordInput) -> Result<RecordOutput, Errors> {
    if !(1..=10_000_000).contains(&input.ticks) {
        return Err(bad(
            codes::BAD_INPUT,
            format!("ticks is {}; give 1 to 10000000", input.ticks),
            &input.scene,
            "record a shorter run",
        ));
    }
    let scene_path = agent.resolve(&input.scene)?;
    let scene_bytes = std::fs::read(&scene_path).map_err(|e| {
        bad(
            codes::NOT_FOUND,
            format!("cannot read {}: {e}", input.scene),
            &input.scene,
            "name a scene file",
        )
    })?;
    let mut sim = agent.load_sim(&input.scene, input.seed)?;
    crate::engine::feed(agent, &mut sim, input.input.as_deref(), &[])?;
    let mut snaps = snapshotter(agent, &input)?;
    while sim.tick() < input.ticks {
        sim.step();
        #[cfg(feature = "save")]
        if let Some(s) = snaps.as_mut() {
            s.after_step(&mut sim)?;
        }
    }
    let events = engine_input::recording(&sim.world).events;
    if events.len() > MAX_EVENTS {
        return Err(bad(
            errors::LIMIT,
            format!(
                "the run has {} input events, over the {MAX_EVENTS} limit",
                events.len()
            ),
            &input.path,
            "record a shorter run",
        ));
    }
    let file = ReplayFile {
        format: FORMAT.into(),
        version: 1,
        engine_version: env!("CARGO_PKG_VERSION").into(),
        content: format!("scene:{}", sha256_hex(&scene_bytes)),
        scene: input.scene,
        seed: input.seed,
        ticks: sim.tick(),
        state_hash: sim.state_hash(),
        inputs: events,
    };
    let path = agent.resolve(&input.path)?;
    write_atomic(&path, &input.path, file.to_text().as_bytes())?;
    let snapshots = match snaps.take() {
        #[cfg(feature = "save")]
        Some(s) => Some(s.finish(&file.state_hash)?.entries.len()),
        _ => None,
    };
    Ok(RecordOutput {
        path: input.path,
        ticks: file.ticks,
        events: file.inputs.len(),
        state_hash: file.state_hash,
        snapshots,
    })
}

#[cfg(feature = "save")]
type Snapshots = crate::replay_seek::Snapshotter;
/// Without the `save` feature there are no snapshots: this type has no values.
#[cfg(not(feature = "save"))]
enum Snapshots {}

/// The snapshot writer `snapshot_every` asks for.
fn snapshotter(agent: &Agent, input: &RecordInput) -> Result<Option<Snapshots>, Errors> {
    let Some(every) = input.snapshot_every else {
        return Ok(None);
    };
    #[cfg(feature = "save")]
    {
        use crate::replay_seek::{Snapshotter, bounds, folder_of};
        let b = bounds(every, input.snapshot_max, input.snapshot_bytes, &input.path)?;
        let dir = folder_of(&agent.resolve(&input.path)?);
        let shown = folder_of(Path::new(&input.path))
            .to_string_lossy()
            .replace('\\', "/");
        Snapshotter::new(agent.engine(), dir, shown, b).map(Some)
    }
    #[cfg(not(feature = "save"))]
    {
        let _ = (agent, every);
        Err(bad(
            codes::NOT_ENABLED,
            "snapshots need the engine's `save` feature".into(),
            &input.path,
            "record without snapshot_every, or build with the `save` feature",
        ))
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlayInput {
    /// The replay file, relative to the project root.
    pub path: String,
}

fn play(agent: &mut Agent, input: PlayInput) -> Result<Verdict, Errors> {
    let path = agent.resolve(&input.path)?;
    let file = ReplayFile::read(&path, &input.path)?;
    let scene_path = agent.resolve(&file.scene)?;
    let bytes = std::fs::read(&scene_path).unwrap_or_default();
    let (_, verdict) = verify_file(agent.engine(), &path, &scene_path, "scene", &bytes)?;
    Ok(verdict)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GhostSaveInput {
    pub session: String,
    /// Scene id of the recording entity (the one with a `GhostTrack` in mode `record`).
    pub entity: u64,
    /// Track file to write, relative to the project root (default: the component's `file`
    /// next to the session's scene).
    pub file: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct GhostSaveOutput {
    pub file: String,
    pub frames: usize,
    pub bytes: usize,
}

fn no_entity(id: u64, why: &str) -> Errors {
    Diagnostic::error(codes::NO_ENTITY, format!("entity {id} {why}"))
        .fix("give the scene id of an entity with a `GhostTrack` in mode `record`")
        .into()
}

fn ghost_save(agent: &mut Agent, input: GhostSaveInput) -> Result<GhostSaveOutput, Errors> {
    let (track, shown) = {
        let scene = crate::session::get_mut(agent, &input.session)?.scene.clone();
        let sim = agent.session_sim(&input.session)?;
        let mut q = sim.world.query::<(&SceneId, &GhostTrack)>();
        let (frame, file) = q
            .iter(&sim.world)
            .find(|(id, g)| id.0 == input.entity && g.mode == "record")
            .map(|(_, g)| (g.frame as usize, g.file.clone()))
            .ok_or_else(|| no_entity(input.entity, "has no `GhostTrack` in mode `record`"))?;
        let track = sim
            .world
            .get_resource::<GhostRecordings>()
            .and_then(|r| r.track(input.entity, frame))
            .ok_or_else(|| no_entity(input.entity, "has recorded nothing yet"))?;
        let shown = match input.file {
            Some(f) => f,
            None => {
                let dir = Path::new(&scene)
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_default();
                dir.join(file).to_string_lossy().replace('\\', "/")
            }
        };
        (track, shown)
    };
    let bytes = track.to_bytes();
    let path = agent.resolve(&shown)?;
    write_atomic(&path, &shown, &bytes)?;
    Ok(GhostSaveOutput {
        file: shown,
        frames: track.frames.len(),
        bytes: bytes.len(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GhostCheckInput {
    /// Track file, relative to the project root.
    pub file: String,
}

#[derive(Serialize, JsonSchema)]
pub struct GhostCheckOutput {
    pub frames: usize,
    /// Length at 60 ticks per second.
    pub seconds: f64,
    /// First and last translation in metres.
    pub first: Option<[f32; 3]>,
    pub last: Option<[f32; 3]>,
}

fn ghost_check(agent: &mut Agent, input: GhostCheckInput) -> Result<GhostCheckOutput, Errors> {
    let path = agent.resolve(&input.file)?;
    let track = Track::read(&path).map_err(|why| {
        bad(
            engine_core::ghost::codes::FILE,
            why,
            &input.file,
            "a track is written by ghost_save",
        )
    })?;
    Ok(GhostCheckOutput {
        frames: track.frames.len(),
        seconds: track.frames.len() as f64 / 60.0,
        first: track.frames.first().map(|p| p.translation()),
        last: track.frames.last().map(|p| p.translation()),
    })
}
