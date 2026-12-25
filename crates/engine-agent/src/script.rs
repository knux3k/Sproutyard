//! Script operations: hot reload in a live session, and the generated `sproutyard.d.ts`.

use crate::{Agent, Op, op, write_atomic};
use engine_core::{Diagnostic, Errors, scene};
use engine_script::check::{self, Names, Target};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "script_reload",
            "Re-read every script file of a live session, and every file they import, and swap the running scripts (hot reload). Lists changed files and the scripts that reach them. Components, script state, tick and RNG are kept; on error the old scripts keep running.",
            true,
            reload,
        ),
        op(
            "script_check",
            "Check scripts without running: syntax, unknown component, resource or `engine` names, missing `update`. `types: true` adds tsc. Paged.",
            false,
            check_op,
        ),
        op(
            "script_types",
            "Write `sproutyard.d.ts` (TypeScript declarations for scripts, generated from the schema) into the project.",
            true,
            types,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReloadInput {
    pub session: String,
}

#[derive(Serialize, JsonSchema)]
pub struct ReloadOutput {
    pub session: String,
    /// Script files now running (relative to the scene).
    pub scripts: Vec<String>,
    /// Files whose code changed since the last load, imported helpers included (relative to
    /// the scene).
    pub changed: Vec<String>,
    /// Scripts that use a changed file, directly or through imports.
    pub reached: Vec<String>,
    /// Warnings of the new code, e.g. `script.module_state` for a top-level `let`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<serde_json::Value>")]
    pub warnings: Vec<engine_core::Diagnostic>,
    /// Wall-clock time of the reload in milliseconds (read, strip, compile, swap).
    pub ms: f64,
    pub tick: u64,
    pub state_hash: String,
}

fn reload(agent: &mut Agent, input: ReloadInput) -> Result<ReloadOutput, Errors> {
    let s = crate::session::get_mut(agent, &input.session)?;
    let t = Instant::now();
    let done = engine_script::reload(&mut s.sim.world)?;
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    s.log(
        "script_reload",
        format!(
            "reloaded {} scripts in {ms:.2} ms; {} changed files reach {} scripts",
            done.scripts.len(),
            done.changed.len(),
            done.reached.len()
        ),
    );
    Ok(ReloadOutput {
        session: input.session,
        scripts: done.scripts,
        changed: done.changed,
        reached: done.reached,
        warnings: done.warnings,
        ms,
        tick: s.sim.tick(),
        state_hash: s.sim.state_hash(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TypesInput {
    /// Where to write, relative to the project (default `sproutyard.d.ts`).
    pub out: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct TypesOutput {
    pub path: String,
    pub bytes: usize,
}

fn types(agent: &mut Agent, input: TypesInput) -> Result<TypesOutput, Errors> {
    let out = input.out.unwrap_or_else(|| "sproutyard.d.ts".into());
    // The game's declared components are typed beside the engine's (decision 0366).
    let dir = Path::new(&out).parent().unwrap_or(Path::new("")).to_path_buf();
    let text = engine_script::typings::typings(&*agent.registry_for(&dir)?);
    write_atomic(&agent.resolve(&out)?, &out, text.as_bytes())?;
    Ok(TypesOutput {
        path: out,
        bytes: text.len(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckInput {
    /// Script files relative to the project (default: every script a scene names, and the
    /// files they import).
    #[serde(default)]
    pub files: Vec<String>,
    /// Also run `tsc --noEmit --strict` over the files when `tsc` is on the machine.
    #[serde(default)]
    pub types: bool,
    /// Diagnostics to skip (paging).
    #[serde(default)]
    pub offset: usize,
    /// Most diagnostics to return (default 20).
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct CheckOutput {
    /// No error among all diagnostics (warnings do not count).
    pub ok: bool,
    pub files_checked: usize,
    /// All diagnostics found; `diagnostics` holds the page from `offset`.
    pub total: usize,
    #[schemars(with = "Vec<serde_json::Value>")]
    pub diagnostics: Vec<Diagnostic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
    /// True when `tsc` ran. Otherwise `note` says why types were not checked.
    pub types_checked: bool,
    pub note: String,
}

/// Script files named by `Script` components of the scenes: (scene folder, path in the scene).
fn scene_scripts(agent: &Agent) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    for p in crate::project::find_files(agent.root(), ".scene.json") {
        let shown = crate::project::rel(agent, &p);
        let Ok(scene) = crate::read_text(&p, &shown).and_then(|t| scene::parse(&t)) else {
            continue;
        };
        let dir = p.parent().map(PathBuf::from).unwrap_or_default();
        let paths: BTreeSet<&str> = scene
            .entities
            .iter()
            .filter_map(|e| e.components.get("Script")?.get("path")?.as_str())
            .collect();
        out.extend(paths.into_iter().map(|s| (dir.clone(), s.to_string())));
    }
    out
}

/// The cheap checks over the whole project (no `tsc`): files checked and diagnostics, with
/// `file` set to the project-relative path.
pub(crate) fn check_project(agent: &Agent) -> check::Checked {
    let scripts = scene_scripts(agent);
    let targets: Vec<Target> = scripts
        .iter()
        .map(|(dir, path)| Target {
            scene_dir: dir,
            path: path.clone(),
            entry: true,
        })
        .collect();
    check_by_game(agent, &targets, true)
}

/// [`check::check_files`] with the names of each script's own game: a folder may hold
/// several games, each with its own declared components (decision 0366). Targets of one game
/// are checked together, in their order; games in the order of their declarations file.
pub(crate) fn check_by_game(agent: &Agent, targets: &[Target<'_>], follow: bool) -> check::Checked {
    let mut groups: std::collections::BTreeMap<Option<PathBuf>, Vec<&Target<'_>>> = Default::default();
    for t in targets {
        let file = engine_core::game_data::GameTypes::file_for(t.scene_dir);
        groups.entry(file).or_default().push(t);
    }
    let mut seen = BTreeSet::new();
    let mut out = check::Checked::default();
    for (file, group) in groups {
        // A bad `components.json` is reported by the scene checks; the engine's names do here.
        let names = match (&file, group.first()) {
            (Some(_), Some(t)) => match agent.registry_for(t.scene_dir) {
                Ok(r) => Names::of(&r),
                Err(_) => Names::of(agent.registry()),
            },
            _ => Names::of(agent.registry()),
        };
        // `check_files` takes a slice of targets; one short path string each is copied.
        let list: Vec<Target<'_>> = group.into_iter().cloned().collect();
        let found = check::check_files(&list, &names, follow, &mut seen);
        out.files.extend(found.files);
        out.diagnostics.extend(found.diagnostics);
    }
    out
}

fn check_op(agent: &mut Agent, input: CheckInput) -> Result<CheckOutput, Errors> {
    let scripts = scene_scripts(agent);
    let root = agent.root().to_path_buf();
    let mut checked = if input.files.is_empty() {
        check_project(agent)
    } else {
        // A named file is an entry when a scene names it; otherwise it is checked as a helper.
        let mut targets = Vec::new();
        for f in &input.files {
            let abs = agent.resolve(f)?;
            let hit = scripts.iter().find(|(dir, path)| dir.join(path) == abs);
            targets.push(match hit {
                Some((dir, path)) => Target {
                    scene_dir: dir,
                    path: path.clone(),
                    entry: true,
                },
                None => Target {
                    scene_dir: &root,
                    path: f.clone(),
                    entry: false,
                },
            });
        }
        check_by_game(agent, &targets, false)
    };
    let (types_checked, note) = if input.types {
        match run_tsc(agent, &checked.files) {
            Ok(found) => {
                checked.diagnostics.extend(found);
                (true, "types checked with tsc".to_string())
            }
            Err(why) => (false, format!("types not checked: {why}")),
        }
    } else {
        (
            false,
            "types not checked (pass `types: true` to run tsc)".to_string(),
        )
    };
    let total = checked.diagnostics.len();
    let ok = !checked
        .diagnostics
        .iter()
        .any(|d| d.severity == engine_core::Severity::Error);
    let (diagnostics, next_offset) = crate::page(&checked.diagnostics, input.offset, input.limit);
    Ok(CheckOutput {
        ok,
        files_checked: checked.files.len(),
        total,
        diagnostics,
        next_offset,
        types_checked,
        note,
    })
}

/// Runs `tsc` over `files` (project-relative) with the generated declarations. `Err` says why
/// it did not run. The child goes through `engine_host::spawn` (it dies with the engine)
/// and its declarations live in a temp folder that is removed with the process.
fn run_tsc(agent: &Agent, files: &[String]) -> Result<Vec<Diagnostic>, String> {
    use std::process::Command;
    let temp = engine_host::temp_dir("script-check").map_err(|e| format!("no temp folder: {e}"))?;
    let decl = temp.path().join("sproutyard.d.ts");
    // With the game's declared components (decision 0366).
    let registry = agent.registry_for(Path::new("")).map_err(|e| e.to_string())?;
    std::fs::write(&decl, engine_script::typings::typings(&registry))
        .map_err(|e| format!("cannot write declarations: {e}"))?;
    let program = if cfg!(windows) { "tsc.cmd" } else { "tsc" };
    let mut cmd = Command::new(program);
    cmd.args([
        "--noEmit",
        "--strict",
        "--pretty",
        "false",
        "--target",
        "es2023",
        "--lib",
        "es2023",
        "--module",
        "esnext",
        "--moduleResolution",
        "bundler",
        "--allowImportingTsExtensions",
        "--skipLibCheck",
    ])
    .arg(&decl)
    .args(files.iter().map(|f| agent.root().join(f)))
    .current_dir(agent.root());
    let out = engine_host::output(cmd).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "`tsc` is not on this machine".to_string()
        } else {
            format!("cannot start tsc: {e}")
        }
    })?;
    Ok(tsc_result(
        out.status.success(),
        &String::from_utf8_lossy(&out.stdout),
        &String::from_utf8_lossy(&out.stderr),
    ))
}

/// The diagnostics of one tsc run. `path(line,col): error TS1234: message`; at most 200
/// lines, so output stays bounded. A failed run with no error that names a place (an option
/// this tsc rejects, a crash) is still an error, carrying tsc's first line.
fn tsc_result(succeeded: bool, stdout: &str, stderr: &str) -> Vec<Diagnostic> {
    let mut found: Vec<Diagnostic> = stdout.lines().filter_map(tsc_line).take(200).collect();
    if !succeeded
        && !found
            .iter()
            .any(|d| d.severity == engine_core::error::Severity::Error)
    {
        let first = stdout
            .lines()
            .chain(stderr.lines())
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("no output");
        found.push(
            Diagnostic::error(engine_script::codes::TYPE, format!("tsc failed: {first}"))
                .fix("check that the installed TypeScript is 5.0 or newer"),
        );
    }
    found
}

fn tsc_line(line: &str) -> Option<Diagnostic> {
    let (place, rest) = line.split_once("): ")?;
    let (file, pos) = place.rsplit_once('(')?;
    let (l, c) = pos.split_once(',')?;
    let (kind, message) = rest.split_once(": ")?;
    let message = format!("{message} ({})", kind.split_once(' ')?.1);
    let d = if kind.starts_with("error") {
        Diagnostic::error(engine_script::codes::TYPE, message)
    } else {
        Diagnostic::warning(engine_script::codes::TYPE, message)
    };
    Some(d.file(file.replace('\\', "/")).at(l.parse().ok(), c.parse().ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_tsc_run_with_no_placed_error_is_an_error() {
        let out = "error TS5023: Unknown compiler option '--allowImportingTsExtensions'.";
        let found = tsc_result(false, out, "");
        assert_eq!(found.len(), 1);
        assert!(found[0].message.contains("TS5023"), "{}", found[0].message);
        assert!(tsc_result(true, "", "").is_empty());
        let placed = "a.ts(3,5): error TS2322: Type 'string' is not assignable to type 'number'.";
        assert_eq!(tsc_result(false, placed, "").len(), 1);
    }
}
