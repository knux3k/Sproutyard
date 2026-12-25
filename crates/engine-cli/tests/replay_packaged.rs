//! A replay plays from the packaged binary (decision 0573, package NET-6): the test's own CLI
//! binary stands in for the packaged one, as in the settings smoke test (the build itself is
//! covered by the `package` workflow).

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_sproutyard");

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-replay-pkg-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A package folder: the binary, a manifest and one scene with its input file.
fn package(tag: &str) -> (PathBuf, PathBuf) {
    let dir = scratch(tag);
    let bin = dir.join(Path::new(BIN).file_name().unwrap());
    std::fs::copy(BIN, &bin).unwrap();
    for f in [
        "playground2d.scene.json",
        "playground2d.inputs.json",
        "playground2d.actions.json",
    ] {
        std::fs::copy(examples().join(f), dir.join(f)).unwrap();
    }
    let manifest = json!({ "format": "marionette.package", "game": "replay-test",
        "title": "Replay test", "entry": "playground2d.scene.json", "window": "320x180" });
    std::fs::write(dir.join("game.package.json"), manifest.to_string()).unwrap();
    (dir, bin)
}

fn run(bin: &Path, dir: &Path, args: &[&str]) -> Output {
    Command::new(bin)
        .current_dir(dir)
        .env("SPROUTYARD_RUN_ROOT", dir.join("runs"))
        .args(args)
        .output()
        .unwrap()
}

fn line(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "{e}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

#[test]
fn a_recorded_run_replays_to_the_same_hash_from_the_packaged_binary() {
    let (dir, bin) = package("same");
    // Record with the tool, as a maker would (project root = the game folder).
    let input = json!({ "scene": "playground2d.scene.json", "seed": 4, "ticks": 500,
        "input": "playground2d.inputs.json", "path": "lap.replay.json" });
    let rec = run(&bin, &dir, &["--json", "op", "replay_record", &input.to_string()]);
    let rec = line(&rec);
    let expected = rec["result"]["state_hash"].as_str().unwrap().to_string();
    // The packaged game (started with a replay) reaches the same hash.
    let out = run(&bin, &dir, &["--replay", "lap.replay.json", "--headless"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    let v = line(&out);
    assert_eq!(v["verified"], true, "{v}");
    assert_eq!(v["state_hash"], expected.as_str());
    assert_eq!(v["tick"], 500);
    // A replay that was edited does not verify, and the exit code says so.
    let text = std::fs::read_to_string(dir.join("lap.replay.json")).unwrap();
    let mut file: Value = serde_json::from_str(&text).unwrap();
    file["seed"] = json!(5);
    std::fs::write(dir.join("edited.replay.json"), file.to_string()).unwrap();
    let out = run(&bin, &dir, &["--replay", "edited.replay.json", "--headless"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(line(&out)["verified"], false);
    // A file that is no replay is refused with a message, not a crash.
    std::fs::write(dir.join("junk.replay.json"), "{ nope").unwrap();
    let out = run(&bin, &dir, &["--replay", "junk.replay.json", "--headless"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(line(&out)["error"].as_str().unwrap().contains("replay.file"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--replay` names the file as the player typed it, from the folder they are in: it is read
/// from there, not from the game folder the packaged game moves into.
#[test]
fn a_replay_named_from_another_folder_is_found() {
    let (dir, bin) = package("elsewhere");
    let input = json!({ "scene": "playground2d.scene.json", "seed": 4, "ticks": 60,
        "input": "playground2d.inputs.json", "path": "lap.replay.json" });
    let rec = line(&run(
        &bin,
        &dir,
        &["--json", "op", "replay_record", &input.to_string()],
    ));
    assert!(rec["result"]["state_hash"].is_string(), "{rec}");
    let other = engine_host::temp_dir("replay-elsewhere").unwrap();
    std::fs::rename(dir.join("lap.replay.json"), other.path().join("mine.replay.json")).unwrap();
    let out = run(
        &bin,
        other.path(),
        &["--replay", "mine.replay.json", "--headless"],
    );
    let v = line(&out);
    assert_eq!(v["verified"], true, "{v}");
    let _ = std::fs::remove_dir_all(&dir);
}
