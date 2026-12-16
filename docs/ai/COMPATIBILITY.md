# Compatibility promise

What the engine promises to a game built on it, and how a change keeps that promise
(decision 0695). Read it before you rename, remove or change the shape of anything below.
The machine check is the surface file [reference/surface.txt](reference/surface.txt) and
the migrations table [MIGRATIONS.md](MIGRATIONS.md).

## To whom

To every game project and agent that uses the engine from outside this repository: a game
pinned to an engine commit or version must still load, run and hash the same after it
moves to a newer one, or be told exactly what to change. Code inside this repository (the
proof games, examples, tests) is updated in the same pull request and gets no promise.

## What is promised

| Surface | Names live in | Level | How a change is made |
| --- | --- | --- | --- |
| Scene format (`version`, entity list, component map) | `crates/engine-core/src/scene.rs` | stable | A new version number with a migration step; the old version still loads (DOC-2). |
| Component and resource names, fields, field types | [components](reference/components.md), `sproutyard schema` | stable | Add a new optional component beside the old one; never add a field to an existing one (it changes every hash). |
| Operation names, inputs, outputs, read-only or mutating | [operations](reference/operations.md), `sproutyard ops` | stable | Add an optional input field or an output field freely; anything else is a new operation. |
| Error codes (`pub mod codes`, `Diagnostic::error`) | the crates' `codes` modules | stable | A new code for a new meaning; an existing code never changes meaning (RULES.md rule 11). |
| CLI subcommands and flags | [CLI](reference/cli.md) | stable | Add a subcommand or an optional flag freely. |
| Script API (`engine`, `Entity`, hooks) and the job prelude | [sproutyard.d.ts](reference/sproutyard.d.ts), [jobs.d.ts](reference/jobs.d.ts) | stable | Add a member or an optional trailing parameter freely; any other signature change needs a migration line. |
| Save files (header, format number) | `crates/engine-save/src/format.rs` | stable | A save written by an older engine loads; a game's own save versions migrate (SaveFormat). |
| Mod files: `mod.json`, data patches, mod packs `<id>.pack` (pack format version 1) | `crates/engine-mods/src/`, `crates/engine-host/src/pack.rs` | stable | Add a manifest key freely; a new pack version still opens version 1 packs (decision 0629). |
| Package settings (`marionette.json` `package`) | `crates/engine-package/src/lib.rs` | stable | Add a key freely; a renamed key is read under both names for one release. |
| Rust surface for game modules (`engine-sdk`: `Module`, `Engine`, `op`, `Diagnostic`, ...) | `crates/engine-sdk`, lines `rust engine_sdk::...` of the surface file | stable | Add a name freely; a rename or removal needs a row in MIGRATIONS.md (decision 0698). |
| Any other `pub` item of the crates | the crate roots | experimental | Not in the surface file; becomes stable when `engine-sdk` offers it. |
| Text of messages, fixes, descriptions, report layouts | everywhere | not promised | Change freely. Agents match codes and fields, never message text. |

The proof of the file rows above is [`crates/engine-cli/tests/frozen/`](../../crates/engine-cli/tests/frozen/):
one frozen file per format and version, pinned by SHA-256, loaded by the real readers on every
test run (decision 0643). A format change adds a fixture and never edits an old one.

Anything marked experimental may change shape in any release without a migration. Build on
it only when you accept that.

## Changing a stable name

Adding is free: a new component, operation, field in an output, optional input field, CLI
flag, script member or error code. A rename, a removal, a changed type, an optional field
made required or a new required input is a break, and needs, in the same pull request:

1. A row in [MIGRATIONS.md](MIGRATIONS.md) naming the old surface entry, the engine version
   it changes in and what a game does about it.
2. A warning with a code, the replacement and the version of removal, for one release, while
   the old name still works: a row in `engine_core::migrate::ENGINE` (below).
3. A line under **Changed** or **Removed** in `CHANGELOG.md` that names the old entry.

Before 1.0 a minor version (0.x) may break, but only this way: never quietly.

## Hashes

- The same engine version gives the same state hash for the same scene, seed and inputs on
  every supported machine (ARCHITECTURE.md, determinism rules).
- A new version may change the hash of a scene that uses a changed feature, never without a
  note: the commit and PROOFS.md say which hash changed and why (RULES.md rule 10). A scene
  that uses none of the changed features keeps its hash; the drift hash is the canary.
- Reference images follow the same rule as hashes.
- Hashes are not promised across engine versions for a changed feature, so a game that pins
  hashes in its tests re-records them after an update that names its features.

## Experimental items

The list is `engine_core::compat::EXPERIMENTAL`, in surface keys. Experimental items carry:

- `"x-sproutyard-experimental": true` in `sproutyard schema` (components and resources);
- an `Experimental.` line in the reference pages and `(experimental)` in the operation
  table;
- `[experimental]` after their line in the surface file. The surface check skips them.

A new item may start experimental. Moving it to stable is removing it from the list (a
release note); moving a stable item to experimental is a break and follows the rule above.

## The surface file

`sproutyard docs` writes [reference/surface.txt](reference/surface.txt): one line per
promised name, `<kind> <name>[.field][?][: shape]`, sorted. Kinds: `format`, `component`,
`resource`, `op`, `cli`, `script`, `jobs`, `error`. `?` marks an optional input field.

Before it writes, it compares the new list with the committed one. An entry that disappears
or changes shape without a matching row in MIGRATIONS.md is refused with
`docs.surface_break`, listing each entry; `sproutyard docs --check` (a test) fails the same
way. A row matches an entry when its key equals the entry's key or is a prefix of it at a
`.` or a space (a row for `component Foo` covers all of Foo's fields). The test also checks
that every row's old name appears in `CHANGELOG.md`. Additions are written to the file in the
same pull request; never edit it by hand.

## Migration steps and upgrading a project

`engine_core::migrate` (decision 0696) is one table of steps over a file's JSON: a renamed
component, resource or top-level key, or a format version `n` to `n + 1`. Each row names
the version that made the change and the one that removes the old form. Loaders of scenes,
prefabs, tests, input maps, settings and `marionette.json` apply it in memory and warn once
per file (`migrate.deprecated`, `migrate.old_version`); `scene_run` and `project_validate`
return the warnings. A game module adds rows for its own renamed types with
`Registry::add_migration`.

Moving a game to a newer engine (decision 0697): `engine_changes` lists the breaks since the
version in `marionette.json` that the project names; `project_upgrade` lists the file
changes, and with `write: true` rewrites them and reports validation and tests before
against after. Made games record their engine version in `marionette.json`.

## Checklist for a package that changes a format

1. Is it an addition? Then run `sproutyard docs` and commit the surface file.
2. Otherwise: migration row, a step in `migrate::ENGINE`, changelog line, then `sproutyard docs`.
3. A changed hash or reference image: say so in the commit and PROOFS.md.
4. Unsure whether an item is stable: look for `[experimental]` in the surface file.
