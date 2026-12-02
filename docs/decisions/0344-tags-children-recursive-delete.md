# 0344: Tags, children and recursive delete

Date: 2026-12-02. Status: accepted. Focuses 1 (modularity), 2 (limited context). Roadmap
package CORE-3.

## Context

"All enemies", "everything under this door" and "delete this with its parts" come up in every
game, and the porting tables listed Unity tags, `GetChild`, `childCount` and Unreal actor tags
as gaps. Scripts could find one entity by name or all with a component; nothing listed
children, and a destroyed parent left its children behind (placing skipped them).

## Options

1. Tags as marker components (one registered type per label). Needs Rust per label.
2. A `Tags { tags: [String] }` component. Labels are data; one type.
3. For order: refuse an unsorted or repeating list, or sort it where values enter.

For deleting: remove only the entity (old), or the entity and its `ChildOf` descendants.

## Decision

- Option 2, `crates/marionette-core/src/tags.rs`. The list is kept sorted and without repeats,
  and an empty string is refused, by a value rule the registry runs on every value read from
  JSON (`Registry::set_check`, a plain function pointer per type, `CheckFn`). Scene files,
  operations, prefabs and script writes all pass through it, so two entities with the same
  labels hash the same and a script cannot write a list a later load would refuse. The rule
  sorts rather than refuses order, so `["b", "a"]` is accepted and stored as `["a", "b"]`.
  The script patch path (`set_value`) runs the same rule. Other types can use the hook later.
- Scripts: `engine.tagged(tag)` and `entity.children` in ascending id, `entity.hasTag(tag)`
  (binary search on the sorted list), `entity.parent` (null when none or when the parent is
  gone). Direct children only; deeper levels by walking.
- `engine.destroy` and `DestroyAt` take every descendant through `ChildOf` (all levels). The
  descendants join the same destroy round: everything due is sorted by id and each scripted
  entity gets `onDestroy` before any is removed, so a parent and its parts all go in the same
  tick, in id order. `hierarchy::descendants` builds the parent-to-children map only when
  something is due, and a world without `ChildOf` pays one empty query.
- `entity_delete` removes the entity and its descendants; `diff.removed` lists every id.
  `keep_children: true` removes only the entity: its direct children lose `ChildOf` and get
  their world placement as `Transform` (and `Position` if they have one), so they stay where
  they were. Literally keeping the old behaviour (refuse while a child refers to it) would make
  the flag useless. Other references to a removed entity still refuse the edit.
- `observe_query` takes `tag`; `observe_tree` takes `nest`, which orders entries depth first
  (children in id order right after their parent) with `parent` set on children. A child whose
  parent is not listed (a collapsed prefab copy) starts its own tree. Output stays one flat,
  paged list, so its size stays bounded.

## Consequences

- A scene without `Tags` or a destroyed parent computes exactly what it did: drift hash and
  pinned hashes hold. A scene that destroys a parent with children now loses the children too;
  no pinned scene did this.
- `Tags` is opt-in: no system reads it.
- Proof: `cargo test -p marionette-script --test tags`, `cargo test -p marionette-agent --test
  hierarchy` (delete with and without `keep_children`, file and session, tag filter, nested
  tree, empty string refused), `cargo test -p marionette-core --lib tags`.
