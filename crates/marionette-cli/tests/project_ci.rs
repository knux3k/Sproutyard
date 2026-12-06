//! Proof for `project_ci` (decision 0617): the checks it writes for a game repository pass on
//! both starter templates. Each game is made with `marionette make`, gets its workflow from
//! `project_ci`, and then the workflow's game step (`bash .github/marionette-ci.sh`) runs here
//! with the CLI under test as `MARIONETTE`. The workflow file itself is checked for the
//! pinned commit, both runners, the tag trigger and the package targets; GitHub runs it in a
//! game repository. A broken test must make the script fail.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

const REV: &str = "0123456789abcdef0123456789abcdef01234567";

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_marionette")
}

fn temp_root(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("marionette-ci-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn cli(dir: &Path, args: &[&str]) -> (bool, Value) {
    let out = Command::new(bin())
        .current_dir(dir)
        .arg("--json")
        .args(args)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let v = serde_json::from_str(text.trim()).unwrap_or(Value::Null);
    (out.status.success(), v)
}

/// Runs the game step of the workflow the way the workflow does.
fn run_script(dir: &Path) -> (bool, String) {
    let out = Command::new("bash")
        .current_dir(dir)
        .arg(".github/marionette-ci.sh")
        .env("MARIONETTE", bin())
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

#[test]
fn the_written_checks_pass_on_both_starter_templates() {
    let root = temp_root("starters");
    for template in ["maze", "platformer"] {
        let (ok, made) = cli(
            &root,
            &[
                "make",
                "a small game about collecting gems",
                "--template",
                template,
                "--path",
                template,
                "--yes",
            ],
        );
        assert!(ok, "{template}: make failed: {made}");
        let game = root.join(template);

        let (ok, out) = cli(
            &game,
            &["op", "project_ci", &format!(r#"{{"engine_rev":"{REV}"}}"#)],
        );
        assert!(ok, "{template}: {out}");
        let result = &out["result"];
        assert_eq!(result["own_binary"], false, "{template}");
        let written: Vec<&str> = result["written"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        for f in [
            ".github/workflows/marionette.yml",
            ".github/marionette-ci.sh",
            ".gitattributes",
            "stability/suite.json",
        ] {
            assert!(written.contains(&f), "{template}: {f} not in {written:?}");
        }

        let wf = std::fs::read_to_string(game.join(".github/workflows/marionette.yml")).unwrap();
        for needle in [
            &format!("MARIONETTE_REV: {REV}") as &str,
            "MARIONETTE_REPO: knux3k/marionette",
            "os: [ubuntu-latest, windows-latest]",
            "tags: [\"v*\"]",
            "if: startsWith(github.ref, 'refs/tags/v')",
            "- { target: linux-x64, os: ubuntu-latest, triple: x86_64-unknown-linux-gnu }",
            "- { target: windows-x64, os: windows-latest, triple: x86_64-pc-windows-msvc }",
            "run: bash .github/marionette-ci.sh",
            "mesa-vulkan-drivers",
            "Swatinem/rust-cache@v2",
            "package-sysroots.sh",
        ] {
            assert!(
                wf.contains(needle),
                "{template}: workflow lacks `{needle}`:\n{wf}"
            );
        }
        let bare = wf.replace("${{", "");
        assert!(!bare.contains("{{"), "{template}: a placeholder was left:\n{wf}");

        // The suite it wrote is one the stability runner accepts.
        let suite: Value =
            serde_json::from_str(&std::fs::read_to_string(game.join("stability/suite.json")).unwrap())
                .unwrap();
        assert_eq!(suite["modes"][0]["scene"], "scenes/main.scene.json", "{template}");

        // A second call keeps the suite (it may have been edited) and rewrites the workflow.
        let (ok, again) = cli(
            &game,
            &["op", "project_ci", &format!(r#"{{"engine_rev":"{REV}"}}"#)],
        );
        assert!(ok, "{template}: {again}");
        let kept = again["result"]["kept"].to_string();
        assert!(
            kept.contains("stability/suite.json") && kept.contains(".gitattributes"),
            "{template}: {again}"
        );

        if cfg!(windows) {
            // `bash` on a Windows machine may be another system's shell; the workflow runs the
            // script under Git's bash, and the Linux job here runs it for real.
            continue;
        }
        let (ok, log) = run_script(&game);
        assert!(ok, "{template}: the game checks failed:\n{log}");
        for step in ["== project_validate", "== test_run", "== stability (fast)"] {
            assert!(log.contains(step), "{template}: `{step}` did not run:\n{log}");
        }
        assert!(!log.contains("skipped"), "{template}: a step was skipped:\n{log}");

        // A test that no longer holds makes the checks fail and names the step.
        let test = game.join("tests/idle.test.json");
        let text = std::fs::read_to_string(&test).unwrap();
        let mut doc: Value = serde_json::from_str(&text).unwrap();
        let list = doc["assertions"].as_array_mut().unwrap();
        list.push(serde_json::json!({ "state_hash": "0".repeat(64) }));
        std::fs::write(&test, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
        let (ok, log) = run_script(&game);
        assert!(!ok, "{template}: a broken test passed:\n{log}");
        assert!(log.contains("FAILED: test_run"), "{template}:\n{log}");
        std::fs::write(&test, text).unwrap();
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_game_with_its_own_binary_is_pinned_by_its_lock_file() {
    let root = temp_root("own");
    std::fs::write(
        root.join("marionette.json"),
        r#"{"format":"marionette.project","name":"g","version":1}"#,
    )
    .unwrap();
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"g\"\n").unwrap();
    std::fs::write(
        root.join("Cargo.lock"),
        format!(
            "[[package]]\nname = \"marionette-cli\"\nversion = \"0.1.0\"\n\
             source = \"git+https://github.com/knux3k/marionette?rev=x#{REV}\"\n"
        ),
    )
    .unwrap();
    let (ok, out) = cli(&root, &["op", "project_ci", r#"{"targets":["steam-frame"]}"#]);
    assert!(ok, "{out}");
    assert_eq!(out["result"]["engine_rev"], REV);
    assert_eq!(out["result"]["own_binary"], true);
    let wf = std::fs::read_to_string(root.join(".github/workflows/marionette.yml")).unwrap();
    assert!(wf.contains("cargo run -q --release --locked --"), "{wf}");
    assert!(wf.contains("workspaces: . -> target"), "{wf}");
    assert!(wf.contains("triple: aarch64-unknown-linux-gnu"), "{wf}");
    assert!(!wf.contains("target: windows-x64"), "{wf}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn bad_input_is_refused_with_a_fix() {
    let root = temp_root("bad");
    let (ok, out) = cli(&root, &["op", "project_ci", "{}"]);
    assert!(!ok);
    assert!(out.to_string().contains("marionette.json"), "{out}");
    std::fs::write(
        root.join("marionette.json"),
        r#"{"format":"marionette.project","name":"g","version":1}"#,
    )
    .unwrap();
    for (input, word) in [
        ("{}", "engine_rev"),
        (r#"{"engine_rev":"abc"}"#, "40 lowercase hex"),
        (
            &format!(r#"{{"engine_rev":"{REV}","targets":["mac"]}}"#) as &str,
            "unknown package target",
        ),
        (
            &format!(r#"{{"engine_rev":"{REV}","engine_repo":"x"}}"#) as &str,
            "owner/name",
        ),
    ] {
        let (ok, out) = cli(&root, &["op", "project_ci", input]);
        assert!(!ok, "{input}: {out}");
        assert!(out.to_string().contains(word), "{input}: {out}");
    }
    assert!(!root.join(".github").exists(), "a refused call wrote files");
    let _ = std::fs::remove_dir_all(&root);
}
