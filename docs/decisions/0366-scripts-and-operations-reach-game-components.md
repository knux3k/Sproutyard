# 0366: Scripts and operations reach a game's declared components by name

Date: 2026-12-10. Status: accepted. Roadmap package SCR-5. Focuses 2 (limited context), 1
(modularity), 3 (performance).

## Context

Declared components (decision 0365) must work wherever a component name does: in scripts,
in scene edits and queries, and in the generated typings, without a second API to learn.

## Decision

- **Scripts**: `get`, `set`, `has`, `patch`, `engine.query`, `engine.spawn` and
  `engine.clone` (with overrides) take a declared name. The script host looks the name up in
  the world's declarations first, then the registry. Values cross as JSON text: a read
  always has every field, a write fills left-out fields from defaults, a wrong value throws
  `script.bad_value` with the field and the fix. Entity ids written by a script are not
  checked against the world (as for engine references).
- **Operations**: an agent checks a file with `Agent::registry_for(dir)`: the engine's
  registry (no copy) when the game declares nothing, else a registry built again with the
  declarations. `scene_validate`, `project_validate`, `scene_format`, every scene file edit,
  `script_check` (names and `tsc` declarations), `script_types` and `project_schema` use it;
  `observe_query` checks `with` and `select` against the world's own registry. A game that
  declares components takes the whole-scene path for file edits (the indexed path, decision
  0270, keeps the engine's registry).
- **Typings and schema**: the scene-file schema lists each declared component as a
  component (`x-sproutyard-game: true`, every field required, as a read gives them), so the
  typings generator types them like built-in ones. `GameData` is left out of both and of the
  `project_schema` names. `project_schema` answers the declared names under `game`.

## Costs

A tick of 1,000 scripts that read two declared components and write one: 26 ms in a debug
build; the release figure is checked by `game_component_budgets` (25 ms budget, CI scale
2). The JSON path is slower than the typed path of engine components (decision 0271); a
fast path can be added later against it.

Focuses: context (one name space, the same codes, typings from the file), modularity (no
Rust), performance (only games that declare pay, and only per call).
