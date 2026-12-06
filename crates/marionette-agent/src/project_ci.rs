//! `project_ci` (decision 0617): writes the checks of a game repository, so a game checks
//! itself on every change without anyone writing a workflow by hand.
//!
//! Three files, all plain text the game owns afterwards:
//! - `.github/workflows/marionette.yml`: builds the engine at a pinned commit (or the game's
//!   own binary), runs the game checks on Linux and Windows, and packages on a `v*` tag.
//! - `.github/marionette-ci.sh`: the game checks themselves (`project_validate`, `test_run`,
//!   the fast stability modes). The workflow runs only this script for the game, so the same
//!   script run on a machine, or by the engine's own test, checks exactly what CI checks.
//! - `stability/suite.json`, only when the game has none: one `sim` mode per scene.
//!
//! All strings here are built per call and owned by the handler; the templates are
//! `&'static str` compiled into the binary, filled by plain text replacement.

use crate::project::{find_files, rel};
use crate::{Agent, codes};
use marionette_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;

const WORKFLOW_TEMPLATE: &str = include_str!("../templates/ci/marionette.yml");
const SCRIPT_TEMPLATE: &str = include_str!("../templates/ci/marionette-ci.sh");
const WORKFLOW: &str = ".github/workflows/marionette.yml";
const SCRIPT: &str = ".github/marionette-ci.sh";
const SUITE: &str = "stability/suite.json";
const ATTRIBUTES: &str = ".gitattributes";
/// Keeps the script's line ends as LF when a Windows runner checks the repository out, since
/// bash refuses a CR at the end of a line.
const ATTRIBUTES_LINE: &str = ".github/marionette-ci.sh text eol=lf";
const DEFAULT_REPO: &str = "knux3k/marionette";
const DEFAULT_TARGETS: &[&str] = &["linux-x64", "windows-x64"];

/// Package target: name, runner, Rust target triple.
const TARGETS: &[(&str, &str, &str)] = &[
    ("windows-x64", "windows-latest", "x86_64-pc-windows-msvc"),
    ("linux-x64", "ubuntu-latest", "x86_64-unknown-linux-gnu"),
    ("steamdeck", "ubuntu-latest", "x86_64-unknown-linux-gnu"),
    ("steam-frame", "ubuntu-latest", "aarch64-unknown-linux-gnu"),
];

#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct CiInput {
    /// Game folder, relative to the project root; it should be the repository root, where
    /// `.github/` is read (default: the root itself).
    #[serde(default)]
    pub path: Option<String>,
    /// Engine commit to build against: 40 hex digits (`git ls-remote <engine> main`). Default:
    /// the engine commit in the game's `Cargo.lock`, when it has one.
    #[serde(default)]
    pub engine_rev: Option<String>,
    /// Engine repository on GitHub as `owner/name` (default `knux3k/marionette`).
    #[serde(default)]
    pub engine_repo: Option<String>,
    /// Package targets built on a `v*` tag: windows-x64, linux-x64, steamdeck, steam-frame
    /// (default linux-x64 and windows-x64).
    #[serde(default)]
    pub targets: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct CiOutput {
    /// Files written (the workflow and the script are rewritten on every call).
    pub written: Vec<String>,
    /// Files left as they were (an existing stability suite).
    pub kept: Vec<String>,
    pub engine_repo: String,
    pub engine_rev: String,
    /// The game has its own `Cargo.toml`: CI builds and runs its binary instead of the engine's.
    pub own_binary: bool,
    pub targets: Vec<String>,
    /// What to do next.
    pub next: String,
}

fn bad(msg: String, fix: &str) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, msg).fix(fix).into()
}

fn is_commit(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_repo(s: &str) -> bool {
    let mut parts = s.split('/');
    let ok = |p: Option<&str>| {
        p.is_some_and(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
        })
    };
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

/// The engine commit a game's `Cargo.lock` pins: the `#<commit>` of the first git source of a
/// `marionette` package.
fn rev_from_lock(text: &str) -> Option<String> {
    text.lines()
        .filter_map(|l| l.trim().strip_prefix("source = \"git+"))
        .filter(|s| s.contains(&format!("/{}", marionette_core::brand::repo_name())))
        .filter_map(|s| s.rsplit_once('#'))
        .map(|(_, rev)| rev.trim_end_matches('"'))
        .find(|rev| is_commit(rev))
        .map(str::to_string)
}

/// Indents every line of `text` by `n` spaces (block scalars in the workflow).
fn indent(text: &str, n: usize) -> String {
    let pad = " ".repeat(n);
    text.lines()
        .map(|l| format!("{pad}{l}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn workflow(repo: &str, rev: &str, own_binary: bool, targets: &[&(&str, &str, &str)]) -> String {
    let engine_cli =
        "cargo build --release --locked -p marionette-cli --manifest-path .marionette/engine/Cargo.toml";
    let (cache, build, package) = if own_binary {
        (
            ". -> target",
            "cargo build --release --locked\n\
             echo \"MARIONETTE=cargo run -q --release --locked --\" >> \"$GITHUB_ENV\""
                .to_string(),
            "cargo run -q --release --locked -- --json package . --target \"${{ matrix.target }}\" \
             --out \"$RUNNER_TEMP/dist\""
                .to_string(),
        )
    } else {
        (
            ".marionette/engine -> target",
            format!(
                "{engine_cli}\n\
                 echo \"MARIONETTE=$PWD/.marionette/engine/target/release/marionette\" >> \"$GITHUB_ENV\""
            ),
            // The package build runs cargo in the engine workspace (`--project`); the game
            // folder is passed as an absolute path.
            format!(
                "{engine_cli}\n\
                 .marionette/engine/target/release/marionette --json --project .marionette/engine \
                 package \"$GITHUB_WORKSPACE\" --target \"${{{{ matrix.target }}}}\" --out \"$RUNNER_TEMP/dist\""
            ),
        )
    };
    let rows = targets
        .iter()
        .map(|(name, os, triple)| format!("- {{ target: {name}, os: {os}, triple: {triple} }}"))
        .collect::<Vec<_>>()
        .join("\n");
    WORKFLOW_TEMPLATE
        .replace("{{REPO}}", repo)
        .replace("{{REV}}", rev)
        .replace("{{CACHE_WORKSPACE}}", cache)
        .replace("{{BUILD}}", &indent(&build, 10))
        .replace("{{PACKAGE}}", &indent(&package, 10))
        .replace("{{TARGETS}}", &indent(&rows, 10))
}

/// A stability suite with one fast `sim` mode per scene of the game, fed random input.
fn suite(dir: &Path) -> Result<Option<String>, Errors> {
    let mut modes = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for p in find_files(dir, ".scene.json") {
        let scene = p
            .strip_prefix(dir)
            .unwrap_or(&p)
            .to_string_lossy()
            .replace('\\', "/");
        let stem: String = scene
            .trim_end_matches(".scene.json")
            .trim_start_matches("scenes/")
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        let mut name = stem.clone();
        let mut n = 2;
        while names.contains(&name) {
            name = format!("{stem}-{n}");
            n += 1;
        }
        modes.push(json!({
            "name": name,
            "description": format!("{scene} with seeded random input"),
            "kind": "sim",
            "scene": scene,
            "random_input": true,
            "fast_ticks": 600,
            "long_ticks": 36000
        }));
        names.push(name);
    }
    if modes.is_empty() {
        return Ok(None);
    }
    let doc = json!({
        "format": crate::stability::SUITE_FORMAT,
        "version": 1,
        "seed": 1,
        "modes": modes
    });
    crate::json_text(&doc).map(Some)
}

pub(crate) fn project_ci(agent: &mut Agent, input: CiInput) -> Result<CiOutput, Errors> {
    let base = input.path.unwrap_or_default();
    let base = base.trim_end_matches(['/', '\\']);
    let join = |rel: &str| {
        if base.is_empty() || base == "." {
            rel.to_string()
        } else {
            format!("{base}/{rel}")
        }
    };
    let dir = agent.resolve(if base.is_empty() { "." } else { base })?;
    if !dir.join("marionette.json").is_file() {
        return Err(Diagnostic::error(
            codes::NOT_FOUND,
            format!("no marionette.json in `{}`", rel(agent, &dir)),
        )
        .fix("pass the game folder as `path`, or make one with project_init or game_make")
        .into());
    }
    let own_binary = dir.join("Cargo.toml").is_file();
    let lock_rev = std::fs::read_to_string(dir.join("Cargo.lock"))
        .ok()
        .and_then(|t| rev_from_lock(&t));
    let rev = match input.engine_rev.or(lock_rev) {
        Some(r) if is_commit(&r) => r,
        Some(r) => {
            return Err(bad(
                format!("`engine_rev` `{r}` is not a full commit id (40 lowercase hex digits)"),
                "copy the commit from `git ls-remote https://github.com/knux3k/marionette main`",
            ));
        }
        None => {
            return Err(bad(
                "give `engine_rev`: the engine commit the game builds against".into(),
                "copy the commit from `git ls-remote https://github.com/knux3k/marionette main`",
            ));
        }
    };
    let repo = input.engine_repo.unwrap_or_else(|| DEFAULT_REPO.to_string());
    if !is_repo(&repo) {
        return Err(bad(
            format!("`engine_repo` `{repo}` is not `owner/name`"),
            "for example knux3k/marionette",
        ));
    }
    let wanted: Vec<&str> = if input.targets.is_empty() {
        DEFAULT_TARGETS.to_vec()
    } else {
        input.targets.iter().map(String::as_str).collect()
    };
    let mut targets = Vec::new();
    for name in &wanted {
        let Some(t) = TARGETS.iter().find(|t| t.0 == *name) else {
            return Err(bad(
                format!("unknown package target `{name}`"),
                "use windows-x64, linux-x64, steamdeck or steam-frame",
            ));
        };
        if !targets.contains(&t) {
            targets.push(t);
        }
    }

    let mut written = Vec::new();
    let mut kept = Vec::new();
    let wf = join(WORKFLOW);
    agent.write_file(&wf, workflow(&repo, &rev, own_binary, &targets).as_bytes())?;
    written.push(wf);
    let sh = join(SCRIPT);
    agent.write_file(&sh, SCRIPT_TEMPLATE.as_bytes())?;
    written.push(sh);

    let attrs = join(ATTRIBUTES);
    let old = std::fs::read_to_string(agent.resolve(&attrs)?).unwrap_or_default();
    if old.lines().any(|l| l.trim() == ATTRIBUTES_LINE) {
        kept.push(attrs);
    } else {
        let sep = if old.is_empty() || old.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        agent.write_file(&attrs, format!("{old}{sep}{ATTRIBUTES_LINE}\n").as_bytes())?;
        written.push(attrs);
    }

    let suite_path = join(SUITE);
    if agent.resolve(&suite_path)?.exists() {
        kept.push(suite_path);
    } else if let Some(text) = suite(&dir)? {
        agent.write_file(&suite_path, text.as_bytes())?;
        written.push(suite_path);
    }

    Ok(CiOutput {
        written,
        kept,
        engine_repo: repo,
        engine_rev: rev,
        own_binary,
        targets: targets.iter().map(|t| t.0.to_string()).collect(),
        next: "commit these files and push; run `bash .github/marionette-ci.sh` (MARIONETTE names the engine command) to check the same way locally".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_rev_is_read_from_a_git_source() {
        let lock = "[[package]]\nname = \"marionette-cli\"\nversion = \"0.1.0\"\n\
                    source = \"git+https://github.com/knux3k/marionette?rev=abc#0123456789abcdef0123456789abcdef01234567\"\n";
        assert_eq!(
            rev_from_lock(lock).as_deref(),
            Some("0123456789abcdef0123456789abcdef01234567")
        );
        assert_eq!(rev_from_lock("source = \"registry+https://x\"\n"), None);
    }

    #[test]
    fn names_are_checked() {
        assert!(is_repo("knux3k/marionette"));
        assert!(!is_repo("knux3k"));
        assert!(!is_repo("a/b/c"));
        assert!(!is_repo("a b/c"));
        assert!(is_commit("0123456789abcdef0123456789abcdef01234567"));
        assert!(!is_commit("0123456"));
    }
}
