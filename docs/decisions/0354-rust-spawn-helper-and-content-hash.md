# 0354: Rust spawn helper and a content hash

Date: 2026-12-06. Status: accepted (CORE-9). Focuses 1 (modularity, including custom code),
2 (limited context).

## Decision

- `marionette_core::copy::spawn_scene_entity(world, name) -> (Entity, SceneId)` spawns an
  empty scene entity with a fresh id from `SpawnIds`, the counter scripts and prefab copies
  already use (decision 0345 moved it to core). It works in a build without the script
  feature. It returns the `Entity` as well as the id, because Rust code inserts its own
  components next; it finds the largest live id by visiting every scene entity, so a caller
  that spawns many at once takes a block with `take_ids` instead.
- `Sim::content_hash` is `state_hash` without the tick counter: the canonical scene text and
  the RNG state. `Sim::hashes` returns both from one snapshot. `state_hash` keeps its bytes
  exactly (the two pieces after the scene text are fed separately, which SHA-256 cannot tell
  apart), so no pinned hash moves.
- `session_snapshot` and `scene_run` answer `content_hash` beside `state_hash`. Other
  answers (`session_step`, `session_start`, `session_restore`) stay as they are, to keep
  answers short (AI-2).

## Why

- A Rust module that spawns with its own ids collides with script ids sooner or later, and a
  game without scripts had no public way to take an id. One counter for every route keeps ids
  unique and saved.
- Comparing two worlds reached by different routes (a script and a Rust module, or a replay
  with a pause) failed on the tick counter alone. Leaving the RNG in keeps "same content"
  strict: a world that drew different random numbers is not the same world.

## Alternatives

- Return only the `SceneId`, as the package first said: the caller would search the world for
  its own entity. Rejected.
- Keep a live index of ids in a resource so the helper costs nothing per call: a second
  bookkeeping path beside the scripts' index, for a helper meant for occasional spawns.
  Rejected for now; `take_ids` covers bulk spawns.
- Leave the RNG out of the content hash too: two worlds with different future random draws
  would compare equal. Rejected.
