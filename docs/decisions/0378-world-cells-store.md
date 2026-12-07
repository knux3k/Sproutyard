# 0378: What a cell keeps when it leaves: a signature at go-live, a store in state until saves have parts

Date: 2026-12-07. Status: accepted (package WLD-11). Focuses 2 (limited context), 3
(performance).

## Context

WLD-11 says unloading writes a cell's changed entities to the save's part for that cell
(SHP-10). SHP-10 waits for WLD-11, so there are no save parts yet. Whatever is kept must be
saved, restored, sent to late joiners and hashed, or two machines could part unseen. Keeping
every visited cell would grow memory with the distance travelled.

## Options

1. Keep every cell that ever loaded: simple, memory grows with the world visited.
2. Track changes per component through ECS change ticks: cheap at unload, but misses
   entities that left or arrived, and change ticks are not saved state.
3. A signature (16 hex characters of SHA-256 over the members' canonical JSON, ids
   included) taken when the cell goes live and compared at unload; keep the cell only when
   it differs, in a hashed resource.

## Decision

Option 3. `WorldCellState.stored` holds, per changed cell, compact JSON of its members (`id`,
`name`, `components`) and `with_file`: false when the entities replace the file (a cell that
was live and changed), true when they add to it (entities that walked into a cell while it
was unloaded). Stored entities come back with their own ids, which are never reused
(`SpawnIds`), so references to and from them hold. A store is kept while its cell is live and
replaced only when the cell changes again. Memory grows with what the game changed, not with
the world: the 100 km test keeps nothing.

## Consequences

- An unload costs reading every member's components once (and one go-live the same).
- A cell whose bodies settle after going live (a crate falling onto its ground) counts as
  changed and is kept; a game that wants it dropped can reset or remove such entities.
- SHP-10 moves the store into the save's per-cell parts; the resource's shape is then
  migrated under COMPATIBILITY.md.
