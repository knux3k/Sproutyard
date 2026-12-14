# 0543: Unity prefabs keep their hierarchy; Unity scenes become scene files

Date: 2026-12-14. Status: accepted. Focuses 1 (modularity), 2 (tokens), 4 (graphics),
3 (performance). Roadmap package AST-3.

## Context

Decision 0040 flattened a Unity prefab into `prefab.json` (format `marionette.prefab/1`) with
transforms relative to the prefab root, because the engine had no parent-child placement.
`ChildOf` (decision 0272) and native prefab files (decisions 0345 to 0347) now exist, and
Unity scene files (`.unity`) were not read at all.

(Draft: completed with the package.)
