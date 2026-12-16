//! Where a job's imported files are found (decision 0369).
//!
//! The rules are SCR-2's for script files (decision 0361; the reference code is
//! `crates/engine-script/src/imports.rs`, which this crate cannot depend on because the
//! script crate depends on this one): an import is a relative path (`./x`, `../x`, with or
//! without `.ts`) that stays inside the project, the nearest folder at or above the scene's
//! folder holding `marionette.json`, else the scene's folder. File names are paths from the
//! scene's folder, `/`-separated and normalized, so one file has one name.
//!
//! The refusal codes are SCR-2's own strings ([`crate::codes`]), so an agent sees the same
//! code for the same mistake in a script and in a job.

use crate::codes;
use std::path::{Component, Path, PathBuf};

/// The folder imports may not leave, and the scene folder inside it.
#[derive(Debug, Clone, Default)]
pub struct Project {
    /// The project folder; `None` when the job was given as text with no folder (then every
    /// import fails with `script.import_missing`).
    root: Option<PathBuf>,
    /// The scene folder, as parts below the root.
    scene: Vec<String>,
}

impl Project {
    /// The project of a scene folder: the nearest folder at or above it holding
    /// `marionette.json`, else the scene folder itself.
    pub fn find(scene_dir: &Path) -> Self {
        // A game read from a mounted pack (a web page, decision 0754) has no folder on disk
        // to canonicalize: its words, folded, name it, and the pack answers `exists`.
        let abs = match std::fs::canonicalize(scene_dir) {
            Ok(abs) => abs,
            Err(_) if engine_host::files::mounted() => engine_host::files::normalize(scene_dir),
            Err(_) => {
                return Self {
                    root: Some(scene_dir.to_path_buf()),
                    scene: Vec::new(),
                };
            }
        };
        let root = abs
            .ancestors()
            .find(|a| engine_host::files::exists(&a.join("marionette.json")))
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
        Self {
            root: Some(root),
            scene,
        }
    }

    /// No folder: the job is compiled from text alone.
    pub fn none() -> Self {
        Self::default()
    }

    /// Parts below the root of `rel` taken from `base` (parts below the root); `None` when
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

    /// The file name of a file given as parts below the root.
    fn name(&self, parts: &[String]) -> String {
        let common = self.scene.iter().zip(parts).take_while(|(a, b)| a == b).count();
        let mut out: Vec<&str> = vec![".."; self.scene.len() - common];
        out.extend(parts[common..].iter().map(String::as_str));
        out.join("/")
    }

    fn parts(&self, name: &str) -> Option<Vec<String>> {
        Self::join(&self.scene, name)
    }

    /// The normalized name of a job path given relative to the scene folder; as written when
    /// it is outside the project (such a job compiles, but cannot import).
    pub fn entry_name(&self, path: &str) -> String {
        self.parts(path)
            .filter(|p| !p.is_empty())
            .map_or_else(|| path.to_string(), |p| self.name(&p))
    }

    /// Resolves `spec` imported by the file named `importer`. Errors are (code, why).
    pub(crate) fn resolve(&self, importer: &str, spec: &str) -> Result<String, (&'static str, String)> {
        if !(spec.starts_with("./") || spec.starts_with("../")) {
            return Err((
                codes::IMPORT_BARE,
                format!(
                    "`{spec}` is not a relative path; job files import only `./file` or `../file` inside the project"
                ),
            ));
        }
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
    }

    /// The text of the file named `name`, through the game's file layer.
    pub(crate) fn read(&self, name: &str) -> Result<String, String> {
        let Some(root) = &self.root else {
            return Err(
                "the job was compiled from text, not from a file, so it has no folder to import from".into(),
            );
        };
        let mut path = root.clone();
        for part in self.parts(name).unwrap_or_default() {
            path.push(part);
        }
        engine_host::files::read_to_string(&path).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(scene: &[&str]) -> Project {
        Project {
            root: Some(PathBuf::from("p")),
            scene: scene.iter().map(|s| s.to_string()).collect(),
        }
    }

    /// The same cases as SCR-2's resolver test (`engine-script`, `imports.rs`).
    #[test]
    fn names_follow_the_script_rules() {
        let p = project(&["scenes"]);
        assert_eq!(p.entry_name("./a.job.ts"), "a.job.ts");
        assert_eq!(p.resolve("a.job.ts", "./lib/h").unwrap(), "lib/h.ts");
        assert_eq!(
            p.resolve("lib/h.ts", "../../shared/m.ts").unwrap(),
            "../shared/m.ts"
        );
        assert_eq!(
            p.resolve("../shared/m.ts", "../scenes/a.job").unwrap(),
            "a.job.ts"
        );
        assert_eq!(
            p.resolve("a.job.ts", "../../x").unwrap_err().0,
            codes::IMPORT_OUTSIDE
        );
        assert_eq!(p.resolve("a.job.ts", "lodash").unwrap_err().0, codes::IMPORT_BARE);
        assert_eq!(p.resolve("a.job.ts", "/abs/x").unwrap_err().0, codes::IMPORT_BARE);
        assert!(Project::none().read("x.ts").is_err());
    }
}
