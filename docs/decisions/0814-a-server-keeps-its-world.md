# 0814: A server keeps its world in saves, and a loaded world starts with nobody in it

Date: 2026-12-24. Status: accepted. Package NET-19 (`roadmap/network-3.md`). On decisions
0076 (saves), 0572 (`serve`), 0811 and 0815.

## Problem

`serve` started from a scene and a seed and had no word about saves: a server that ran for
weeks lost its world on every restart, and a world could not move between a server, a hosted
session and single player.

## Decision

- `server.json` takes `save_dir` (the folder, relative to the project; absent: no saves),
  `save_slot` (default `world`), `save_every_s` (default 300; 0: only on stopping) and `load`
  (a slot in `save_dir` to start from instead of the scene's start). Saves go through
  `SaveWriter`: the tick pays for `Pending::capture` (its longest time is in the report), the
  writer's thread makes and writes the file with its backup. A clean stop (signal or
  `max_ticks`) saves the last tick and waits for the write. The status line carries
  `last_save` (tick, bytes, ms) and the report `loaded` and `saves`. `netplay host` takes
  `--load <slot>` and `--save-dir`.
- A loaded world is emptied of players: `engine_net::sim::forget_players` clears
  `NetPlayers` and every value, held press and queued event of a `p<slot>.<action>` action,
  so a world saved with players in it starts with none and each player joins by snapshot
  (0815). Single player calls the same function on the same file and starts from the same
  state hash (the report's `loaded.hash`). Actions without a player prefix are the world's.
- `netplay` turns on `save` in engine-cli: a server that cannot keep its world is not one.
- A returning player gets the world as it is, like any joiner; a rejoin within the grace keeps
  its slot (0577, unchanged).

## Proof

- `crates/engine-cli/tests/serve_saves.rs`: a server stopped by SIGTERM goes on from its save
  for an hour of game time (216,000 ticks) and ends on the hash of one unbroken run of the
  same length; the save opens in single player to the server's starting hash; a player joins
  the kept world and ends on the server's hash. A server saving twenty times a second is
  killed (SIGKILL) at five points and each time leaves a save that loads, from the slot or its
  backup, and a server goes on from it. (The torn-write cases themselves are the save store's
  test, `a_crash_between_the_two_renames_...` in engine-save.)
- `crates/engine-cli/tests/long_ticks.rs`: every scene of the hash set, started through a
  save at tick 2^32 and at 145,152,000 (four weeks at 60 a second), hashes the same on one
  thread and on four and moves one tick a step.

## Clocks kept in `f32`, far out

The simulation's clock is a `u64` of ticks; the clocks below are seconds in `f32`, which
holds whole sixtieths of a second only up to about 19 hours (2^23 / 120 s).

- Animation layer time (`AnimLayer::time`) wraps at the clip length (looping) or holds at
  its end: no limit.
- Time in an animation graph state (`AnimGraphLayer::time`) grows while a state
  lasts; after about 19 hours in one state it stops growing. Conditions on time in a state
  shorter than that are unaffected; longer ones never come true. Stated limit; deterministic
  on every machine.
- The renderer's shader time (`time`, `f32`, from the `f64` game time): at four weeks a step
  is 0.25 s, so time-animated shaders move in visible steps. Drawing only, not state. Fix
  (wrapping it at a period shaders agree on) is left to NET-24's run, which measures it.
- Particles and decals already use `f64` game time (0282); scripts get `f64` ticks.
