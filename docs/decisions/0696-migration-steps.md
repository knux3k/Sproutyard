# 0696: Migration steps applied by the loaders

Date: 2026-12-09. Status: accepted. Package DOC-2. Focuses 1 (modularity), 2 (limited
context), 3 (performance).

## Context

The compatibility promise (0695) says a renamed or removed stable name needs a migration
and a warning for one release, but nothing read an old file as a new one: scenes refused
any version but 1 and an old component name was an unknown component. Game modules rename
their own types too, and their projects need the same path.

## Options

1. Aliases in the type registry: an old name looked up as the new entry. Covers component
   and resource names in scenes only; tests, prefabs and file versions need their own.
2. A table of steps over the file's JSON, applied before each loader reads it.
3. Versioned Rust types per format with `From` conversions. Exact, but a copy of every
   format per version and generics in every loader.

## Decision

Option 2. `engine_core::migrate` holds one table (`ENGINE`, a `static` slice) of `Step`s:
a tagged union (`RenameComponent`, `RenameResource`, `RenameKey`, `Version` with a plain
`fn(&mut Value)`) plus the engine version that made the change and the one that removes
the old form. A game module adds rows for its own renamed types with
`Registry::add_migration`; `Registry::migrations()` is the engine's rows, then the
modules'. `migrate::apply(kind, &mut doc, steps, upgrading)` is pure. Loaders apply the rows
whose old form still loads (`removed_in` not reached; version steps always): the scene
loader (`scene::load_warning`, used by `Sim`), prefab files, test files, and the engine's
rows for input maps, settings files and `marionette.json`.

A component rename changes entity keys in scenes and prefabs and the names in a test's
`count.with`, `where[].path` and `field.path`. When both names are present the file is
left alone and the old name is refused as unknown.

Warnings: one `migrate.deprecated` per file (every old name, its replacement and the
version that removes it) and one `migrate.old_version` for a format step, each with the fix
"run `project_upgrade` with `write: true`". `Sim::load_warnings` keeps the scene's,
`scene_run` returns them, `project_validate` reports them per file. Never per entity or per
tick.

## Consequences

- A renamed stable name adds its row in `ENGINE` beside its row in MIGRATIONS.md.
- The state hash of an old file equals the hash of the upgraded file: the step runs before
  anything is typed (proved in `tests/upgrade.rs`).
- Focus 3: with no rows, a load parses the same JSON once more into a `Value` only for
  input maps; scenes and prefabs were already parsed to a `Value`. A step is a key move.
- Focus 1: a game's module renames its own components the way the engine does.
- Not covered: prefab warnings during a scene load (the prefab loads, `project_validate`
  warns), names inside a prefab copy's owned list, and windowed runs (they load the same
  way but print no warning).
