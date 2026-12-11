//! Job TypeScript: a typed, numbers-only subset of TypeScript compiled to WebAssembly and run
//! as deterministic data-parallel jobs (decision 0030; guide in `docs/ai/JOBS-TS.md`).
//!
//! Scripts (`engine-script`) are interpreted and touch entities one at a time. Hot loops
//! over many items (particles, crowds, factory machines, belt slots) are written instead as
//! job functions over typed arrays:
//!
//! ```ts
//! export function integrate(pos: Float32Array, vel: Float32Array, dt: number): void {
//!   for (let i = 0; i < pos.length; i++) {
//!     pos[i] = pos[i] + vel[i] * dt;
//!   }
//! }
//! ```
//!
//! The compiler ([`compile`]) turns the file into a WebAssembly module; [`JobProgram`] runs
//! an exported function over chunks of the arrays on the [`engine_jobs::Jobs`] pool,
//! each chunk in its own sandboxed instance. The same file is also valid TypeScript that a
//! JavaScript engine runs with bit-identical results (`Float32Array` rounding included),
//! which the tests check against the script interpreter.
//!
//! A job file may import functions and constants from other job files by relative path
//! (decision 0369, the rules of script imports): [`compile_in`] compiles them into the job's
//! one module, so a job stays one module with the same exports.
//!
//! Hot reload: [`JobLibrary`] keeps compiled files by path and recompiles the ones whose
//! text, or the text of a file they import, changed; a file that no longer compiles keeps
//! its last good version.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]
// Errors are `Diagnostic`s returned by value, as elsewhere in the engine; they are rare and
// carry the data an agent needs, so their size does not matter.
#![allow(clippy::result_large_err)]

pub mod compile;
pub mod imports;
mod runtime;
pub mod scene;

pub use compile::{
    Compiled, Elem, FunctionInfo, ParamType, Safety, SourceFile, codes, compile, compile_in, compile_with,
};
pub use imports::Project;
pub use runtime::{Arg, DEFAULT_TIME_LIMIT_MS, JobProgram, signature};
pub use scene::{JobSchedule, JobStep, JobsModule};

use bevy_ecs::prelude::Resource;
use engine_core::Diagnostic;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// TypeScript declarations for editors and `tsc` (the job prelude). A job file type-checks
/// with `tsc --noEmit --lib es2020 jobs.d.ts my.job.ts`.
pub const PRELUDE_DTS: &str = include_str!("jobs.d.ts");

/// Compiled job files by path, with hot reload.
#[derive(Resource, Default)]
pub struct JobLibrary {
    root: PathBuf,
    /// Where imported files are found (the project around `root`).
    project: Project,
    entries: BTreeMap<String, Entry>,
}

struct Entry {
    /// The job file's text the program was compiled from; the texts of its imported files
    /// are in the program ([`JobProgram::imported`]). Together they are the compile key.
    source: String,
    program: Arc<JobProgram>,
    /// Problems of the newest text, when it did not compile (the old program still runs).
    pending: Vec<Diagnostic>,
}

/// What [`JobLibrary::reload`] did with one file.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Reloaded {
    pub path: String,
    /// `unchanged`, `reloaded` or `failed` (the previous version keeps running).
    pub status: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<Diagnostic>,
}

impl JobLibrary {
    /// Paths are resolved against `root` (usually the scene's directory).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            project: Project::find(&root),
            root,
            entries: BTreeMap::new(),
        }
    }

    fn compile(&self, source: &str, path: &str) -> Result<JobProgram, Vec<Diagnostic>> {
        JobProgram::compile_in(source, path, Safety::Checked, &self.project)
    }

    /// True when the job file and every file it imported still have the texts `entry` was
    /// compiled from. An imported file that cannot be read counts as changed (the compile
    /// then reports it).
    fn current(&self, entry: &Entry, source: &str) -> bool {
        source == entry.source
            && entry
                .program
                .imported()
                .iter()
                .all(|f| self.project.read(&f.name).is_ok_and(|text| text == f.text))
    }

    fn read(&self, path: &str) -> Result<String, Vec<Diagnostic>> {
        engine_host::files::read_to_string(&self.root.join(path)).map_err(|e| {
            vec![
                Diagnostic::error(codes::READ, format!("cannot read the job file: {e}"))
                    .file(path)
                    .fix("paths are relative to the scene directory"),
            ]
        })
    }

    /// The program for `path`, compiling it on first use.
    pub fn get(&mut self, path: &str) -> Result<Arc<JobProgram>, Vec<Diagnostic>> {
        if let Some(e) = self.entries.get(path) {
            return Ok(Arc::clone(&e.program));
        }
        let source = self.read(path)?;
        let program = Arc::new(self.compile(&source, path)?);
        self.entries.insert(
            path.to_string(),
            Entry {
                source,
                program: Arc::clone(&program),
                pending: Vec::new(),
            },
        );
        Ok(program)
    }

    /// Re-reads every loaded file and the files it imports, and recompiles each job whose
    /// text or any imported text changed, so editing a shared helper recompiles every job
    /// that reaches it. A file that fails keeps its previous program; its errors are
    /// reported here and by [`JobLibrary::pending`].
    pub fn reload(&mut self) -> Vec<Reloaded> {
        let paths: Vec<String> = self.entries.keys().cloned().collect();
        let mut out = Vec::new();
        for path in paths {
            let result = self.read(&path).and_then(|source| {
                if self.entries.get(&path).is_some_and(|e| self.current(e, &source)) {
                    return Ok(None);
                }
                let program = self.compile(&source, &path)?;
                Ok(Some((source, program)))
            });
            let Some(entry) = self.entries.get_mut(&path) else {
                continue;
            };
            let (status, errors) = match result {
                Ok(None) => ("unchanged", Vec::new()),
                Ok(Some((source, program))) => {
                    entry.source = source;
                    entry.program = Arc::new(program);
                    entry.pending.clear();
                    ("reloaded", Vec::new())
                }
                Err(errors) => {
                    entry.pending = errors.clone();
                    ("failed", errors)
                }
            };
            out.push(Reloaded { path, status, errors });
        }
        out
    }

    /// Errors of files whose newest text did not compile.
    pub fn pending(&self, path: &str) -> &[Diagnostic] {
        self.entries.get(path).map_or(&[], |e| &e.pending)
    }

    /// The directory paths are resolved against.
    pub fn root(&self) -> &Path {
        &self.root
    }
}
