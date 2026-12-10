# 0624: Kept world cells are written as save parts and stay in hashed state

Date: 2026-12-10. Status: accepted (package SHP-10). Focuses 2 (limited context), 3
(performance).

## Context

Decision 0378 keeps a changed cell's entities in `WorldCellState.stored` until saves have
parts, and said SHP-10 would move the store into the save's per-cell parts. Moving it out
of the world entirely would make unloading write to a save slot inside the tick, tie the
simulation to disk speed and to a slot, and leave lockstep peers and late joiners without
it.

## Decision

The store stays where it is: in the hashed resource, in memory, saved and sent as before;
its shape does not change, so no migration is needed. What changes is the file: the world
cells module registers part functions (`cells`), and a save writes each kept cell's
entities as the part `cells.<x>_<z>` while the manifest's copy of `WorldCellState` holds an
empty string in its place. A save after ten cells changed writes ten parts. At load the
parts are put back, migrated from their own save version when it is older, and the state
hash is the one the world had when it was saved.

## Consequences

- Memory still grows with what the game changed (decision 0378); taking kept cells out of
  memory is a later step and needs its own package.
- A game sees no difference: slots, autosave and `engine.save` work on both kinds of save.
