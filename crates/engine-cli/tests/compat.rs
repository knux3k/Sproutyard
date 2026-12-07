//! The compatibility promise (decision 0695, `docs/ai/COMPATIBILITY.md`): the surface file
//! refuses a rename until a migration row covers it, and every migration row has a
//! changelog line.

use std::path::{Path, PathBuf};
use std::process::Command;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(repo().join(rel))
        .unwrap_or_else(|e| panic!("{rel}: {e}"))
        .replace("\r\n", "\n")
}

/// Runs `sproutyard docs --out <dir>/reference` from the repository root.
fn docs(dir: &Path) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_sproutyard"))
        .current_dir(repo())
        .args(["docs", "--json", "--out"])
        .arg(dir.join("reference"))
        .output()
        .unwrap();
    // A process that dies before it prints (a crash, an argument error) leaves stdout empty,
    // so the exit status and stderr go into the message too.
    (
        out.status.success(),
        format!(
            "{} [{}] stderr: {}",
            String::from_utf8_lossy(&out.stdout),
            out.status,
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

#[test]
fn a_planted_rename_is_refused_until_a_migration_row_is_added() {
    let dir = std::env::temp_dir().join(format!("sproutyard-compat-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("reference")).unwrap();
    // The committed surface with `Transform` spelled the old way: to the docs command this
    // is exactly the code renaming `Transfrom` to `Transform`.
    // Start from a freshly generated surface, so a merely stale committed file fails only
    // `generated_reference_docs_are_current`, not this test.
    let (ok, out) = docs(&dir);
    assert!(ok, "{out}");
    let surface = std::fs::read_to_string(dir.join("reference/surface.txt"))
        .unwrap()
        .replace("\r\n", "\n");
    assert!(surface.contains("\ncomponent Transform: fields\n"));
    let planted = surface.replace("component Transform", "component Transfrom");
    std::fs::write(dir.join("reference/surface.txt"), &planted).unwrap();

    let (ok, out) = docs(&dir);
    assert!(!ok, "a rename must be refused: {out}");
    assert!(out.contains("docs.surface_break"), "{out}");
    assert!(out.contains("`component Transfrom` is gone"), "{out}");
    // Nothing was written over the old surface.
    assert_eq!(
        std::fs::read_to_string(dir.join("reference/surface.txt")).unwrap(),
        planted
    );

    std::fs::write(
        dir.join("MIGRATIONS.md"),
        "| Entry | Version | Change | What a game does |\n| --- | --- | --- | --- |\n\
         | `component Transfrom` | 0.2.0 | renamed to `Transform` | rename it in scenes |\n",
    )
    .unwrap();
    let (ok, out) = docs(&dir);
    assert!(ok, "a migration row must allow it: {out}");
    assert_eq!(
        std::fs::read_to_string(dir.join("reference/surface.txt"))
            .unwrap()
            .replace("\r\n", "\n"),
        surface
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn every_migration_row_names_a_changelog_line() {
    let table = read("docs/ai/MIGRATIONS.md");
    let changelog = read("CHANGELOG.md");
    let missing: Vec<&str> = engine_agent::docs::migration_rows(&table)
        .into_iter()
        .filter(|entry| {
            // `component Foo.bar` must be named in the changelog as `Foo.bar` at least.
            let name = entry.split_once(' ').map_or(*entry, |(_, n)| n);
            !changelog.contains(name)
        })
        .collect();
    assert!(
        missing.is_empty(),
        "MIGRATIONS.md rows without a CHANGELOG.md line: {missing:?}"
    );
}

#[test]
fn the_promise_is_linked_from_start_here_and_the_roadmap() {
    assert!(read("docs/ai/START-HERE.md").contains("](COMPATIBILITY.md)"));
    let roadmap = read("docs/ai/ROADMAP.md");
    let take = roadmap
        .split("## Take a package")
        .nth(1)
        .and_then(|s| s.split("\n## ").next())
        .unwrap();
    assert!(
        take.contains("COMPATIBILITY.md"),
        "Take a package must name the promise"
    );
}

#[test]
fn experimental_items_are_marked_everywhere() {
    let surface = read("docs/ai/reference/surface.txt");
    let ops = read("docs/ai/reference/operations.md");
    for key in engine_core::compat::EXPERIMENTAL {
        assert!(
            surface
                .lines()
                .any(|l| l.starts_with(&format!("{key}:")) && l.ends_with(" [experimental]")),
            "{key} is not marked in surface.txt"
        );
        if let Some(op) = key.strip_prefix("op ") {
            assert!(
                ops.contains(&format!("| `{op}` | no | (experimental)"))
                    || ops.contains(&format!("| `{op}` | yes | (experimental)"))
            );
        }
    }
}
