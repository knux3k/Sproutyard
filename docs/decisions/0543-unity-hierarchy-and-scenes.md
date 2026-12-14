# 0543: Unity prefabs keep their hierarchy; Unity scenes become scene files

Date: 2026-12-14. Status: accepted. Focuses 1 (modularity), 2 (tokens), 4 (graphics),
3 (performance). Roadmap package AST-3.

## Context

Decision 0040 flattened a Unity prefab into `prefab.json` (format `marionette.prefab/1`) with
transforms relative to the prefab root, because the engine had no parent-child placement.
`ChildOf` (decision 0272) and native prefab files (decisions 0345 to 0347) now exist, and Unity
scene files (`.unity`) were not read at all.

## Options

1. Replace `prefab.json` with a native file. Every library prefab imported before would need
   a re-import, and `prefab_instantiate` with `prefab` would change what it places.
2. Write a native file beside `prefab.json` and let the caller choose (`linked`); scenes reuse
   the same tree builder and become scene files written into a project by a new operation.
3. Expand scenes into prefabs. A scene has many roots, lights and settings that are not one
   template.

## Decision

Option 2.

- The prefab tree builder (nested prefabs, variants, overrides, stripped objects) is shared by
  prefabs and scenes; a scene has several roots, ordered by its `SceneRoots` list (2022 and
  later), else by `m_RootOrder`.
- Every child gets a `ChildOf` whose local placement is computed from the final transforms of
  child and parent (the exact inverse of the engine's placement), so what the converter adds
  for Sproutyard (a model's half turn, the 10 m plane, the 2 m cylinder) never moves the
  children. A dynamic rigid body under a parent stays free, as in Unity. Unity's own inactive
  flag becomes `Inactive`.
- Imported prefabs gain `unity.prefab.json` (format `marionette.prefab` version 1, ids are the
  flat file's keys); `prefab_instantiate` with `linked` rewrites its `library:` references to
  copied files, writes it under `assets_dir` and places linked copies. Without `linked` nothing
  changes.
- Imported scenes are assets of kind `scene` (`unity.scene.json` and the sidecar `unity.json`
  with scripts for `port_scan`, unmapped components and notes per entity). `library_scene`
  writes one into a project, validated, with its library files and licence records.
- Newly mapped: point and spot lights, cylinder and capsule meshes, audio sources (with the
  sound asset, decision 0545), animators whose object has an imported model (`AnimGraph`,
  decision 0544), and the scene's ambient light, fog and sun shadows from `RenderSettings`.

## Focuses

Modularity: nothing changes for scenes that do not use it; import code only. Tokens: the
scene file holds only engine components; Unity detail goes to the sidecar, read on demand, and
`library_scene` answers in a few lines. Performance: import time only; a placed scene is plain
entities. Graphics: the round trip is proved by a reference image (`unity-yard.png`).
