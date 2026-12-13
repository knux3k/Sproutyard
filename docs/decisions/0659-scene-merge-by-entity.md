# 0659: Scenes merge by entity, component and field

Date: 2026-12-13. Status: accepted (package AI-4). Focuses 1 (modularity), 2 (agent use).

## Context

Several agents working on one game each take a branch, and most changes touch the main
scene. Scene files are canonical JSON, so a line merge often works, but not always: two
branches that each add an entity take the same next id (`entity_create` picks one more than
the largest), and git either joins two entities with one id or stops on lines that do not
conflict in meaning. The handoff skill told agents to take id ranges per claim by hand.

## Decision

- **`merge_scene`** (operation, in `crates/engine-agent/src/merge.rs`; named outside the
  `scene` group so the core tool listing, which every client loads, does not carry it: the
  driver and `ops_call` reach it): a three-way merge of
  `base`, `ours` and `theirs`. Each entity is one JSON value (`name`, `components`); a value
  is taken from the side that changed it, and two objects both sides changed merge key by
  key, down to fields. An entity or component added on both sides merges as if added to an
  empty one. A value changed two ways (also an edit against a delete) is a conflict, reported
  as `at` (a JSON pointer such as `/entities/4/components/Position/x`) with the base and both
  values; long values are shown by size only. A conflict is never decided by the merge:
  `resolve` takes `ours` or `theirs` per `at`.
- **Id collisions.** An id both sides added for different entities stays with ours; theirs
  takes the next free id above every id of the three scenes, in id order, and every
  reference to it on theirs moves with it. References are found through the types
  (`SceneRef` fields, as prefab copies find them, decision 0345): parents, prefab roots and
  any game field. A type the registry does not know is reported, since its references cannot
  be found. A prefab link's `key` is an id inside the prefab file and is not touched.
- **Validation.** The merged scene is validated; a reference to an entity the other side
  deleted and any other error is a problem. Without `keep_ours` nothing is written unless the
  merge is clean.
- **Merge driver.** `sproutyard scene merge %O %A %B` runs the operation with `keep_ours`:
  the file is always a valid scene (our value at each conflict), and the command exits 1
  with one `scene.merge_conflict` or `scene.merge_problem` line each, so git marks the file
  conflicted. `project_init` writes `.gitattributes` (`*.scene.json merge=sproutyard-scene`)
  and returns the one `git config` command; git keeps drivers out of the repository, so each
  clone runs it once.

## Rejected

- Conflict markers inside the scene file: the file would no longer parse, and every tool an
  agent would use to fix it refuses an invalid scene.
- Picking one side silently on a conflict (last writer wins): an agent's edit would vanish
  with no sign.
- Renumbering ours instead of theirs: ids on the branch being merged into would move under
  the agents working there.
- Id ranges per agent or per claim: each project would need a counter shared before
  branches exist, and the ids of different ranges still meet once a range is used up.
- A merge on the hosting site: hosting sites do not run merge drivers. Agents merge `main`
  into their branch locally first; the skill says so.

## Consequences

- Text merges of scenes are left to git only where the driver is off.
- Ids in values that are not `SceneRef` (a number in a script's own state) are not moved.
