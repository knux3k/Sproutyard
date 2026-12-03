# 0643: Frozen fixtures for every file format

Date: 2026-12-03. Status: accepted. Focuses 1 (modularity), 2 (limited context).

## Context

The compatibility promise (0695) says a game made today still loads after an engine update.
Nothing held it by machine for the files themselves: a changed reader could refuse yesterday's
scene and every test would pass, because every test builds its own current-shape file.

## Options

1. Fixtures per crate, next to each reader. Nobody sees the whole list, and a new format is
   easy to forget.
2. One folder, `crates/marionette-cli/tests/frozen/`, a manifest with SHA-256 of each file,
   and a test that scans the code for format constants.
3. Generate old files from old engine versions at test time. Needs the old code kept around.

## Decision

Option 2. One file per format and version, named `<name>.v<N>.<ext>`, copied from a real file
(an example, a proof game, a test fixture) when that version was current. The test fails when
a fixture is edited, unlisted or missing; when a `*FORMAT` or `*MAGIC` string constant in any
crate's `src/` has neither a fixture nor an `exempt` row with a reason; when the scene,
prefab or save version constant moves without a fixture of the new number; and when the
engine stops loading one. Loading uses the real readers: `project_validate` and `test_run`
for scenes, prefabs, tests and the project file, the input, save, settings, recipe and
provenance parsers, and two pinned runs (a scene alone, a scene with a recording) whose state
hashes are in the manifest. The generate cache key is pinned through its input document: a
changed derivation makes every game pay for its cache again.

Fixtures only cover formats the engine reads or keeps. `marionette-perf/1` is exempt: a report
holds timings and the class of machine, and none belongs in the repository.

Rust code rules: no `unsafe`, `unwrap` only in the test, no clones. The only new dependency is
the providers crate as a dev dependency of the CLI, for the key's `Kind` type.

## Consequences

A format change adds a fixture, a migration and a manifest row, and never touches an old
file (DOC-2 builds the loader steps on top of this). Four small formats (brief, interview,
material, the importer's prefab) have a fixture and a format check but no reader run: their
crates are not dependencies of the CLI. Deleting a fixture together with its manifest row
passes the test; review is the guard for that. Cost: about 0.6 seconds of test time.
