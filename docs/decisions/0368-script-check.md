# 0368: `script_check` finds the common script mistakes before a run

Date: 2026-12-02. Status: accepted. Package SCR-4. Focuses 2 (limited context), 1
(modularity).

## Context

A misspelled component name in a script shows only when the game runs and a `script_error`
event is read. The generated typings catch it, but only where `tsc` is installed.

## Options

1. Run only `tsc`. Needs Node, and slow for a one-word typo.
2. One oxc pass over each file (the parser the loader already uses) for the cheap mistakes,
   with `tsc` as an extra when it is there.
3. Type-check expressions ourselves. Large, and it would drift from `tsc`.

## Decision

Option 2: operation `script_check` (`crates/marionette-script/src/check.rs`, operation in
`crates/marionette-agent/src/script.rs`), and `project_validate` runs the same checks.

- Codes: `script.syntax`, `script.unknown_component`, `script.unknown_resource`,
  `script.unknown_engine_member`, `script.no_update` (entry scripts only), `script.module_state`
  (warning). The unknown-name codes carry the nearest name as the fix.
- A string is read as a component name when it is the first argument of `engine.query`, or
  of `get`, `set`, `has` or `patch` on any value and starts with an upper-case letter (so
  `map.get("key")` and `engine.jobs.get("Pos")` pass). Resource names are read from
  `engine.resource` and `engine.setResource`. Types of values are not followed: a name held
  in a variable is not checked.
- `engine` members are read from the `declare const engine` text of the typings, so the check
  cannot drift from them.
- Whole project: the scripts scenes name, and every file they import. `files` checks named
  files only. Output is paged (default 20) and bounded.
- `types: true` runs `tsc --noEmit --strict` over the checked files and the generated
  declarations (written to a temp folder), through `marionette_host::spawn`. No `tsc`: the
  output says types were not checked and why. `tsc` lines are capped at 200.

Focuses: context (a typo costs one short call, not a run), modularity (check lives in the
script crate; the agent crate only gathers files), performance (one parse per file, nothing
per tick), graphics (none).

## Consequences

Scripts in prefab files are checked through the scenes that hold copies. A new `engine`
member is picked up from the typings automatically. `scene::closest` is now public.
