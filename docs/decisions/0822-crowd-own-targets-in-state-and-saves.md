# 0822: Where a row's own target, route and queue are kept

Status: accepted (NAV-8).

## Problem

A row's own target is game state: a save must bring it back and two machines must agree on
it. Its route and the search queue are derived, but they decide when a row starts walking,
so a world restored from a snapshot must walk the same as the one that kept running. The
roadmap forbids new fields on existing components, and the crowd's state text must read the
same for crowds that do not use targets.

## Decision

- The target goes into `Crowd::state`, only for rows that have one: a flag (0x40) in the
  row's status number, then the target's kind and values after the row. A crowd without
  targets writes today's text byte for byte, so its pinned hashes stay.
- A row with a target has goal `CROWD_OWN_GOAL` (65,535). `crowdGoal`, `crowdGoalRow` and
  removing the row end the target.
- Routes, the queue, where each target stood at the last tick (the far slow system reads it
  before the next tick's crowd step; a stability run caught a restored world without it)
  and each area graph's ready tick are runtime, saved in the module's bytes after today's (postcard, read with `take_from_bytes`, written only when a crowd has
  a target), so an old snapshot still loads and module bytes stay out of the state hash.
- A restored world builds an area's graph whole on its first tick and keeps the saved ready
  tick, so searches start on the same tick as in the world that kept running.
- The tile graph is never saved: it is a pure function of the grid.

## Proof

`cargo test -p engine-nav --test crowd_own`: 300 rows round a wall, followers of a moving
entity, refused targets, the same state on 1 and 4 threads and after a snapshot taken with
rows waiting, and round ground.

## Focuses

Modularity: the old format is a subset of the new. Context: one flag. Performance: nothing
written for crowds without targets. Graphics: none.
