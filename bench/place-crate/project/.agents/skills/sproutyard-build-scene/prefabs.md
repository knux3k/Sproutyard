# Prefabs: one file, many linked copies

A prefab is a `*.prefab.json` file holding a root entity and its children. Copies in a scene
are ordinary entities with a `PrefabLink` (file, key in the file, copy root, owned
components). Paths are relative to the scene's folder.

1. Make one: build the thing in the scene (children hang from the root with `ChildOf`), then
   `prefab_create` with `scene`, `root` and `file`. References must stay inside the entities
   taken, or the call is refused with `prefab.outside_ref`.
2. Place copies: `prefab_instantiate` with `scene`, `file`, optional `at` (a `Transform`) and
   `name`. Every reference inside a copy points at that copy's own entities.
3. Change one copy: edit it as usual (`component_set`, `entity_update`). The edited component
   becomes the copy's own and `prefab_sync` leaves it alone. The root's `Transform`,
   `ChildOf` and name are always the copy's.
4. Change them all: edit the file (or change one copy and `prefab_apply` it), then
   `prefab_sync`. Copies gain entities the file gained and lose those it lost.
5. Check: `prefab_status` (paged) shows each copy as `current`, `stale`, `missing_file` or
   `bad_file`; `project_validate` reports missing files as errors and stale copies as
   warnings. `observe_tree` shows a copy as one line; pass `expand` to see all of it.

Prefabs inside prefabs work: create the outer one from a root whose children include a copy.
A file that contains itself is refused (`prefab.cycle`).

While the game runs: list the files in resource `PrefabSet` (`files`), then a script calls
`engine.spawnPrefab(file, { at, overrides, state }, name)`, which returns the root. To remove
a whole copy, destroy every entity whose `PrefabLink.root` is that root
(`engine.query("PrefabLink")`, then compare). A file not in the set throws `prefab.not_in_set`.
