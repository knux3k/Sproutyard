# 0882: State hashes copy and hash the scene text once

Date: 2026-12-24. Status: accepted. On decisions 0354, 0350. Focus 3 (performance).

## Problem

A run's final answer carries both the state hash and the content hash. On the 32x factory
scene (14,146 entities) that answer cost 72% of a one-tick run, more than loading the
scene. A callgrind count (release build with line tables, 1 tick) placed it in three steps:

- `Scene::to_text` built a `json!` document with `json!(e.components)`, which copies every
  component value into a second tree, writes it and frees it again (17% of the run).
- `Sim::hashes` put the same multi-megabyte text through SHA-256 twice, once per hash (25%).
- `scene::extract` asked every registered component type of every entity, although
  `scene::capture` had already been changed to ask only the types each archetype holds.

## Decision

- `Scene::to_text` serializes two small borrowing structs whose fields are in sorted key
  order, the order serde_json's `BTreeMap`-backed `Map` wrote. The bytes are the same; the
  test `scene_text` checks them against the old construction, and every pinned hash holds.
- `Sim::hashes` feeds the text to SHA-256 once and copies the hasher's state (about a
  hundred bytes) for the second hash, which then only takes its `tick=`/`rng=` tail.
- `extract` and `capture` share `ArchetypeTypes`: the registered types an archetype holds,
  worked out once per archetype and kept in registry order.
- `json_span::pointer` escapes while copying instead of making two strings per segment.

## Measured

32x factory, `factory-bench run --headless --ticks 1`, same result hash `4c7d9c26…`:

| | before | after |
|---|---|---|
| instructions (callgrind) | 7.77 G | 5.47 G |
| `Sim::hashes` | 5.61 G | 3.31 G |
| wall time, 5 runs | 0.97–1.05 s | 0.66–0.69 s |

The drift hash is unchanged.

## Left as is

- `Registry::to_json` writes each value to text and parses it back (31% of the run now).
  `serde_json::to_value` would widen `f32` to `f64` digits and move every hash; a serializer
  that keeps the short `f32` form is the next step if hashes of huge scenes matter.
- bevy_reflect formats an error message for each value without its own `Serialize`, then
  drops it (about 7% of the run). That is in bevy, not the engine.
