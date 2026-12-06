# 0673: Spawners kit with a pool of switched-off entities

Date: 2026-12-06. Status: accepted (KIT-5). Focuses 1 (modularity), 2 (limited context),
3 (performance).

## Decision

- The kit `spawners` has `spawner.ts` (a module the spawner's script imports) and
  `spawner_body.ts` (the whole script). A spawner is any entity with a script; it spawns a
  prefab from the scene's `PrefabSet` with `engine.spawnPrefab` at its own position plus `at`.
- Three ways to spawn: a timer (`every_seconds`, `wave_size` things each time, `times`
  timed spawns in all), the messages `spawn {n}` and `wave`, or both.
- `cap` is the most things alive at once and, with the pool, the most entities ever made. A
  spawn over the cap is skipped.
- Pool (`pool`, on by default): a released thing is switched off with `setActive(false)`
  (CORE-2) and kept in `free`; the next spawn picks the newest free one, moves it to the
  spawner, sets its `Velocity` to the parameter, adds 1 to `MotionSnap` (so smoothing does not
  draw a glide across the world) and switches it on. A reused thing with a script gets the
  message `spawned`, because its `start` does not run again. With `pool` off, release destroys.
- A thing leaves by `life_seconds`, by the message `release` (its own, or `{id}`), or by
  `release_all`. All state is in `self.state.spawner`, so saves, replays and hashes see it.

## Why

- Ids are never reused (SpawnIds), so a spawner that makes new things for ever grows ids
  and, until they are destroyed, memory. Switching off and reusing keeps both at the cap.
- The pool needs no engine change: CORE-2 and CORE-4 are what it needs.

## Rejected

- Destroying and spawning again every time: simplest, but ids grow with every spawn (10,000
  spawns would be 10,000 ids).
- Reusing by moving things far away and leaving them on: they would still cost physics and
  script turns.

## Consequences

- Cost (release build, 4-core cloud container): 100 spawners each spawning and releasing one
  a tick (1,000 live things with bodies) 8.8 ms p50 a tick, mostly the engine's per-call cost of
  setting components and bodies; one spawn each every 0.5 s 1.5 ms p50.
- The prefab must be listed in the scene's `PrefabSet`; `kit.json` says so.
- A game's thing that must forget its old state does so on `spawned`.
