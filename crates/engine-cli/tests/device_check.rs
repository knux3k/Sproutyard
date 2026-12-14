//! PLT-4 (decision 0594): `sproutyard device-check` on a package folder writes one report and
//! exits 0 when every check passes. A listed file that is missing or changed in size fails the
//! file check and the exit code, and the report still names it.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_sproutyard");

/// A package folder holding the drift example as its entry, plus the manifest.
fn package(tag: &str, extra_listed: bool) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("sproutyard-device-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("scenes")).unwrap();
    let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/drift.scene.json");
    std::fs::copy(scene, dir.join("scenes/main.scene.json")).unwrap();
    let bytes = std::fs::metadata(dir.join("scenes/main.scene.json"))
        .unwrap()
        .len();
    let mut files =
        vec![serde_json::json!({ "path": "scenes/main.scene.json", "bytes": bytes, "sha256": "" })];
    if extra_listed {
        files.push(serde_json::json!({ "path": "gone.txt", "bytes": 3, "sha256": "" }));
    }
    let manifest = serde_json::json!({ "format": "marionette.package", "version": 1, "game": "drift",
        "target": "linux-x64", "entry": "scenes/main.scene.json", "files": files });
    std::fs::write(dir.join("game.package.json"), manifest.to_string()).unwrap();
    dir
}

fn check(dir: &Path) -> (bool, Value) {
    let out = dir.join("report.json");
    let status = Command::new(BIN)
        .args(["device-check", "--ticks", "120", "--out"])
        .arg(&out)
        .arg(dir)
        .status()
        .unwrap();
    let text = std::fs::read_to_string(&out).expect("the report file is written");
    (status.success(), serde_json::from_str(&text).unwrap())
}

fn named<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("no check {name}"))
}

#[test]
fn a_whole_package_passes_and_the_report_says_what_ran() {
    let dir = package("ok", false);
    let (ok, report) = check(&dir);
    assert!(ok, "{report}");
    assert_eq!(report["format"], "sproutyard.device-report");
    assert_eq!(report["passed"], true);
    for name in ["files", "run", "scenario", "stability"] {
        assert_eq!(named(&report, name)["passed"], true, "{name}: {report}");
    }
    // The drift example at seed 1 for 120 ticks has one hash, recorded for comparison.
    let run = &named(&report, "run")["detail"];
    assert_eq!(run["state_hash"], run["second_run"]);
    assert!(report["machine"]["os"].is_string());
    // Nothing about the person or the machine's name or the paths leaves the package.
    let text = report.to_string();
    assert!(!text.contains(&dir.display().to_string()), "{text}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_missing_listed_file_fails_the_check_and_the_exit_code() {
    let dir = package("missing", true);
    let (ok, report) = check(&dir);
    assert!(!ok);
    assert_eq!(report["passed"], false);
    let files = named(&report, "files");
    assert_eq!(files["passed"], false);
    assert_eq!(files["detail"]["first"][0], "gone.txt: missing");
    // The other checks still ran, so one report tells everything wrong at once.
    assert_eq!(named(&report, "run")["passed"], true);
    let _ = std::fs::remove_dir_all(dir);
}
