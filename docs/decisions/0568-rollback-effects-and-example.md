# 0568: Present a rollback game's effects once, and a two-player example

Status: accepted

## Problem

A rollback re-runs ticks, so their events (sounds, hits, one-shot visuals) happen again. Shown
naively, a hit sound plays twice, or a predicted jump sound plays for a jump that, once the
other player's input arrives, never happened. NET-2 also asks for a small two-player example
and a stability mode.

## Decision

- `engine_net::EffectFeed` reads the sim's event log after each step and returns what to
  present (`Effects { play, cancel }`), in one of two ways the game picks:
  - `EffectFeed::confirmed`: events of confirmed ticks only, each once. Never wrong, never
    taken back, late by the time the other players' input takes to arrive (about the round
    trip). For score changes, announcer lines, anything that must be right.
  - `EffectFeed::predicted`: events play the step they first appear. Each has an id from its
    tick, kind, entities, detail and its place among identical events of that tick; a re-run
    that makes the same event keeps its id and it is not played again; an event a rollback
    took back comes back in `cancel`, so the game stops the sound or hides the effect. For
    footsteps, swings, hit sparks: what the player must feel at once.
- The feed reads only the event log (presentation, decision 0174's rule): nothing enters the
  state hash.
- Example `examples/duel.scene.json` with `scripts/duel-fighter.ts`: two fighters on a line,
  `p<slot>.move_x`, `p<slot>.jump`, `p<slot>.attack` (a swing in reach knocks the other back and
  counts a hit, events `hit` and `swing`). All its memory is on entities (`self.state`). Its
  action map gives both players keys on one keyboard; over the network each player's own
  `move_x`, `jump`, `attack` travel.
- Stability mode `rollback-duel` (decision 0567) runs it with random input and rollbacks.

## Consequences

- The windowed audio `Player` reads new `sound` events by log position after each frame and
  knows nothing of rollbacks; a rollback game should hand its sound events from an
  `EffectFeed` to the player instead. Wiring the player to a feed is left until a game asks.
