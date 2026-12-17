//! Imports between script files (decision 0361).
//!
//! A script may import another `.ts` file with a relative path (`./x`, `../x`, with or
//! without `.ts`) that stays inside the project: the folder holding `marionette.json`, or the
//! scene's folder when there is none. Before any JavaScript runs, [`load`] reads every file the
//! entry scripts reach, strips it and resolves its imports, so every refusal is a diagnostic
//! with a stable code that names the importing file and line. The JavaScript engine's module
//! loader ([`Resolver`], [`Loader`]) then only looks names up in that prepared [`Store`]; it
//! never touches the disk.
//!
//! Module names are paths from the scene's folder, `/`-separated, without `.` or needless `..`
//! parts, so one file has one name and therefore one module instance per script host.
//!
//! Ownership: the [`Store`] (all prepared JavaScript and line tables) is owned by an
//! `Arc<Mutex<..>>` shared between the script host and the loader installed on its runtime;
//! the loader reads it while QuickJS links modules, the host adds to it when a spawned entity
//! brings a new script.

use crate::codes;
use crate::strip::{self, Stripped};
use engine_core::{Diagnostic, Errors};
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::{Ctx, Module as JsModule, module::Declared};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

/// Where scripts live: the project root and the scene folder inside it.
#[derive(Debug, Clone)]
pub(crate) struct Project {
    /// The folder imports may not leave.
    root: PathBuf,
    /// The scene folder, as parts below `root`.
    scene: Vec<String>,
}

impl Project {
    /// The project of a scene folder: the nearest folder at or above it holding
    /// `marionette.json`, else the scene folder itself.
    pub(crate) fn find(scene_dir: &Path) -> Self {
        let Ok(abs) = std::fs::canonicalize(scene_dir) else {
            return Self {
                root: scene_dir.to_path_buf(),
                scene: Vec::new(),
            };
        };
        let root = abs
            .ancestors()
            .find(|a| a.join("marionette.json").is_file())
            .unwrap_or(&abs)
            .to_path_buf();
        let scene = abs
            .strip_prefix(&root)
            .map(|rest| {
                rest.components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        Self { root, scene }
    }

    /// Parts below the root of a path relative to `base` (parts below the root); `None` when
    /// it leaves the root.
    fn join(base: &[String], rel: &str) -> Option<Vec<String>> {
        let mut parts = base.to_vec();
        for c in Path::new(rel).components() {
            match c {
                Component::CurDir => {}
                Component::ParentDir => {
                    parts.pop()?;
                }
                Component::Normal(n) => parts.push(n.to_string_lossy().into_owned()),
                Component::RootDir | Component::Prefix(_) => return None,
            }
        }
        Some(parts)
    }

    /// The module name of a file given as parts below the root.
    fn name(&self, parts: &[String]) -> String {
        let common = self.scene.iter().zip(parts).take_while(|(a, b)| a == b).count();
        let mut out: Vec<&str> = vec![".."; self.scene.len() - common];
        out.extend(parts[common..].iter().map(String::as_str));
        out.join("/")
    }

    /// Parts below the root of a module name or `Script.path`; `None` outside the root.
    fn parts(&self, name: &str) -> Option<Vec<String>> {
        Self::join(&self.scene, name)
    }

    /// The module name for a `Script.path`: normalized when it is inside the project, as
    /// written when it is not (such a script works, but cannot import).
    pub(crate) fn entry_name(&self, path: &str) -> String {
        self.parts(path)
            .filter(|p| !p.is_empty())
            .map_or_else(|| path.to_string(), |p| self.name(&p))
    }

    /// Resolves `spec` imported by module `importer`. Errors are (code, why).
    pub(crate) fn resolve(&self, importer: &str, spec: &str) -> Result<String, (&'static str, String)> {
        if spec.starts_with("./") || spec.starts_with("../") {
            let mut base = self.parts(importer).ok_or((
                codes::IMPORT_OUTSIDE,
                "the importing file is outside the project, so it cannot import".to_string(),
            ))?;
            base.pop();
            let mut parts = Self::join(&base, spec).ok_or((
                codes::IMPORT_OUTSIDE,
                format!("`{spec}` leaves the project folder"),
            ))?;
            if let Some(last) = parts.last_mut()
                && !last.ends_with(".ts")
            {
                last.push_str(".ts");
            }
            if parts.is_empty() {
                return Err((codes::IMPORT_MISSING, format!("`{spec}` names no file")));
            }
            Ok(self.name(&parts))
        } else {
            Err((
                codes::IMPORT_BARE,
                format!(
                    "`{spec}` is not a relative path; scripts import only `./file` or `../file` inside the project"
                ),
            ))
        }
    }

    /// The project-relative path of a module name, `/`-separated; `None` outside the project.
    pub(crate) fn shown(&self, name: &str) -> Option<String> {
        self.parts(name).map(|p| p.join("/"))
    }

    pub(crate) fn file(&self, name: &str) -> PathBuf {
        let mut p = self.root.clone();
        for part in self.parts(name).unwrap_or_default() {
            p.push(part);
        }
        p
    }
}

/// One prepared module.
#[derive(Debug, Clone)]
pub(crate) struct Unit {
    pub(crate) js: String,
    /// JavaScript to TypeScript line table (see [`strip::source_position`]).
    lines: Vec<[u32; 4]>,
    /// Specifier as written to module name.
    imports: BTreeMap<String, String>,
}

/// Every module prepared for one script host, by module name.
#[derive(Debug, Default)]
pub(crate) struct Store {
    pub(crate) units: BTreeMap<String, Unit>,
}

pub(crate) type SharedStore = Arc<Mutex<Store>>;

/// The store lock. Only plain data is behind it, so a poisoned lock is still consistent.
pub(crate) fn lock(store: &SharedStore) -> MutexGuard<'_, Store> {
    store.lock().unwrap_or_else(|p| p.into_inner())
}

impl Store {
    /// Every module `name` reaches, itself included.
    pub(crate) fn reach(&self, name: &str) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        let mut todo = vec![name.to_string()];
        while let Some(n) = todo.pop() {
            if let Some(u) = self.units.get(&n) {
                todo.extend(u.imports.values().filter(|i| !seen.contains(*i)).cloned());
            }
            seen.insert(n);
        }
        seen
    }

    /// Rewrites `file:line:column` of every known module in an error text to TypeScript
    /// positions. QuickJS prints frames as `at fn (file:line:column)`.
    pub(crate) fn remap(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(open) = rest.find('(') {
            out.push_str(&rest[..=open]);
            rest = &rest[open + 1..];
            let Some(close) = rest.find(')') else { break };
            let frame = &rest[..close];
            out.push_str(&self.remap_frame(frame).unwrap_or_else(|| frame.to_string()));
            rest = &rest[close..];
        }
        out.push_str(rest);
        out
    }

    /// Where an error text (already remapped) points in the project: file, line and column
    /// of its innermost frame that is in one of the prepared files. Frames of the engine's
    /// own code (the prelude, native calls) are skipped, so a refusal thrown by an engine call
    /// points at the script line that made the call.
    pub(crate) fn origin(&self, text: &str) -> Option<(&str, u32, u32)> {
        let mut rest = text;
        while let Some(open) = rest.find('(') {
            rest = &rest[open + 1..];
            let close = rest.find(')')?;
            let mut it = rest[..close].rsplitn(3, ':');
            rest = &rest[close..];
            let (Some(column), Some(line), Some(name)) = (it.next(), it.next(), it.next()) else {
                continue;
            };
            let (Ok(column), Ok(line)) = (column.parse(), line.parse()) else {
                continue;
            };
            if let Some((known, _)) = self.units.get_key_value(name) {
                return Some((known.as_str(), line, column));
            }
        }
        None
    }

    fn remap_frame(&self, frame: &str) -> Option<String> {
        let mut it = frame.rsplitn(3, ':');
        let column: usize = it.next()?.parse().ok()?;
        let line: usize = it.next()?.parse().ok()?;
        let name = it.next()?;
        let unit = self.units.get(name)?;
        let (l, c) = strip::source_position(&unit.lines, line, column)?;
        Some(format!("{name}:{l}:{c}"))
    }
}

/// Where a file was imported: importing module, line, column.
type Site = (String, usize, usize);

/// What [`load`] found besides the modules.
#[derive(Debug, Default)]
pub(crate) struct Loaded {
    /// `script.module_state` warnings, one per top-level `let` or `var`.
    pub(crate) warnings: Vec<Diagnostic>,
}

/// Reads, strips and resolves every module the `entries` (pairs of `Script.path` and module
/// name) reach and is not in `store` yet, and adds them to it. Entries are read from
/// `scene_dir` as before; helpers from the project. Nothing is added on error.
pub(crate) fn load(
    project: &Project,
    scene_dir: &Path,
    entries: &[(String, String)],
    store: &mut Store,
) -> Result<Loaded, Errors> {
    let mut new: BTreeMap<String, Unit> = BTreeMap::new();
    let mut loaded = Loaded::default();
    // (module name, file, where it was imported)
    let mut todo: Vec<(String, PathBuf, Option<Site>)> = entries
        .iter()
        .rev()
        .map(|(path, name)| (name.clone(), scene_dir.join(path), None))
        .collect();
    while let Some((name, file, by)) = todo.pop() {
        if store.units.contains_key(&name) || new.contains_key(&name) {
            continue;
        }
        // The prelude's module holds this name in every runtime: a script named so would never
        // be read (QuickJS would find the prelude instead).
        if name == crate::PRELUDE_NAME {
            return Err(Diagnostic::error(
                codes::READ,
                format!("a script cannot be named `{name}`: the engine's prelude has that name"),
            )
            .fix("rename the file")
            .into());
        }
        let from = |by: &Option<Site>| {
            by.as_ref()
                .map(|(n, l, _)| format!(" (imported by `{n}` line {l})"))
                .unwrap_or_default()
        };
        let text = engine_host::files::read_to_string(&file).map_err(|e| -> Errors {
            match &by {
                Some((importer, line, column)) => Diagnostic::error(
                    codes::IMPORT_MISSING,
                    format!("cannot read `{name}`{}: {e}", from(&by)),
                )
                .file(importer.clone())
                .at(Some(*line), Some(*column))
                .fix("check the path; imports are relative to the importing file")
                .into(),
                None => Diagnostic::error(codes::READ, format!("cannot read script `{name}`: {e}"))
                    .component("Script")
                    .fix("check `Script.path`; it is relative to the scene file")
                    .into(),
            }
        })?;
        let Stripped {
            js,
            imports,
            dynamic_import,
            module_state,
            lines,
        } = strip::strip_module_prepared(&text, &name).map_err(|e| -> Errors {
            Diagnostic::error(codes::SYNTAX, format!("{}{}", e.message, from(&by)))
                .file(name.clone())
                .at(e.line, e.column)
                .into()
        })?;
        if let Some((line, column)) = dynamic_import {
            return Err(
                Diagnostic::error(codes::IMPORT_DYNAMIC, "`import()` is not supported in scripts")
                    .file(name.clone())
                    .at(Some(line), Some(column))
                    .fix("use a static `import { x } from \"./file\"` at the top of the file")
                    .into(),
            );
        }
        for (var, line) in module_state {
            loaded.warnings.push(
                Diagnostic::warning(
                    codes::MODULE_STATE,
                    format!(
                        "top-level `{var}` is module state: a save does not keep it, and every script that imports this file shares it"
                    ),
                )
                .file(name.clone())
                .at(Some(line), None)
                .fix("keep changing values in `self.state` or a component; use `const` for fixed ones"),
            );
        }
        let mut resolved = BTreeMap::new();
        for imp in imports.iter().rev() {
            let target = project
                .resolve(&name, &imp.specifier)
                .map_err(|(code, why)| -> Errors {
                    Diagnostic::error(code, why)
                        .file(name.clone())
                        .at(Some(imp.line), Some(imp.column))
                        .into()
                })?;
            resolved.insert(imp.specifier.clone(), target.clone());
            todo.push((
                target.clone(),
                project.file(&target),
                Some((name.clone(), imp.line, imp.column)),
            ));
        }
        new.insert(
            name,
            Unit {
                js,
                lines,
                imports: resolved,
            },
        );
    }
    store.units.extend(new);
    Ok(loaded)
}

/// Resolves import specifiers from the prepared store. A top-level load from Rust passes a
/// module name with an empty base.
pub(crate) struct StoreResolver(pub(crate) SharedStore);

impl Resolver for StoreResolver {
    fn resolve<'js>(
        &mut self,
        _ctx: &Ctx<'js>,
        base: &str,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        let store = lock(&self.0);
        if let Some(target) = store.units.get(base).and_then(|u| u.imports.get(name)) {
            return Ok(target.clone());
        }
        if store.units.contains_key(name) {
            return Ok(name.to_string());
        }
        Err(rquickjs::Error::new_resolving_message(
            base,
            name,
            "only files prepared at load can be imported",
        ))
    }
}

/// Declares prepared modules by name.
pub(crate) struct StoreLoader(pub(crate) SharedStore);

impl Loader for StoreLoader {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<JsModule<'js, Declared>> {
        // The text is copied out so the lock is not held while QuickJS compiles it.
        let js = lock(&self.0)
            .units
            .get(name)
            .map(|u| u.js.clone())
            .ok_or_else(|| rquickjs::Error::new_loading_message(name, "not prepared at load"))?;
        JsModule::declare(ctx.clone(), name, js)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(scene: &[&str]) -> Project {
        Project {
            root: PathBuf::from("/p"),
            scene: scene.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn names_are_relative_to_the_scene_and_normal() {
        let p = project(&["scenes"]);
        assert_eq!(p.entry_name("./a.ts"), "a.ts");
        assert_eq!(p.entry_name("a.ts"), "a.ts");
        assert_eq!(p.resolve("a.ts", "./lib/h").unwrap(), "lib/h.ts");
        assert_eq!(
            p.resolve("lib/h.ts", "../../shared/m.ts").unwrap(),
            "../shared/m.ts"
        );
        assert_eq!(p.resolve("../shared/m.ts", "../scenes/a").unwrap(), "a.ts");
        assert_eq!(p.resolve("a.ts", "../../x").unwrap_err().0, codes::IMPORT_OUTSIDE);
        assert_eq!(p.resolve("a.ts", "lib/h").unwrap_err().0, codes::IMPORT_BARE);
        assert_eq!(p.resolve("a.ts", "/etc/x").unwrap_err().0, codes::IMPORT_BARE);
    }

    #[test]
    fn frames_are_remapped_to_typescript_lines() {
        let s = strip::strip_module(
            "type T = number;\n\nexport function f(): T {\n  throw 1;\n}\n",
            "a.ts",
        )
        .unwrap();
        let mut store = Store::default();
        store.units.insert(
            "a.ts".into(),
            Unit {
                js: s.js,
                lines: s.lines,
                imports: BTreeMap::new(),
            },
        );
        let text = store.remap("x\n    at f (a.ts:2:2)\n    at g (other.ts:1:1)");
        assert!(text.contains("(a.ts:4:"), "{text}");
        assert!(text.contains("(other.ts:1:1)"), "{text}");
    }
}
