//! Moving a game project to this engine version (decision 0697): `project_upgrade` applies
//! the migration steps to the project's files, `engine_changes` lists what changed between
//! two engine versions that the project uses.
//!
//! Ownership: each operation reads one file at a time into an owned `serde_json::Value`,
//! changes it in place through `&mut` and drops it; reports hold only short strings.

use crate::project::{Empty, find_files, rel, validate_all};
use crate::{Agent, Op, json_text, op, read_text, write_atomic};
use engine_core::migrate::{self, FileKind};
use engine_core::{Errors, prefab, scene};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "project_upgrade",
            "Upgrade the project's files to this engine through the migration steps. A dry run \
             lists the changes per file; `write` rewrites them and compares validation and tests \
             before and after.",
            true,
            upgrade,
        ),
        op(
            "engine_changes",
            "What changed between two engine versions (default: marionette.json's and this \
             one) that the project uses, with what to do. `all`: unused ones too.",
            false,
            changes,
        ),
    ]
}

/// Report lists stop here (operation outputs stay small, about 2 KB).
const MAX_LISTED: usize = 30;
/// Files larger than this are not project files a step can change.
const MAX_FILE_BYTES: u64 = 8 << 20;

#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct UpgradeInput {
    /// Rewrite the changed files (default false: only list the changes).
    #[serde(default)]
    pub write: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct FileChange {
    pub path: String,
    pub kind: String,
    pub changes: Vec<String>,
}

// Validation and tests at one moment (no schema text: the core listing has a pinned size).
#[derive(Serialize, JsonSchema, PartialEq, Debug)]
pub struct Health {
    pub invalid_files: usize,
    pub tests_passed: usize,
    pub tests_failed: usize,
}

#[derive(Serialize, JsonSchema)]
pub struct UpgradeOutput {
    pub engine: String,
    // The version marionette.json recorded before (absent: none recorded).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recorded: Option<String>,
    pub written: bool,
    pub files: Vec<FileChange>,
    #[serde(skip_serializing_if = "is_zero")]
    pub more_files: usize,
    // `before`, `after` and `ok` only with `write`; `ok`: no file became invalid and no
    // more tests fail than before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Health>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<Health>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// A project file a step can change, with its kind.
fn kind_of(path: &Path) -> Option<FileKind> {
    let name = path.file_name()?.to_str()?;
    if name.ends_with(".scene.json") {
        Some(FileKind::Scene)
    } else if name.ends_with(prefab::EXT) {
        Some(FileKind::Prefab)
    } else if name.ends_with(".test.json") {
        Some(FileKind::Test)
    } else if name == crate::project::MANIFEST {
        Some(FileKind::Package)
    } else {
        None
    }
}

/// The kind of any other JSON file, from its `format`.
fn kind_of_format(doc: &Value) -> Option<FileKind> {
    match doc.get("format")?.as_str()? {
        engine_input::MAP_FORMAT => Some(FileKind::InputMap),
        engine_settings::FORMAT => Some(FileKind::Settings),
        _ => None,
    }
}

/// One project file the steps change: the changed document (owned) and the step lines.
struct Planned {
    path: PathBuf,
    kind: FileKind,
    changes: Vec<String>,
    doc: Value,
}

/// Every project file the steps would change.
fn plan(agent: &Agent) -> Result<Vec<Planned>, Errors> {
    let steps = agent.registry().migrations();
    let mut out = Vec::new();
    for path in find_files(agent.root(), ".json") {
        if std::fs::metadata(&path).map_or(true, |m| m.len() > MAX_FILE_BYTES) {
            continue;
        }
        let shown = rel(agent, &path);
        let Ok(mut doc) = serde_json::from_str::<Value>(&read_text(&path, &shown)?) else {
            continue; // Not JSON: `project_validate` reports the files that must be.
        };
        let Some(kind) = kind_of(&path).or_else(|| kind_of_format(&doc)) else {
            continue;
        };
        let applied = migrate::apply(kind, &mut doc, &steps, true);
        if !applied.is_empty() {
            out.push(Planned {
                path,
                kind,
                changes: applied.lines(),
                doc,
            });
        }
    }
    Ok(out)
}

/// The new text of a changed file: canonical for scenes and prefabs when they now load,
/// otherwise pretty JSON (the loader then reports what is still wrong).
fn new_text(agent: &Agent, kind: FileKind, doc: &Value) -> Result<String, Errors> {
    let text = doc.to_string();
    let canonical = match kind {
        FileKind::Scene => scene::format_text(&text, agent.registry()).ok(),
        FileKind::Prefab => prefab::parse(&text)
            .ok()
            .filter(|f| prefab::check(f, agent.registry(), None).is_ok())
            .map(|f| prefab::to_text(&f)),
        _ => None,
    };
    match canonical {
        Some(t) => Ok(t),
        None => json_text(doc),
    }
}

fn health(agent: &mut Agent) -> Result<Health, Errors> {
    let valid = validate_all(agent, Empty {})?;
    let (tests_passed, tests_failed) = crate::scenario::run_project_tests(agent);
    Ok(Health {
        invalid_files: valid.files.iter().filter(|f| !f.ok).count(),
        tests_passed,
        tests_failed,
    })
}

/// The engine version marionette.json records, and the file as JSON.
fn recorded(agent: &Agent) -> (Option<String>, Option<Value>) {
    let path = agent.root().join(crate::project::MANIFEST);
    let doc = read_text(&path, crate::project::MANIFEST)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let version = doc
        .as_ref()
        .and_then(|d| d.get("engine"))
        .and_then(Value::as_str)
        .map(str::to_string);
    (version, doc)
}

fn upgrade(agent: &mut Agent, input: UpgradeInput) -> Result<UpgradeOutput, Errors> {
    let mut planned = plan(agent)?;
    let (recorded_version, manifest) = recorded(agent);
    // The step lines move into the report; the plan keeps path, kind and document.
    let mut files: Vec<FileChange> = planned
        .iter_mut()
        .map(|p| FileChange {
            path: rel(agent, &p.path),
            kind: p.kind.name().to_string(),
            changes: std::mem::take(&mut p.changes),
        })
        .collect();
    let more_files = files.len().saturating_sub(MAX_LISTED);
    files.truncate(MAX_LISTED);
    let mut out = UpgradeOutput {
        engine: migrate::ENGINE_VERSION.to_string(),
        recorded: recorded_version.clone(),
        written: false,
        files,
        more_files,
        before: None,
        after: None,
        ok: None,
    };
    if !input.write {
        return Ok(out);
    }
    let before = health(agent)?;
    for p in &planned {
        let shown = rel(agent, &p.path);
        let text = new_text(agent, p.kind, &p.doc)?;
        write_atomic(&p.path, &shown, text.as_bytes())?;
    }
    // Record this engine version when the project's is older or missing. The manifest is
    // read again: a step may just have rewritten it.
    let behind = recorded_version
        .as_deref()
        .is_none_or(|v| migrate::older(v, migrate::ENGINE_VERSION));
    if behind && manifest.is_some() {
        let (_, manifest) = recorded(agent);
        if let Some(mut doc) = manifest {
            if let Some(obj) = doc.as_object_mut() {
                obj.insert("engine".into(), Value::from(migrate::ENGINE_VERSION));
            }
            let path = agent.root().join(crate::project::MANIFEST);
            write_atomic(&path, crate::project::MANIFEST, json_text(&doc)?.as_bytes())?;
        }
    }
    let after = health(agent)?;
    out.ok = Some(after.invalid_files <= before.invalid_files && after.tests_failed <= before.tests_failed);
    out.written = true;
    out.before = Some(before);
    out.after = Some(after);
    Ok(out)
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ChangesInput {
    /// The older engine version (default: `engine` in marionette.json, else 0.0.0).
    pub from: Option<String>,
    /// The newer engine version (default: this engine).
    pub to: Option<String>,
    /// Also list changes the project does not use.
    #[serde(default)]
    pub all: bool,
}

#[derive(Serialize, JsonSchema, Debug, PartialEq)]
pub struct EngineChange {
    // The surface entry (`component Name`, `op name`...) or `module <old name>`; `used_in`
    // is the first project file that names it. No schema text: the listing's size is pinned.
    pub entry: String,
    pub version: String,
    pub change: String,
    pub todo: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub used_in: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct ChangesOutput {
    pub from: String,
    pub to: String,
    pub changes: Vec<EngineChange>,
    // Changes in the range the project does not name (listed only with `all`).
    pub unused: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub more: usize,
}

/// The migrations table of the compatibility promise, built into the binary so an
/// installed engine answers without the repository.
const MIGRATIONS: &str = include_str!("../../../docs/ai/MIGRATIONS.md");

/// The table's rows as (entry, version, change, what a game does).
pub(crate) fn table_rows(text: &str) -> Vec<[String; 4]> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if !line.starts_with('|') {
            continue;
        }
        let cells: Vec<String> = line
            .trim_matches('|')
            .split('|')
            .map(|c| c.trim().trim_matches('`').to_string())
            .collect();
        if cells.len() < 4 || cells[0] == "Entry" || cells[0].starts_with("---") {
            continue;
        }
        rows.push([
            cells[0].clone(),
            cells[1].clone(),
            cells[2].clone(),
            cells[3].clone(),
        ]);
    }
    rows
}

/// The name a project file would contain for a surface entry: `component Foo.bar` -> `Foo`,
/// `script engine.spawn` -> `spawn`, `op scene_run` -> `scene_run`.
fn searched_name(entry: &str) -> &str {
    let mut parts = entry.split_whitespace();
    let kind = parts.next().unwrap_or("");
    let name = parts.next().unwrap_or(kind);
    match kind {
        "script" | "jobs" => name.rsplit('.').next().unwrap_or(name),
        _ => name.split('.').next().unwrap_or(name),
    }
}

/// `name` appears in `text` as a whole word (identifier characters on neither side).
fn names(text: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(name).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].chars().next();
        !before.is_some_and(ident) && !after.is_some_and(ident)
    })
}

/// Text files of the project an agent or a game writes (scenes, tests, scripts, docs).
fn project_texts(agent: &Agent) -> Vec<(String, String)> {
    const KINDS: [&str; 6] = [".json", ".ts", ".js", ".md", ".yml", ".toml"];
    const MAX_FILES: usize = 4000;
    let mut out = Vec::new();
    for suffix in KINDS {
        for path in find_files(agent.root(), suffix) {
            if out.len() >= MAX_FILES {
                return out;
            }
            if std::fs::metadata(&path).map_or(true, |m| m.len() > MAX_FILE_BYTES) {
                continue;
            }
            let shown = rel(agent, &path);
            if let Ok(text) = read_text(&path, &shown) {
                out.push((shown, text));
            }
        }
    }
    out
}

fn changes(agent: &mut Agent, input: ChangesInput) -> Result<ChangesOutput, Errors> {
    let from = input
        .from
        .or_else(|| recorded(agent).0)
        .unwrap_or_else(|| "0.0.0".into());
    let to = input.to.unwrap_or_else(|| migrate::ENGINE_VERSION.to_string());
    let in_range = |v: &str| migrate::older(&from, v) && !migrate::older(&to, v);
    // The engine's breaks from the table, then the steps of the game's own modules.
    let mut found: Vec<(EngineChange, String)> = table_rows(MIGRATIONS)
        .into_iter()
        .filter(|[_, version, _, _]| in_range(version))
        .map(|[entry, version, change, todo]| {
            let name = searched_name(&entry).to_string();
            (
                EngineChange {
                    entry,
                    version,
                    change,
                    todo,
                    used_in: None,
                },
                name,
            )
        })
        .collect();
    let all_steps = agent.registry().migrations();
    for step in all_steps.iter().skip(migrate::ENGINE.len()) {
        if !in_range(step.since) {
            continue;
        }
        let name = match step.action {
            migrate::Action::RenameComponent { from, .. }
            | migrate::Action::RenameResource { from, .. }
            | migrate::Action::RenameKey { from, .. } => from,
            migrate::Action::Version { .. } => "version",
        };
        found.push((
            EngineChange {
                entry: format!("module {name}"),
                version: step.since.to_string(),
                change: step.describe(),
                todo: "run project_upgrade with write: true".into(),
                used_in: None,
            },
            name.to_string(),
        ));
    }
    if !found.is_empty() {
        let texts = project_texts(agent);
        for (change, name) in &mut found {
            change.used_in = texts
                .iter()
                .find(|(_, text)| names(text, name))
                .map(|(path, _)| path.clone());
        }
    }
    let unused = found.iter().filter(|(c, _)| c.used_in.is_none()).count();
    let mut list: Vec<EngineChange> = found
        .into_iter()
        .map(|(c, _)| c)
        .filter(|c| input.all || c.used_in.is_some())
        .collect();
    let more = list.len().saturating_sub(MAX_LISTED);
    list.truncate(MAX_LISTED);
    Ok(ChangesOutput {
        from,
        to,
        changes: list,
        unused,
        more,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_rows_skip_the_header() {
        let text = "x\n\n| Entry | Version | Change | What a game does |\n| --- | --- | --- | --- |\n\
                    | `component Foo` | 0.2.0 | renamed to Bar | run project_upgrade |\n";
        let rows = table_rows(text);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], "component Foo");
        assert_eq!(rows[0][1], "0.2.0");
        // The table in the repository parses (empty or not).
        let _ = table_rows(MIGRATIONS);
    }

    #[test]
    fn searched_names_and_words() {
        assert_eq!(searched_name("component Foo.bar"), "Foo");
        assert_eq!(searched_name("script engine.spawn"), "spawn");
        assert_eq!(searched_name("op scene_run"), "scene_run");
        assert!(names("{\"Foo\": 1}", "Foo"));
        assert!(!names("FooBar", "Foo"));
        assert!(!names("a_Foo", "Foo"));
        assert!(names("engine.spawn(x)", "spawn"));
    }
}
