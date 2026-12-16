//! The release check (decision 0700, `scripts/release-check.sh`): its changelog step refuses a
//! merged pull request the changelog does not mention, and its surface step lists what was
//! added, changed and removed. Both run here on a small git repository made for the test.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/release-check.sh")
        .canonicalize()
        .unwrap()
}

fn git(dir: &Path, args: &[&str]) {
    // A plain name and no address: the repository rules refuse anything that looks like one.
    let st = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=test",
            "-c",
            "user.email=none",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        st.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&st.stderr)
    );
}

fn commit(dir: &Path, subject: &str) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "--allow-empty", "-m", subject]);
}

/// Runs one step of the check in `dir`; returns (passed, output).
fn check(dir: &Path, only: &str) -> (bool, String) {
    let out = Command::new("sh")
        .current_dir(dir)
        .env("TMPDIR", dir)
        .arg(script())
        .args(["--only", only])
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

const CHANGELOG: &str = "# Changelog\n\n## [Unreleased]\n\n## [1.0.0] - 2026-01-01\n\n- first\n";

fn repo() -> engine_host::TempDir {
    let tmp = engine_host::temp_dir("release-check").unwrap();
    let d = tmp.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("Cargo.toml"), "[workspace.package]\nversion = \"1.0.0\"\n").unwrap();
    std::fs::write(d.join("CHANGELOG.md"), CHANGELOG).unwrap();
    std::fs::create_dir_all(d.join("docs/ai/reference")).unwrap();
    std::fs::write(
        d.join("docs/ai/reference/surface.txt"),
        "# header\nop keep: a\nop shape: a\nop gone: a\n",
    )
    .unwrap();
    commit(d, "first");
    git(d, &["tag", "v1.0.0"]);
    tmp
}

#[test]
fn changelog_must_cover_every_merged_pull_request() {
    let tmp = repo();
    let d = tmp.path();
    commit(d, "FOO-1: A new thing (#5)");
    commit(d, "Fix a typo in the docs (#6)");

    let (ok, out) = check(d, "changelog");
    assert!(!ok, "planted gaps must fail: {out}");
    assert!(
        out.contains("FOO-1: A new thing (#5)") && out.contains("typo"),
        "{out}"
    );

    // The package id covers the first, an Internal line the second.
    let log = CHANGELOG.replace(
        "## [Unreleased]\n",
        "## [Unreleased]\n\n- A new thing (FOO-1).\n\nInternal: #6.\n",
    );
    std::fs::write(d.join("CHANGELOG.md"), log).unwrap();
    let (ok, out) = check(d, "changelog");
    assert!(ok, "covered commits must pass: {out}");

    // Number 56 is not number 5, and a word inside another id does not count.
    commit(d, "BAR-1: Other (#56)");
    let (ok, out) = check(d, "changelog");
    assert!(!ok && out.contains("#56"), "{out}");
}

#[test]
fn surface_difference_lists_added_changed_removed() {
    let tmp = repo();
    let d = tmp.path();
    std::fs::write(
        d.join("docs/ai/reference/surface.txt"),
        "# header\nop keep: a\nop shape: b\nop fresh: a\n",
    )
    .unwrap();
    commit(d, "Change the surface (#7)");
    let (ok, out) = check(d, "surface");
    assert!(ok, "{out}");
    assert!(out.contains("added 1, changed 1, removed 1"), "{out}");
    assert!(out.contains("~ op shape: a  ->  op shape: b"), "{out}");
    assert!(out.contains("- op gone: a"), "{out}");
}
