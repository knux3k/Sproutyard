# 0470: Characters ride moving platforms

Date: 2026-12-02. Status: accepted. Package PHY-1. Focuses 1 (modularity), 3 (performance).

## Context

A character standing on a kinematic platform was not carried exactly: Rapier's controller
nudges a character by the platform's velocity from the last step, and only on the steps its
movement hits something, so a ferry slid out from under its rider (gap G7) and a stop left a
drift (gap G11). Kinematic platforms also got their next pose in scene id order, mixed in with
the characters, so a character with a lower id moved before its platform did.

## Options

1. Keep Rapier's nudge and make it exact (feed it this step's velocity). It still acts only
   when a cast hits something, and only on the tangent of each contact.
2. Move the character in the platform's frame: the controller moves it against the world as
   it is now (the platform where it stands), then the result is carried by the platform's
   rigid motion of this step, `next * cur⁻¹`. The turn about `up` turns the character too.
3. Make the character a child of the platform while it stands on it. Changes the hierarchy
   and the saved scene; leaving needs a re-parent.

## Decision

Option 2, opt-in through a new component `CharacterOptions { ride_platforms, ... }`.

- Kinematic bodies take their next pose from `Transform` in a pass before any character moves.
  Nothing a character does reads a next pose otherwise, so this changes no existing result
  (drift hash and proof games unchanged).
- The ground is found by one shape cast of 0.1 m down along `up` from the character's pose at
  the start of the step, only when the character has options and stood last step. Collisions
  reported by `move_shape` were not used: a character at rest is often grounded by Rapier's
  prediction without any reported hit.
- Kinematic ground moves by its own `next * cur⁻¹`; dynamic ground by its velocity at the
  character for one step (no turn); fixed ground does not move.
- Rapier's own kinematic nudge would carry the rider twice. A position-based body ignores a
  set velocity, so the ground body is switched to velocity-based with zero velocity for the
  one `move_shape` call and switched back with its velocity unchanged. Both types are
  kinematic: mass, contacts and the step's velocity (recomputed from the next pose) are the
  same. This is plain Rapier API on bodies, deterministic under `enhanced-determinism`.
- The character turns with the platform by the swing-twist part of the turn about `up`
  (3D and `PlanetCharacter`); 2D characters keep their rotation (the carry still moves them
  round a turning platform).
- `CharacterGround { entity, velocity }` is written each step for characters with options
  (hashed). In the air it holds the horizontal velocity kept from the platform when
  `keep_platform_velocity` is on; it is added to the movement until the character lands.

## Consequences

- A rider keeps its place within 1 cm over 600 ticks on a lift, a ferry, a turntable, a
  platform that stops dead, in 2D and on a round world
  (`crates/marionette-physics/tests/moving_platforms.rs`), and on five script-moved platforms
  in `examples/moving-platforms.scene.json` (`crates/marionette-cli/tests/moving_platforms.rs`).
- A carry can push a rider into a static wall by at most one step of platform motion; the
  controller separates it on the next step.
- Cost: one shape cast per character with options and, when riding a kinematic body, two
  body-type switches. Budget line `platform_rider_budgets` in `engine_budgets.rs`.
- One-way platforms (PHY-2) build on the same function.
