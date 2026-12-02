# 0345: Prefab files and link markers

Date: 2026-12-02. Status: accepted (CORE-4). Focuses 1 (modularity), 2 (limited context).

## Decision

- A prefab is a file, `*.prefab.json` (`format: "marionette.prefab"`, `version: 1`,
  `entities` in the scene entity shape, ids local to the file, the first entity is the root).
  It is checked against the registry like a scene, including local references and parent
  cycles. Errors have their own codes (`prefab.parse`, `prefab.shape`, `prefab.missing_file`,
  `prefab.cycle`, `prefab.missing_key`, `prefab.outside_ref`, `prefab.not_in_set`,
  `prefab.stale`).
- Scenes stay flat. A placed copy is ordinary entities, each with component
  `PrefabLink { prefab, key, root, overrides }`. Nothing is expanded at load, so capture,
  saves, snapshots, reload and late join treat copies like any other entity. Paths in
  `prefab` are relative to the folder of the file that holds the marker.
- Ownership is per component. `overrides` lists what a copy owns; the root's `Transform`,
  `ChildOf` and name always belong to the copy. `entity_update`, `component_set` and
  `component_remove` add what they set or remove to `overrides` (a removed component that is
  owned stays removed). Names of other entities follow the file.
- One helper, `marionette_core::copy`, copies entities to fresh ids and moves every
  `SceneRef` inside every value, found through reflection, so no component needs prefab
  code. A reference out of the copied set is refused. Scene composition (CORE-5) reuses it.
- Operations: `prefab_create` (an entity and its `ChildOf` descendants become a file and the
  first copy), `prefab_instantiate` with `file`, `prefab_status` (paged, default 20 rows),
  `prefab_sync` (rewrites components a copy does not own, adds entities the file gained,
  removes those it lost), `prefab_apply` (a copy becomes the file; its overrides are cleared).
  `observe_tree` shows a copy as one line with `prefab` and `copy_entities` unless `expand`.
  `project_validate` checks prefab files and reports missing files (error) and stale copies
  (warning).
- Nesting: an entity of a prefab file may carry its own `PrefabLink` to another file. When
  the file is read, those entities take every component they do not own from the inner file.
  A file that reaches itself is refused (`prefab.cycle`), as is a chain deeper than 16.
  `prefab_apply` keeps nested links and marks what now differs from the inner file as owned.

## Why

- Expanding at load would make the saved state differ from the file and give two places to
  edit. Markers keep one state; the operations do the bookkeeping at edit time.
- Per-component ownership is what an agent can reason about in one line; per-field ownership
  would need paths into every value.
- State hash: a scene with copies gives the same state, tick by tick, as the same scene with
  the markers taken out, apart from the markers themselves, which are saved components
  (test `copies_simulate_exactly_like_the_same_scene_without_markers`). The drift hash and
  every pinned hash are unchanged.

## Consequences

- Focus 2: a scene of 100 copies reads as 100 tree lines instead of hundreds, and one file
  edit plus one `prefab_sync` replaces an edit per copy. Focus 3: no cost at run time; a
  copy is checked at edit time like any edit (the test file that places 100 copies runs in
  about ten seconds in a debug build on a cloud container).
- Entities a nested inner file gains reach an outer file only when the outer file is made
  again or applied from a copy.

## Rejected

- A copy entity that holds only the link and is expanded into a hidden world: two worlds to
  hash and save, and every reader would need to know about it.
- Variants (a prefab based on another with changes): left to a later package; nesting covers
  composition.
