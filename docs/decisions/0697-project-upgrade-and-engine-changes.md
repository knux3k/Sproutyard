# 0697: Upgrading a project and asking what changed

Date: 2026-12-09. Status: accepted. Package DOC-2. Focuses 1 (modularity), 2 (limited
context).

## Context

With migration steps (0696) an old project loads, but stays old: the warning repeats on
every load and the old name stops loading one release later. An agent moving a game to a
newer engine also needs to know, before it starts, which breaks touch this project, not
the whole changelog.

## Decision

- `project_upgrade`: finds the project's scenes, prefabs, tests, `marionette.json`, input
  maps and settings files (by suffix, then by `format`), applies every row of
  `Registry::migrations()` including those past their removal, and lists the changed files
  with one line per step. A dry run by default. With `write`, it records validation and
  tests (`project_validate`, every `tests/*.test.json`), rewrites only the changed files
  (scenes and prefabs in canonical form when they load, other files as pretty JSON), writes
  this engine's version into `marionette.json` when the recorded one is older or missing,
  then validates and tests again and returns `before`, `after` and `ok` (no new invalid
  file and no new failing test). It does not roll back: the project's version control does.
- `engine_changes`: rows of MIGRATIONS.md (built into the binary) and module rows whose
  version is after `from` (default the version in `marionette.json`, else 0.0.0) and up to
  `to` (default this engine). Each row says where the project uses it: the first project
  text file (JSON, scripts, docs) that names the entry's name as a whole word. Unused rows
  are counted and listed only with `all`. Lists stop at 30 entries.
- A made game records its engine: `project_init` and the starter write `"engine"` into
  `marionette.json`.

## Consequences

- An agent updating the engine pin runs `engine_changes`, then `project_upgrade`, then
  `project_upgrade` with `write`; the before and after numbers say whether the game still
  works.
- The proof games have no old names: a dry run lists nothing (a test checks).
- Name matching is textual: a common word as an op name could show as used when it is not.
  The row is still correct; only `used_in` over-reports.
- Focus 2: both outputs are bounded and line-per-change; nothing reads the whole surface.
  The tool listing grows by about 3.1 KB (1.65 KB in the core preset, where `project_upgrade`
  sits with the other `project_` operations); the pinned limits in `output_budget.rs` rose
  by that much, after the field notes were cut.
