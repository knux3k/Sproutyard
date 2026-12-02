# 0346: Spawning prefabs while a game runs

Date: 2026-12-02. Status: accepted (CORE-4). Focuses 1 (modularity), 3 (performance).

## Decision

- Resource `PrefabSet { files }` lists the prefab files a scene may spawn (relative to the
  scene's folder). Every load (start, reload, restore, scene change, live edit) reads and
  checks them into `PrefabCache`, a runtime resource that is never saved or hashed; a bad or
  missing file fails the load with the file named. Packaging ships every file under the game
  folder already, and text files keep the assets they name (test
  `prefab_files_and_the_assets_they_name_are_shipped`).
- `marionette_core::prefab::spawn` (Rust) and `engine.spawnPrefab(file, {at, overrides,
  state}, name)` (scripts) make a copy with `PrefabLink` markers. `at` places the root,
  `overrides` replace whole root components and become owned, `state` is what the root's
  first `start` sees. The root comes back; the copy's other entities have the next ids. A
  file not in the set is refused (`prefab.not_in_set`) with the fix.
- `SpawnIds` moved from the script crate to core (`marionette_core::copy`), same name and
  value, so Rust code and scripts draw ids from one counter. The script crate re-exports it.
- A scene change now makes the new scene's folder the base for relative paths while the new
  scene loads (before, modules saw the old folder during the load and the new one after);
  a failed change puts the old folder back.

## Why

- Reading files during a tick would make a tick depend on the disk. Reading them at load
  makes a missing file a load error, and spawning a matter of copying data already in memory.
- One id counter keeps ids unique and deterministic whoever spawns.

## Consequences

- Proof: `examples/prefab-spawner.scene.json` places and removes whole copies; it gives the
  same hash twice (pinned in `script_e2e`), survives `save_write` and `save_load` mid-run
  (`save_ops`), and has stability mode `prefab-spawning`.
- A spawn copies the cached entities' JSON and types each value (a few small maps per copy).
  If a game spawns thousands per tick, keeping typed values in the cache is the next step.
