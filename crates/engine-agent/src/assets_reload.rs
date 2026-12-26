//! Asset hot reload for live sessions and windowed runs (decision 0540).
//!
//! [`AssetWatch`] finds files under the scene folder that changed on disk (size or modified
//! time). [`reload`] checks each changed file by decoding it where a decoder is cheap to call
//! (images, models, sounds), drops the ones that fail (the old version stays in use) and hands
//! the rest to [`Sim::reload_assets`]: modules re-read rigs, colliders, fonts and action maps,
//! and hosts (a session's kept renderer, the window's renderer and sound player) follow the
//! batch at their next frame. The state hash does not change for images, sounds and shaders;
//! a model with a collider, a rig, a font or an action map changes what later ticks compute,
//! as an edit would.
//!
//! Ownership: the watch owns one small record per file (path, size, time), at most
//! [`WATCH_FILES`]; nothing it reads is kept.

use crate::{Agent, Op, op};
use engine_core::reload::{AssetChanges, MAX_PATHS};
use engine_core::{Diagnostic, Errors, Sim};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

/// Files a watch follows at most; past it the rest are not looked at (reported as `capped`).
pub const WATCH_FILES: usize = 20_000;
/// Names listed in an operation's output at most (the counts are always complete).
const LIST: usize = 20;

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "assets_reload",
        "Re-read changed asset files of a live session (images, models with skins and clips, sounds, fonts, action maps, .wgsl shaders) and replace every copy in use: GPU textures and meshes, colliders built from a model, animation rigs. `paths` (relative to the scene) or, when omitted, every file under the scene folder that changed on disk. World state is kept; a file that fails keeps its old version and is listed in `failed`.",
        true,
        reload_op,
    )]
}

/// Size and modified time of one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

/// Files under a scene folder and how they looked when last seen.
pub struct AssetWatch {
    dir: PathBuf,
    seen: BTreeMap<String, Stamp>,
    /// The last scan stopped at [`WATCH_FILES`].
    pub capped: bool,
}

impl AssetWatch {
    /// Watches `dir`, taking its files as they are now as the baseline. A baseline by scan,
    /// not by time: a copy can keep its source's modified time (Windows does), so a time
    /// alone would miss a file copied over another.
    pub fn new(dir: PathBuf) -> Self {
        let mut w = Self {
            dir,
            seen: BTreeMap::new(),
            capped: false,
        };
        w.changed();
        w
    }

    /// Files (relative, `/` separators, sorted) whose size or time differs from the last
    /// scan, plus files that are new since then. Scene files, scripts, job sources and
    /// recordings are left out: they have their own reloads.
    pub fn changed(&mut self) -> Vec<String> {
        let mut now = BTreeMap::new();
        self.capped = !scan(&self.dir, &self.dir, &mut now);
        let mut changed = Vec::new();
        for (path, stamp) in &now {
            if self.seen.get(path) != Some(stamp) {
                changed.push(path.clone());
            }
        }
        self.seen = now;
        changed
    }
}

/// Adds the files under `dir` to `out`; false when [`WATCH_FILES`] was reached.
fn scan(root: &Path, dir: &Path, out: &mut BTreeMap<String, Stamp>) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return true;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "target" || name == "node_modules" {
            continue;
        }
        let Ok(meta) = e.metadata() else {
            continue;
        };
        let path = e.path();
        if meta.is_dir() {
            if !scan(root, &path, out) {
                return false;
            }
            continue;
        }
        if !is_asset(&name) {
            continue;
        }
        if out.len() >= WATCH_FILES {
            return false;
        }
        if let Ok(rel) = path.strip_prefix(root) {
            out.insert(
                rel.to_string_lossy().replace('\\', "/"),
                Stamp {
                    len: meta.len(),
                    modified: meta.modified().ok(),
                },
            );
        }
    }
    true
}

/// Not a scene, script, job source, recording or test file (those reload another way).
fn is_asset(name: &str) -> bool {
    const OTHER: [&str; 8] = [
        ".scene.json",
        ".inputs.json",
        ".test.json",
        ".ops.json",
        ".ts",
        ".js",
        ".md",
        ".tmp",
    ];
    !OTHER.iter().any(|s| name.ends_with(s))
}

/// What one reload did.
#[derive(Debug, Default)]
pub struct Reloaded {
    /// Files handed on (relative to the scene).
    pub reloaded: Vec<String>,
    /// One diagnostic per file that failed; its old version stays in use.
    pub failed: Vec<Diagnostic>,
}

/// Checks `paths` (relative to the scene folder) and reloads the good ones in `sim`.
pub fn reload(sim: &mut Sim, dir: &Path, paths: Vec<String>) -> Reloaded {
    let changes = AssetChanges::new(paths);
    let mut out = Reloaded::default();
    let mut good = Vec::with_capacity(changes.paths.len());
    for path in changes.paths {
        match check(dir, &path) {
            Ok(()) => good.push(path),
            Err(msg) => out.failed.push(
                Diagnostic::error(crate::codes::ASSET_RELOAD, msg)
                    .file(&path)
                    .fix("fix the file and reload again; the old version stays in use"),
            ),
        }
    }
    let good = AssetChanges::new(good);
    out.failed.extend(sim.reload_assets(&good));
    out.reloaded = good.paths;
    out
}

/// Decodes `path` when it is a kind with a decoder here: a file that cannot be read or
/// decoded is refused before anything replaces the old version.
fn check(dir: &Path, path: &str) -> Result<(), String> {
    let file = dir.join(path);
    if !file.is_file() {
        return Err(format!("{path} does not exist"));
    }
    let lower = path.to_ascii_lowercase();
    // A material map (decision 0795) is checked whole: a broken one keeps the old in use.
    if lower.ends_with(engine_assets::material_map::SUFFIX) {
        return engine_assets::material_map::MaterialMap::load(path, dir)
            .map(|_| ())
            .map_err(|e| e.to_string());
    }
    let ext = lower.rsplit_once('.').map_or("", |(_, e)| e);
    match ext {
        "png" | "jpg" | "jpeg" | "webp" | "ktx2" => engine_assets::load_image(path, dir).map(|_| ()),
        "hdr" | "exr" => engine_assets::load_hdr_image(path, dir).map(|_| ()),
        "glb" | "gltf" => engine_assets::load_gltf(&file).map(|_| ()),
        // A STEP file is converted to check it (decision 0790); the model cache keeps the
        // result, so the reload that follows reads it instead of converting again (0793).
        "step" | "stp" => engine_assets::load_model(path, dir).map(|_| ()),
        #[cfg(feature = "audio")]
        "wav" | "ogg" | "mp3" | "flac" => engine_audio::load_sound(path, dir).map(|_| ()),
        _ => Ok(()),
    }
}

/// The watch option of `sproutyard run` and `sproutyard edit` (decision 0540): looks at the
/// scene folder about once a second and reloads what changed. Not offered in packaged games.
pub struct LiveWatch {
    watch: AssetWatch,
    dir: PathBuf,
    next: Instant,
}

/// Time between two looks at the scene folder.
const LOOK_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

impl LiveWatch {
    /// Watches the folder of the scene file `scene`; files changed from now on reload.
    pub fn new(scene: &Path) -> Self {
        let dir = scene.parent().map(Path::to_path_buf).unwrap_or_default();
        Self {
            watch: AssetWatch::new(dir.clone()),
            dir,
            next: Instant::now() + LOOK_EVERY,
        }
    }

    /// Reloads changed files when a second has passed since the last look. Returns a line
    /// per reloaded batch and per failed file, for the run's problem list.
    pub fn poll(&mut self, sim: &mut Sim) -> Vec<String> {
        let now = Instant::now();
        if now < self.next {
            return Vec::new();
        }
        self.next = now + LOOK_EVERY;
        let changed = self.watch.changed();
        if changed.is_empty() {
            return Vec::new();
        }
        let done = reload(sim, &self.dir, changed);
        done.failed.iter().map(|d| d.to_string()).collect()
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReloadInput {
    pub session: String,
    /// Files relative to the scene file, reloaded even when unchanged. Omitted or empty:
    /// every file under the scene's folder that changed on disk since the session started
    /// or the last reload without paths.
    #[serde(default)]
    pub paths: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct ReloadOutput {
    pub session: String,
    /// Files reloaded (the first 20; `reloaded_count` has them all).
    pub reloaded: Vec<String>,
    pub reloaded_count: usize,
    /// Files that failed, the old version kept (the first 20; `failed_count` has them all).
    #[schemars(with = "Vec<serde_json::Value>")]
    pub failed: Vec<Diagnostic>,
    pub failed_count: usize,
    /// The scan of the scene folder stopped at 20,000 files.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub capped: bool,
    /// Wall-clock time of the reload in milliseconds (scan, decode checks, module reloads).
    pub ms: f64,
    pub tick: u64,
    pub state_hash: String,
}

fn reload_op(agent: &mut Agent, input: ReloadInput) -> Result<ReloadOutput, Errors> {
    if input.paths.len() > MAX_PATHS {
        return Err(Diagnostic::error(
            crate::codes::BAD_INPUT,
            format!("{} paths; at most {MAX_PATHS} in one reload", input.paths.len()),
        )
        .fix("split the list, or omit `paths` to reload what changed on disk")
        .into());
    }
    let scene = crate::session::get_mut(agent, &input.session)?.scene.clone();
    let dir = agent
        .resolve(&scene)?
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let s = crate::session::get_mut(agent, &input.session)?;
    let t = Instant::now();
    let mut capped = false;
    let paths = if input.paths.is_empty() {
        let watch = s.watch.get_or_insert_with(|| AssetWatch::new(dir.clone()));
        let changed = watch.changed();
        capped = watch.capped;
        changed
    } else {
        input.paths
    };
    let mut done = reload(&mut s.sim, &dir, paths);
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    s.log(
        "assets_reload",
        format!(
            "reloaded {} files in {ms:.2} ms; {} failed",
            done.reloaded.len(),
            done.failed.len()
        ),
    );
    let (reloaded_count, failed_count) = (done.reloaded.len(), done.failed.len());
    done.reloaded.truncate(LIST);
    done.failed.truncate(LIST);
    Ok(ReloadOutput {
        session: input.session,
        reloaded: done.reloaded,
        reloaded_count,
        failed: done.failed,
        failed_count,
        capped,
        ms: (ms * 1000.0).round() / 1000.0,
        tick: s.sim.tick(),
        state_hash: s.sim.state_hash(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_and_scenes_are_not_assets() {
        assert!(is_asset("a.png") && is_asset("m.glb") && is_asset("map.actions.json"));
        assert!(!is_asset("a.scene.json") && !is_asset("s.ts") && !is_asset("r.inputs.json"));
    }

    #[test]
    fn a_watch_sees_new_and_changed_files() {
        let dir = engine_host::temp_dir("asset-watch").unwrap();
        let path = dir.path().join("a.png");
        std::fs::write(&path, b"one").unwrap();
        let mut w = AssetWatch::new(dir.path().to_path_buf());
        assert!(w.changed().is_empty(), "the baseline is the folder at the start");
        std::fs::write(&path, b"three").unwrap();
        assert_eq!(w.changed(), vec!["a.png".to_string()]);
        // A copy may keep an old modified time: the new size still shows it, and a new file
        // shows whatever its time.
        std::fs::write(dir.path().join("b.png"), b"new").unwrap();
        assert_eq!(w.changed(), vec!["b.png".to_string()]);
        std::fs::write(dir.path().join("x.scene.json"), b"{}").unwrap();
        assert!(w.changed().is_empty(), "scene files reload another way");
    }
}
