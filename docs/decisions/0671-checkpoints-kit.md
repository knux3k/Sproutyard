# 0671: Checkpoints kit

Date: 2026-12-06. Status: accepted (KIT-3). Focuses 1 (modularity), 2 (limited context),
3 (performance).

## Decision

- The kit `checkpoints` has three scripts: `checkpoint.ts` (a pad that sends a tagged toucher
  the message `checkpoint {id, x, y, z}`), `respawn.ts` (a module the player's script
  imports) and `runner.ts` (the whole script for a test character).
- The player remembers the last checkpoint in `self.state.respawn` (`at`, `checkpoint`,
  `deaths`), so saves, replays and hashes see it. The start counts as checkpoint 0.
- A death is the message `died` (what the health kit sends), the message `respawn`, or
  falling below `kill_y`. A respawn puts the entity at the checkpoint plus `up`, sets its
  `Velocity` (default still) and emits `checkpoint.respawned`. Touching the checkpoint it
  already has emits nothing.
- What else a game resets is the game's: the player gets the message `respawned` and calls
  e.g. `health.revive`. The kit does not read the health kit's files (area rule: kits talk
  through messages).

## Why

- A fall below a height needs no other kit, so the kit works and is tested alone.
- Messages keep it from reaching into other kits; a game with another death source sends
  `respawn`.

## Rejected

- Calling the health kit from the respawn module: it would make the kits depend on each
  other's files.
- Moving a body with a physics reset call: the engine already places a dynamic body from a
  changed `Transform` and takes its `Velocity` from the component.

## Consequences

- A body without a `RigidBody` is moved by `Transform` only; its velocity is not touched.
- Cost: see `kit.json`.
