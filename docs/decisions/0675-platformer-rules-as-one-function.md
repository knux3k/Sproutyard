# 0675: Platformer movement rules as one function over plain numbers

Date: 2026-12-06. Status: accepted. Package KIT-7. Focus 1 (modularity, including custom
code) first, focus 3 (performance) second.

## Context

The platformer kit has to run on the engine's 2D `CharacterController` (PHY-1, PHY-2), and
the platformer starter template has to use it with unchanged level proofs. The template does
not use engine physics: its script walks a box through its own tile map, and its autopilot's
proofs (win tick and path on every level) depend on that collision bit for bit. The
controller itself knows one walking speed, one jump speed and one gravity, and jumps only
from the ground.

## Decision

1. **The rules are one function, `step(move, pad, touch, params, dt)` in `move.ts`.** It
   reads the controls of the tick and what the body touched after the last move (ground,
   a wall side, a ceiling) and writes the new `vx`, `vy`. It makes no engine call. Every
   rule is a few lines over plain numbers, in the order the template used: run, coyote
   and buffer, jump or wall jump, jump cut, dash, wall stop, gravity, wall slide. A feature
   whose speed is 0 is skipped, so with wall slide, wall jump and dash off the arithmetic is
   the template's own, operation for operation.
2. **The engine driver is `platformer.ts`.** Ground is `CharacterState.grounded`. A wall
   or a ceiling is looked for only when the last move went less than half as far as the
   speed asked (or, still in the air, against the wall touched a tick ago: a wall slide),
   and then one `engine.shapeCast` of a box a little smaller than the body, 8 cm out, says
   whether something is there (one-way platforms are neither). Casting three ways every
   tick cost 9.6 ms a tick for 100 characters; this costs 5.6 ms. The cast stays because the
   controller can stall for a tick on flat ground, which a motion test alone reads as a
   wall. Horizontal speed goes to physics through `MoveIntent` (capped by
   `CharacterController.speed`, 30 in the prefab), vertical speed through
   `CharacterState.vertical_velocity`; `init` sets the controller's own gravity to 0. So
   the kit owns gravity and jumps, and coyote jumps from the air work without a new engine
   field.
3. **The template imports `move.ts`** and passes its own touch (ground from its tile
   physics, no wall, no ceiling) with its numbers written out in `MOVE`, so a later retune
   of the kit's defaults does not move a made game.
4. **A wall stops speed into it after steering.** Pushing on into a wall made the Rapier
   controller hold the body nearly still against it (a slide at 2.5 m/s moved 0.5 mm a
   tick); with no push into the wall it slides as asked.

## Consequences

- The 18 template levels checked (three sizes, three difficulties, two seeds) give the same
  autopilot results and the same player path, compared every 30 ticks as exact numbers. The
  game script's state gains the kit's counters, so a made game's pinned state hashes are new.
- A game with its own physics (tiles, a grid, a top-down variant) can reuse the rules by
  calling `step`. Templates TPL-7 builds on this.
- Not done: slopes steeper than 45° count as walls; a moving wall does not carry the body.
