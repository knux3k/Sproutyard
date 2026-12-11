# 0369: Imports in job TypeScript

Date: 2026-12-11. Status: accepted. Package SCR-6. Focuses 1 (modularity), 2 (limited
context), 3 (performance).

## Context

SCR-2 (decisions 0361 and 0362, and the scripting roadmap page) gave script files relative
imports and left jobs out, because a job is compiled to WebAssembly by its own compiler
(`crates/engine-jobs-ts`). Two jobs that need the same helper each carry a copy. The package
asked that "a cycle and a missing file fail with SCR-2's codes", but SCR-2 has no cycle code
and allows cycles (decision 0361; `crates/engine-script/tests/imports.rs`, "A cycle: each
file imports the other"). The project owner answered that open question on 2026-12-11:
allow cycles, as scripts do.

## Decision

- **Rules and codes are SCR-2's.** Relative paths only (`./x`, `../x`, with or without
  `.ts`), inside the project: the folder holding `marionette.json`, else the scene folder.
  Refusals reuse SCR-2's code strings, each naming the importing file, line and column:
  `script.import_missing`, `script.import_outside`, `script.import_bare` (packages, absolute
  paths), `script.import_dynamic` (`import()`, also in a job without other imports, which
  gave `jobts.unsupported` before). No new code is promised; the surface file lists each
  code once. The resolver is a copy of SCR-2's (`crates/engine-jobs-ts/src/imports.rs`, with
  the same test cases) because the script crate depends on the job crate, not the other way.
- **Read first, then compile.** `compile_in` reads the job and every file it reaches,
  breadth first and each once, through `engine_host::files`, into one oxc arena, and reports
  every import refusal before compiling anything. `import type` and imports whose names are
  all `type` are never read, as in SCR-2.
- **One module, names per file.** Every file's functions join the job's one WebAssembly
  module, the job's own functions first, so a job without imports compiles to the same
  bytes as before (checked for the five job files in the repository, checked and
  unchecked, and by `a_job_without_imports_compiles_to_the_same_bytes_from_text_and_from_its_folder`).
  Each file keeps its own names: it sees its own functions and constants and the names it
  imports, so a helper's private function never clashes with the job's. A name declared
  twice in one file, an import included, is `jobts.top_level`; importing a name the file
  does not export is `jobts.unknown_name`. Helpers export with `export function` and
  `export const` (now allowed in any job file). The module's exports and
  `JobProgram::functions` are the job file's own: imported functions are not exported.
- **Cycles compile.** Each file is merged once. Functions compile after every signature of
  every file is known, and constants are plain numbers, so no file depends on another's
  load order and a cycle needs no special case.
- **Errors in helpers name the helper.** Compile errors carry the helper's file and line.
  A run-time trap line carries the file index: `index << 20 | line`; the job file (index 0)
  keeps the plain line, which keeps existing modules byte-for-byte the same. A job may
  import at most 2,047 files.
- **The compile key covers every imported file.** `Compiled::imported` keeps the name and
  text of each imported file; `JobLibrary::reload` recompiles a job when its own text or
  any imported text changed (an imported file that cannot be read counts as changed), so
  editing a helper recompiles every job that reaches it; a job that fails keeps its last
  good version, as before. `jobs_check` and `jobs_run` read imports from the project.
- `compile` and `compile_with` keep their signatures and compile from text with no folder:
  a value import fails there with `script.import_missing`.

## Why

Following SCR-2 exactly means one set of rules and codes for an agent to learn, and the
owner chose it. Merging into one module, instead of linking modules at run time, keeps a
job one sandboxed instance per chunk with direct calls between files, so run time does not
change.

## Rejected

- Refuse cycles with a new code `jobts.import_cycle`: a second rule set for no gain, since
  functions and constants have no load order.
- Give a cycle an existing SCR-2 code: changes what that code means (RULES.md rule 11).
- Link one module per file at run time: calls between instances go through the host, and a
  job would no longer be one module with the same exports.

## Consequences

Modularity: a hash, noise or clamp helper lives in one file for every job. Limited context:
an agent reads and changes one copy. Performance: no change at run time; the job benchmark
(`jobs_ts_bench`, release, 1,000,000 particles) gave the same numbers before and after
within noise, and existing job modules are byte-identical. Compile time grows by one syntax
walk per file. Graphics: not touched. No `unsafe`; oxc's `ast_visit` feature is turned on
in this crate (the script crate already builds it).
