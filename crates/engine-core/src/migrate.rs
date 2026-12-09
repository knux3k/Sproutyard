//! Migration steps for project files (decision 0696): one table of pure functions from one
//! version of a file's JSON to the next, applied in memory before a loader reads the file.
//!
//! The engine's own steps are [`ENGINE`]; a game module adds steps for its own renamed
//! types with [`crate::Registry::add_migration`]. A loader applies the steps whose old name
//! still works in this engine version ([`Step::loads`]) and warns once per file;
//! `project_upgrade` applies every step and writes the files.
//!
//! Everything here is plain data: a [`Step`] is a tagged union of `&'static str` names and a
//! function pointer, so the table is a `static` array with no allocation and no trait
//! objects (`Step` is `Copy`).

use crate::error::{Diagnostic, codes};
use serde_json::Value;

/// The version of the engine this build is (all engine crates share it).
pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The kinds of project file a step can change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FileKind {
    Scene,
    Prefab,
    Test,
    InputMap,
    Settings,
    Package,
}

impl FileKind {
    pub fn name(self) -> &'static str {
        match self {
            FileKind::Scene => "scene",
            FileKind::Prefab => "prefab",
            FileKind::Test => "test",
            FileKind::InputMap => "input_map",
            FileKind::Settings => "settings",
            FileKind::Package => "package",
        }
    }
}

/// What one step does.
#[derive(Debug, Clone, Copy)]
pub enum Action {
    /// A component renamed: the key under an entity's `components` in scenes and prefabs,
    /// and the name in a test's `count.with`, `count.where[].path` and `field.path`.
    RenameComponent { from: &'static str, to: &'static str },
    /// A resource renamed: the key under a scene's `resources`.
    RenameResource { from: &'static str, to: &'static str },
    /// A top-level key of one kind of file renamed (input map, settings and project files;
    /// `Package` is the project file `marionette.json`).
    RenameKey {
        file: FileKind,
        from: &'static str,
        to: &'static str,
    },
    /// A file format's version `from` becomes `from + 1`: `apply` changes the rest of the
    /// document, then the step sets `version`. Old versions always load: no removal.
    Version {
        file: FileKind,
        from: u64,
        apply: fn(&mut Value),
    },
}

/// One row of the table: what changes, the engine version that changed it, and the version
/// whose loader no longer accepts the old form (one release later, COMPATIBILITY.md).
#[derive(Debug, Clone, Copy)]
pub struct Step {
    pub action: Action,
    pub since: &'static str,
    pub removed_in: &'static str,
}

/// The engine's own steps, oldest first. A rename of a stable name adds a row here beside
/// its row in `docs/ai/MIGRATIONS.md`. Empty: nothing promised has been renamed since 0.1.0.
pub static ENGINE: &[Step] = &[];

impl Step {
    /// Whether a loader of engine `version` still reads the old form (version steps always).
    pub fn loads(&self, version: &str) -> bool {
        match self.action {
            Action::Version { .. } => true,
            _ => older(version, self.removed_in),
        }
    }

    /// Whether this step can change a file of `kind`.
    pub fn touches(&self, kind: FileKind) -> bool {
        match self.action {
            Action::RenameComponent { .. } => {
                matches!(kind, FileKind::Scene | FileKind::Prefab | FileKind::Test)
            }
            Action::RenameResource { .. } => kind == FileKind::Scene,
            Action::RenameKey { file, .. } | Action::Version { file, .. } => file == kind,
        }
    }

    /// One line for reports: `component OldName -> NewName (0.2.0, removed in 0.3.0)`.
    pub fn describe(&self) -> String {
        match self.action {
            Action::RenameComponent { from, to } => {
                format!(
                    "component {from} -> {to} ({}, removed in {})",
                    self.since, self.removed_in
                )
            }
            Action::RenameResource { from, to } => {
                format!(
                    "resource {from} -> {to} ({}, removed in {})",
                    self.since, self.removed_in
                )
            }
            Action::RenameKey { file, from, to } => format!(
                "{} key {from} -> {to} ({}, removed in {})",
                file.name(),
                self.since,
                self.removed_in
            ),
            Action::Version { file, from, .. } => {
                format!("{} version {from} -> {} ({})", file.name(), from + 1, self.since)
            }
        }
    }

    fn is_rename(&self) -> bool {
        !matches!(self.action, Action::Version { .. })
    }
}

/// `a` is an older version than `b`. Versions are `major.minor.patch`; a missing or
/// unreadable part counts as 0, and anything after `-` or `+` is ignored.
pub fn older(a: &str, b: &str) -> bool {
    parse_version(a) < parse_version(b)
}

/// `major.minor.patch` as numbers (see [`older`]).
pub fn parse_version(v: &str) -> (u64, u64, u64) {
    let core = v.trim().trim_start_matches('v');
    let core = core.split(['-', '+']).next().unwrap_or("");
    let mut parts = core.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

/// What applying the steps did to one file: the steps that changed it, in table order.
#[derive(Debug, Default, Clone)]
pub struct Applied {
    pub steps: Vec<Step>,
}

impl Applied {
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// One line per step, for reports.
    pub fn lines(&self) -> Vec<String> {
        self.steps.iter().map(Step::describe).collect()
    }

    /// The loader's warnings for this file: at most one `migrate.deprecated` (every old name
    /// with its replacement and the version that removes it) and one `migrate.old_version`.
    pub fn warnings(&self, file: Option<&str>) -> Vec<Diagnostic> {
        let mut out = Vec::new();
        let renames: Vec<String> = self
            .steps
            .iter()
            .filter(|s| s.is_rename())
            .map(Step::describe)
            .collect();
        if !renames.is_empty() {
            out.push(Diagnostic::warning(
                codes::MIGRATE_DEPRECATED,
                format!("old names, read as their replacements: {}", renames.join("; ")),
            ));
        }
        let versions: Vec<String> = self
            .steps
            .iter()
            .filter(|s| !s.is_rename())
            .map(Step::describe)
            .collect();
        if !versions.is_empty() {
            out.push(Diagnostic::warning(
                codes::MIGRATE_OLD_VERSION,
                format!(
                    "an older file version, upgraded in memory: {}",
                    versions.join("; ")
                ),
            ));
        }
        out.into_iter()
            .map(|d| {
                let d = d.fix("run the operation `project_upgrade` with `write: true` to rewrite the files");
                match file {
                    Some(f) => d.file(f),
                    None => d,
                }
            })
            .collect()
    }
}

/// Applies to `doc` (a file of `kind`) every step of `steps` that touches it, in table
/// order. With `upgrading` false (a loader), a rename whose `removed_in` this engine has
/// reached is skipped, so the old name is refused as unknown. Pure: no input or output.
pub fn apply(kind: FileKind, doc: &mut Value, steps: &[Step], upgrading: bool) -> Applied {
    let mut applied = Applied::default();
    for step in steps {
        if !step.touches(kind) || (!upgrading && !step.loads(ENGINE_VERSION)) {
            continue;
        }
        let changed = match step.action {
            Action::RenameComponent { from, to } => rename_component(kind, doc, from, to),
            Action::RenameResource { from, to } => {
                doc.get_mut("resources").is_some_and(|r| rename_key(r, from, to))
            }
            Action::RenameKey { from, to, .. } => rename_key(doc, from, to),
            Action::Version { from, apply, .. } => {
                if doc.get("version").and_then(Value::as_u64) == Some(from) {
                    apply(doc);
                    if let Some(obj) = doc.as_object_mut() {
                        obj.insert("version".into(), Value::from(from + 1));
                    }
                    true
                } else {
                    false
                }
            }
        };
        if changed {
            applied.steps.push(*step);
        }
    }
    applied
}

/// Moves `obj[from]` to `obj[to]` when only the old key is there. With both present the
/// file is left as it is and the loader reports the old name as unknown.
fn rename_key(obj: &mut Value, from: &str, to: &str) -> bool {
    let Some(map) = obj.as_object_mut() else {
        return false;
    };
    if map.contains_key(to) {
        return false;
    }
    match map.remove(from) {
        Some(v) => {
            map.insert(to.to_string(), v);
            true
        }
        None => false,
    }
}

fn rename_component(kind: FileKind, doc: &mut Value, from: &str, to: &str) -> bool {
    let mut changed = false;
    match kind {
        FileKind::Scene | FileKind::Prefab => {
            if let Some(list) = doc.get_mut("entities").and_then(Value::as_array_mut) {
                for e in list {
                    if let Some(c) = e.get_mut("components") {
                        changed |= rename_key(c, from, to);
                    }
                }
            }
        }
        FileKind::Test => {
            let Some(list) = doc.get_mut("assertions").and_then(Value::as_array_mut) else {
                return false;
            };
            for a in list {
                if let Some(count) = a.get_mut("count") {
                    if let Some(with) = count.get_mut("with").and_then(Value::as_array_mut) {
                        for name in with {
                            if name.as_str() == Some(from) {
                                *name = Value::from(to);
                                changed = true;
                            }
                        }
                    }
                    if let Some(preds) = count.get_mut("where").and_then(Value::as_array_mut) {
                        for p in preds {
                            changed |= rename_path(p, from, to);
                        }
                    }
                }
                if let Some(field) = a.get_mut("field") {
                    changed |= rename_path(field, from, to);
                }
            }
        }
        _ => {}
    }
    changed
}

/// Renames the component at the head of a dotted `path` (`Old.x` -> `New.x`).
fn rename_path(holder: &mut Value, from: &str, to: &str) -> bool {
    let Some(path) = holder.get("path").and_then(Value::as_str) else {
        return false;
    };
    let rest = match path.strip_prefix(from) {
        Some(rest) if rest.is_empty() || rest.starts_with('.') => rest,
        _ => return false,
    };
    let new = format!("{to}{rest}");
    if let Some(obj) = holder.as_object_mut() {
        obj.insert("path".into(), Value::from(new));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bump(doc: &mut Value) {
        if let Some(obj) = doc.as_object_mut()
            && let Some(v) = obj.remove("things")
        {
            obj.insert("entities".into(), v);
        }
    }

    static STEPS: &[Step] = &[
        Step {
            action: Action::Version {
                file: FileKind::Scene,
                from: 0,
                apply: bump,
            },
            since: "0.1.0",
            removed_in: "",
        },
        Step {
            action: Action::RenameComponent {
                from: "Old",
                to: "New",
            },
            since: "0.1.0",
            removed_in: "9.0.0",
        },
        Step {
            action: Action::RenameResource {
                from: "OldRes",
                to: "NewRes",
            },
            since: "0.1.0",
            removed_in: "0.1.0",
        },
    ];

    #[test]
    fn steps_run_in_order_and_once() {
        let mut doc = json!({
            "version": 0,
            "resources": { "OldRes": {} },
            "things": [ { "id": 1, "components": { "Old": { "x": 1 }, "Keep": {} } } ]
        });
        let a = apply(FileKind::Scene, &mut doc, STEPS, false);
        // The resource rename is past its removal: a loader leaves it for the error.
        assert_eq!(a.steps.len(), 2);
        assert_eq!(doc["version"], 1);
        assert_eq!(doc["entities"][0]["components"]["New"]["x"], 1);
        assert!(doc["resources"].get("OldRes").is_some());
        let warnings = a.warnings(Some("a.scene.json"));
        assert_eq!(warnings.len(), 2);
        assert_eq!(warnings[0].code, codes::MIGRATE_DEPRECATED);
        assert!(warnings[0].message.contains("Old -> New"));
        assert!(warnings[0].message.contains("removed in 9.0.0"));
        // An upgrade applies every step; a second pass changes nothing.
        let a = apply(FileKind::Scene, &mut doc, STEPS, true);
        assert_eq!(
            a.lines(),
            vec!["resource OldRes -> NewRes (0.1.0, removed in 0.1.0)"]
        );
        assert!(apply(FileKind::Scene, &mut doc, STEPS, true).is_empty());
    }

    #[test]
    fn tests_rename_names_and_paths() {
        let mut doc = json!({ "assertions": [
            { "count": { "with": ["Old", "Other"], "where": [ { "path": "Old.x" }, { "path": "Older.x" } ], "equals": 1 } },
            { "field": { "entity": 1, "path": "Old", "op": "exists" } }
        ]});
        assert_eq!(apply(FileKind::Test, &mut doc, STEPS, false).steps.len(), 1);
        assert_eq!(doc["assertions"][0]["count"]["with"], json!(["New", "Other"]));
        assert_eq!(doc["assertions"][0]["count"]["where"][0]["path"], "New.x");
        assert_eq!(doc["assertions"][0]["count"]["where"][1]["path"], "Older.x");
        assert_eq!(doc["assertions"][1]["field"]["path"], "New");
    }

    #[test]
    fn both_names_present_is_left_alone() {
        let mut doc = json!({ "entities": [ { "components": { "Old": {}, "New": {} } } ] });
        assert!(apply(FileKind::Prefab, &mut doc, STEPS, true).is_empty());
    }

    #[test]
    fn versions_compare_by_number() {
        assert!(older("0.9.0", "0.10.0"));
        assert!(older("0.1.0", "0.1.1"));
        assert!(!older("1.0.0", "1.0.0"));
        assert!(older("", "0.0.1"));
        assert!(!older("v0.2.0-rc1", "0.2.0"));
    }
}
