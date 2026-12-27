---
name: sproutyard-test-game
description: Test a game with scenario files (seed, ticks, input, assertions, reference image), input replays and seeded stability soaks. Use when behaviour changed, a test fails, a state hash differs between runs, or to check for crashes.
---

# Test a game

Runs are deterministic: the same scene, seed, ticks and input give the same state hash on
every machine. Tests rely on that, so a hash that moves is a bug to find, not noise.

## Scenario tests

One file per behaviour in `tests/<name>.test.json`:

```json
{
  "scene": "scenes/main.scene.json", "seed": 1, "ticks": 120,
  "input": "tests/jump.inputs.json",
  "assertions": [
    { "count": { "with": ["Camera"], "equals": 1 } },
    { "field": { "entity": 4, "path": "Position.x", "op": "gt", "value": 0 } }
  ],
  "image": { "reference": "tests/main.png", "camera": 1, "size": "320x180" }
}
```

Assertion kinds: `field`, `count`, `state_hash`, `event`. `input` and `image` are optional.
Run all with `sproutyard op test_run '{}' --json`; the result is data (`passed`, `failed`,
each assertion). Try one without a file by passing it inline as `scenario`.

Prefer `field` and `event` assertions for behaviour: they say what broke. Add a `state_hash`
only to pin a whole run, and expect to update it when behaviour changes on purpose.

## Input for tests

Play a live session (`session_start`, `session_step` with `events`), then
`session_record_save` writes a replayable `*.inputs.json`. From the command line:
`sproutyard run <scene> --headless --ticks 600 --seed 1 --input <file>` prints the hash.

## Seeing what a test sees

A failing scenario is easier to read with `observe_screenshot` on the same scene, seed and
`ticks` with `"debug": ["colliders", "nav"]` and `"labels": true` (skill
`sproutyard-inspect-scene`, step 6). Drawing never changes the state hash.

## When a hash differs between two runs

Run `state_bisect` with the two runs (`{"a": {"scene", "seed"}, "b": {...}, "ticks": N}`): it
finds the first tick that differs and returns the field diff and the module that owns each
type. `state_diff` compares two sessions, snapshots, save slots or scene files;
`state_hashes` gives a hash per type. Then look for, in order: wall-clock time, randomness
not from `engine.rand()`, state kept in module-level script variables, order taken from an
unordered map, and anything that depends on thread timing.

## Stability soak

`stability/suite.json` lists game modes (`format` `marionette.stability-suite`, `version` 1,
`seed`, and `modes`, each with `name`, `description`, `kind` `sim` or `render`, `scene`,
`random_input`, `fast_ticks`, `long_ticks`, `tick_budget_ms`). Each mode runs with seeded
random input and is checked for panic, hang, replay and snapshot determinism, time budget and
memory growth (on a noisy machine add `timing_runs`, up to 9: the run is played that often and each tick's fastest time is judged): `sproutyard stability --mode <name>`, add `--long` for a soak. Give every playable scene a
mode. A failure writes a crash report with a `reproduce` command and the exact input: run
that command first, it fails the same way.

## Automatic playtests

To learn whether a level can be won and where players die or get stuck, without writing an
autopilot: `playtest_run` with a goal file. Read `playtests.md` first.

## Checks

`project_validate` clean, `test_run` all passed, and the stability mode of every scene you
touched passes.
