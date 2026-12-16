//! Packages played by an app on a phone, tablet or standalone headset (decision 0592,
//! roadmap PLT-3). The app (crate `engine-android`) unpacks the package's files into a folder
//! it owns and calls [`play`] with the event loop its activity made; from there on it is the
//! desktop packaged player's code: the same pack, settings, saves, bindings and crash folders.
//!
//! A device check: when the data folder holds [`CHECK_FILE`], the app runs the entry scene
//! headless for its ticks (the hash a desktop gets for the same scene, seed and ticks), then
//! plays the same ticks in the window, and writes both runs' numbers to [`CHECK_RESULT`]. An
//! emulator in CI and the owner's device session read that file.
//!
//! Ownership: everything here borrows the caller's paths and engine; the event loop moves into
//! the window run, which drops it when the window closes.

use crate::packaged::{self, Place};
use engine_agent::{Agent, Engine};
use serde_json::{Value, json};
use std::path::Path;

/// A device check request in the data folder: `{"ticks": n}` (default 600). Removed before
/// the check starts, so a check that crashes is not run again at the next start.
pub const CHECK_FILE: &str = "check.json";
/// What a device check wrote: `{"ok", "headless_hash", "ticks", "windowed": {...}}`.
pub const CHECK_RESULT: &str = "check-result.json";
/// The phase of a running device check, `{"phase": "headless"}` then `"window"`: a check
/// script waits for the window phase before it sends the app away and back.
pub const CHECK_PHASE: &str = "check-phase.json";
/// Ticks of a check without a number.
const CHECK_TICKS: u64 = 600;

/// Plays the package in `dir` (its `game.package.json`, `game.pack` and face files) with the
/// player's files in `data`, on `event_loop`, until the window closes. Runs a device check
/// first when one was asked for. The caller has set the runs root (an app has no temp folder).
pub fn play(
    engine: &Engine,
    dir: &Path,
    data: &Path,
    event_loop: engine_render::window::EventLoop<()>,
) -> Result<(), String> {
    engine_host::init();
    let _ = engine_host::run_dir();
    packaged::mount(dir)?;
    let game =
        packaged::read(dir).ok_or_else(|| format!("no {} in {}", packaged::MANIFEST, dir.display()))?;
    // Scene paths are relative to the package folder.
    std::env::set_current_dir(dir).map_err(|e| format!("cannot enter {}: {e}", dir.display()))?;
    let check = take_check(data);
    let headless = match check {
        Some(ticks) => {
            write_phase(data, "headless");
            let hash = headless_hash(engine, dir, &game_entry(dir)?, ticks);
            write_phase(data, "window");
            Some(hash)
        }
        None => None,
    };
    let place = Place {
        data: Some(data.to_path_buf()),
        event_loop: Some(event_loop),
        ticks: check,
    };
    let (code, run) = packaged::play_at(engine, &game, place);
    if let (Some(ticks), Some(headless)) = (check, headless) {
        let result = check_result(ticks, headless, &run);
        let text = serde_json::to_string_pretty(&result).unwrap_or_default();
        std::fs::write(data.join(CHECK_RESULT), text + "\n")
            .map_err(|e| format!("cannot write {CHECK_RESULT}: {e}"))?;
    }
    engine_host::shutdown();
    if code == std::process::ExitCode::SUCCESS {
        Ok(())
    } else {
        Err("the game stopped on an error (see its crash folder)".into())
    }
}

/// Notes the check's phase for a script reading the app's folder; a failed write only leaves
/// the script waiting on its own time limit.
fn write_phase(data: &Path, phase: &str) {
    let _ = std::fs::write(data.join(CHECK_PHASE), json!({ "phase": phase }).to_string());
}

/// The ticks of a device check asked for in `data`, removing the request; `None` without one.
pub fn take_check(data: &Path) -> Option<u64> {
    let path = data.join(CHECK_FILE);
    let text = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    Some(v["ticks"].as_u64().unwrap_or(CHECK_TICKS).clamp(1, 100_000))
}

/// The entry scene the manifest in `dir` names.
fn game_entry(dir: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(dir.join(packaged::MANIFEST)).map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    v["entry"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "the manifest names no entry scene".into())
}

/// The entry scene run headless as `sproutyard run <entry> --headless --ticks <n> --seed 0`
/// runs it (the `scene_run` operation): its state hash, or the error as text.
pub fn headless_hash(engine: &Engine, dir: &Path, entry: &str, ticks: u64) -> Result<String, String> {
    let mut agent = Agent::with_engine(dir, true, engine.clone()); // the agent keeps its own engine handle
    let v = agent
        .call("scene_run", json!({ "scene": entry, "seed": 0, "ticks": ticks }))
        .map_err(|e| e.to_string())?;
    v["state_hash"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "scene_run gave no state hash".into())
}

/// The JSON a device check writes.
/// `windowed` is the window run's numbers, or the error that ended it (it goes into the file:
/// an app has no console to print it on).
fn check_result(ticks: u64, headless: Result<String, String>, windowed: &Result<Value, String>) -> Value {
    let (hash, error) = match headless {
        Ok(h) => (Some(h), None),
        Err(e) => (None, Some(e)),
    };
    json!({
        "ok": hash.is_some() && windowed.is_ok(),
        "ticks": ticks,
        "headless_hash": hash,
        "headless_error": error,
        "windowed_error": windowed.as_ref().err(),
        "windowed": windowed.as_ref().ok().map(|w| json!({
            "ticks": w["ticks"],
            "state_hash": w["state_hash"],
            "frames": w["frames"],
            "problems": w["problems"],
        })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_request_is_read_once() {
        let tmp = engine_host::temp_dir("phone-check").unwrap();
        assert_eq!(take_check(tmp.path()), None);
        std::fs::write(tmp.path().join(CHECK_FILE), r#"{"ticks": 120}"#).unwrap();
        assert_eq!(take_check(tmp.path()), Some(120));
        assert_eq!(take_check(tmp.path()), None, "removed once read");
        std::fs::write(tmp.path().join(CHECK_FILE), "not json").unwrap();
        assert_eq!(take_check(tmp.path()), Some(CHECK_TICKS));
    }

    /// The headless half of a device check is the desktop's `scene_run` on the package: the
    /// drift example gives the hash CLAUDE.md pins for 1000 ticks at seed 1, so seed 0 here
    /// only has to equal a second run.
    #[test]
    fn the_headless_check_hash_is_the_scene_run_hash() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let engine = Engine::standard();
        let a = headless_hash(&engine, &root, "examples/drift.scene.json", 30).unwrap();
        let b = headless_hash(&engine, &root, "examples/drift.scene.json", 30).unwrap();
        assert_eq!(a, b);
        let r = check_result(30, Ok(a.clone()), &Err("no window".into()));
        assert_eq!(r["headless_hash"], json!(a));
        assert_eq!(r["ok"], json!(false), "no windowed run");
        assert_eq!(r["windowed_error"], json!("no window"));
    }
}
