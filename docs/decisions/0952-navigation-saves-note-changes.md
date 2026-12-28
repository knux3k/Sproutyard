# 0952: A navigation save notes what changed since the last step

Status: accepted.

## Problem

Navigation reads obstacles, cost boxes and links from their components once a step and tells routes
what differs from the step before. After a load it stamped the components as they were in the save
and told nobody, so that a load alone starts no search. When a script or a tool had moved one after
the last step and before the save, the change was lost: agents and crowd rows in the loaded world
kept routes that the world which ran on made again, and the two parted (hash differences on the
first ticks). Areas probed again between step and save, and edited `NavWater` numbers, had the same
gap. `NavDeck` did not: a deck is compared cell by cell with the saved ground (0951).

## Decision

- A save compares the components with what the last step had stamped, and writes what differs: the
  old surface and values of an obstacle or a cost box (or that there was none), the links as last
  placed, and cells marked as changed after the step. Mostly that is nothing, and then the save's
  bytes are the ones it had (`changed.rs`).
- A load puts the area back as the last step left it, from the components and those notes, without
  telling anyone. The next step then finds the same differences and tells them the usual way.
- This happens in the load, not on the first step after it, so a world saved again before it ran a
  tick writes the same notes.
- A ground change made after navigation read the ground (0897) is one of these notes. Its number
  was eight bytes of its own at the end of the save before; no release wrote those.
- `NavWater`'s numbers are saved with its bands (0951, not released before).

Rejected: saving every stamp (saves grow with every obstacle); telling routes everything after a
load (each load would start every search again, and the state would part from the run that went on).

## Limits

- Saves made before this load as they did.
- An area whose own `Transform` moved between step and save has its obstacles stamped where it
  stands now.

State hashes of runs without a load do not move.
