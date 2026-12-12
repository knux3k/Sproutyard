# Slow systems: big loops in slices

Work over many things that need not all change every tick (crops, towns, far creatures) runs
as a slow system instead of a loop in `update`:

```ts
export function start(self: Entity): void {
  engine.everySliced(2, 10000, grow); // every 10,000 cells once per 2 s of game time
}
export function grow(self: Entity, from: number, to: number): void {
  for (let c = from; c < to; c++) { /* cell c */ }
}
```

Each tick the engine calls `grow` with the next slice (about 83 cells at 60 ticks a second),
so no tick pays for the whole pass. Slices come in order without gaps; a pass ends with
`to === count`. The slice depends only on the tick, never on how long work took, so every
machine and every replay does the same work.

- A changed count: call `engine.everySliced` again with the same function; the pass keeps its
  place. `engine.cancelSliced(grow)` ends it.
- Pause and speed: slices follow game time. An entity that is off waits with its slices.
- `SlowSystems { budget_units }` in the scene caps the units of all slices in one tick. A
  system that does not fit waits a tick and its next slice is larger; the one that waited
  most goes first. Nothing is skipped.
- Cursors are saved and hashed (`SlowCursors`); keep per-cell data in `self.state` or
  components as usual.

Check: `observe_stats` lists each slow system (`slow_systems`: period, count, units of its
last slice, ticks waited, wall time). Count visits in a test: each unit once per pass.
