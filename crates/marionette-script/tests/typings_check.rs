//! The generated script typings (`docs/ai/reference/marionette.d.ts`) are how an agent learns
//! the script API, so every script and sample in the repository must type-check against
//! them with `tsc --strict` (decision 0649).
//!
//! The tests skip where `tsc` is missing, as the other `tsc` tests do. The pull request job
//! installs one pinned TypeScript and sets `MARIONETTE_REQUIRE_TSC`, which turns a missing
//! or unusable `tsc` into a failure here and in the other `tsc` tests.

use std::path::{Path, PathBuf};
use std::process::Command;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// True when `tsc` runs. Where the job requires it, a missing `tsc` fails the test.
fn tsc_ready() -> bool {
    let required = std::env::var_os("MARIONETTE_REQUIRE_TSC").is_some_and(|v| !v.is_empty());
    let ok = Command::new("tsc")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    assert!(
        ok || !required,
        "MARIONETTE_REQUIRE_TSC is set but `tsc` is missing or unusable"
    );
    if !ok {
        eprintln!("tsc not installed; skipping");
    }
    ok
}

/// `.ts` files directly in `dir` (none when the folder does not exist), sorted.
fn ts_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = read
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "ts") && !p.to_string_lossy().ends_with(".d.ts"))
        .collect();
    found.sort();
    found
}

/// Subfolders of `dir`, sorted.
fn folders(dir: &Path) -> Vec<PathBuf> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = read.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    found.sort();
    found
}

/// Every game script: the games, the example scripts and games, and the starter templates.
/// A template's script imports kits the way a made game holds them (`scenes/scripts/game.ts`
/// beside `scenes/kits/<name>/`), so templates and kit scripts are copied into that layout
/// under `layout` first; tsc checks the kit files a template imports.
fn game_scripts(root: &Path, layout: &Path) -> Vec<PathBuf> {
    let mut all = Vec::new();
    for game in folders(&root.join("games")) {
        all.extend(ts_files(&game.join("scenes/scripts")));
    }
    all.extend(ts_files(&root.join("examples/scripts")));
    for example in folders(&root.join("examples")) {
        all.extend(ts_files(&example.join("scenes/scripts")));
    }
    let _ = std::fs::remove_dir_all(layout);
    for kit in folders(&root.join("kits")) {
        let name = kit.file_name().unwrap();
        let to = layout.join("scenes/kits").join(name);
        std::fs::create_dir_all(&to).unwrap();
        for f in ts_files(&kit.join("scenes/kits").join(name)) {
            std::fs::copy(&f, to.join(f.file_name().unwrap())).unwrap();
        }
    }
    let scripts = layout.join("scenes/scripts");
    std::fs::create_dir_all(&scripts).unwrap();
    for template in folders(&root.join("crates/marionette-starter/src/templates")) {
        let name = template.file_name().unwrap().to_string_lossy().into_owned();
        for f in ts_files(&template) {
            let copy = scripts.join(format!("{name}-{}", f.file_name().unwrap().to_string_lossy()));
            std::fs::copy(&f, &copy).unwrap();
            all.push(copy);
        }
    }
    all
}

/// Runs `tsc --strict` on the typings and `files`. Returns tsc's output when it fails.
fn check(typings: &Path, files: &[PathBuf]) -> Result<(), String> {
    let out = Command::new("tsc")
        .args([
            "--strict",
            "--noEmit",
            "--target",
            "es2022",
            "--module",
            "es2022",
            "--moduleResolution",
            "bundler",
            "--allowImportingTsExtensions",
            "--skipLibCheck",
        ])
        .arg(typings)
        .args(files)
        .output()
        .unwrap();
    if out.status.success() {
        return Ok(());
    }
    Err(format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    ))
}

#[test]
fn game_scripts_and_samples_type_check_with_tsc() {
    if !tsc_ready() {
        return;
    }
    let root = repo();
    let typings = root.join("docs/ai/reference/marionette.d.ts");
    let layout = std::env::temp_dir().join(format!("marionette-typings-{}", std::process::id()));
    let mut files = game_scripts(&root, &layout);
    assert!(files.len() > 30, "found only {} game scripts", files.len());
    files.extend(ts_files(
        &root.join("crates/marionette-script/tests/typings_samples"),
    ));
    let result = check(&typings, &files);
    let _ = std::fs::remove_dir_all(&layout);
    if let Err(out) = result {
        panic!(
            "tsc failed on {} scripts (fix the typings generator, not the script):\n{out}",
            files.len()
        );
    }
}

/// A wrong typing must fail the check: plant a wrong parameter type in a copy.
#[test]
fn a_wrong_typing_fails_the_check() {
    if !tsc_ready() {
        return;
    }
    let root = repo();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("typings-check");
    std::fs::create_dir_all(&dir).unwrap();
    let text = std::fs::read_to_string(root.join("docs/ai/reference/marionette.d.ts")).unwrap();
    let wrong = text.replace(
        "stopSound(entity: Entity | number, fade?: number)",
        "stopSound(entity: Entity | number, fade?: string)",
    );
    assert_ne!(wrong, text, "the planted line moved: update this test");
    let typings = dir.join("marionette.d.ts");
    std::fs::write(&typings, wrong).unwrap();
    let samples = ts_files(&root.join("crates/marionette-script/tests/typings_samples"));
    assert!(check(&typings, &samples).is_err());
}

/// Names of the members of the typings block that starts with `start` (two-space indent).
fn members(typings: &str, start: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut inside = false;
    for line in typings.lines() {
        if line.starts_with(start) {
            inside = true;
            continue;
        }
        if inside && (line.starts_with('}') || line.starts_with("};")) {
            break;
        }
        let Some(rest) = line.strip_prefix("  ") else {
            continue;
        };
        let rest = rest.strip_prefix("readonly ").unwrap_or(rest);
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if inside
            && !name.is_empty()
            && !rest.starts_with(' ')
            && !rest.starts_with('*')
            && !rest.starts_with('/')
        {
            names.push(name);
        }
    }
    names
}

/// Every `engine` call, entity member and job call has a use in the samples, so a new one
/// cannot land unchecked. Runs without `tsc`.
#[test]
fn every_script_call_has_a_sample() {
    let root = repo();
    let typings = std::fs::read_to_string(root.join("docs/ai/reference/marionette.d.ts")).unwrap();
    let samples =
        std::fs::read_to_string(root.join("crates/marionette-script/tests/typings_samples/calls.ts"))
            .unwrap();
    let mut missing = Vec::new();
    for (prefix, block) in [
        ("engine.", "declare const engine: {"),
        ("self.", "interface Entity {"),
        ("engine.jobs.", "interface Jobs {"),
    ] {
        let names = members(&typings, block);
        assert!(names.len() > 5, "{block}: found {names:?}");
        for name in names {
            if !samples.contains(&format!("{prefix}{name}")) {
                missing.push(format!("{prefix}{name}"));
            }
        }
    }
    // Hooks are checked through the `ScriptHooks` object in the samples.
    for hook in members(&typings, "interface ScriptHooks {") {
        if !samples.contains(&format!("{hook}(")) {
            missing.push(format!("hook {hook}"));
        }
    }
    assert!(
        missing.is_empty(),
        "add a line to typings_samples/calls.ts for: {missing:?}"
    );
}
