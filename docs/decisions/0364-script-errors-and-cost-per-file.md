# 0364: Script errors point at TypeScript and repeat once; cost per script file

Date: 2026-12-02. Status: accepted. Package SCR-3. Focuses 2 (limited context), 3
(performance).

## Context

A `script_error` event carried the script path and the error text. Decision 0361 already
rewrote the stack frames to TypeScript positions, but an agent still had to read them out of
the text, the entity's name was missing, and a script failing every tick logged an event
every tick until the bounded log dropped older events. Nothing said which script was slow.

## Decision

- A `script_error` event's detail gains `file`, `line` and `column`: the innermost stack frame
  in one of the project's files, as written in TypeScript (`file` is the module name, relative
  to the scene folder; an imported helper outside it reads `../lib/x.ts`). Frames of the
  prelude and native calls are skipped, so a refused engine call points at the line that made
  it. The event's `entity` is the id; `name` is added when the entity has one. A load
  failure of a spawned entity's script gives the diagnostic's file, line and column.
- An entity whose turn fails again with the same text (after TypeScript positions) is not
  logged again: its first event's `count` and `last_tick` change in place while the log still
  holds it. A success, a different text or the entity's removal ends the run; the next
  failure is a new event. The host keeps one record per failing entity. The run is not saved:
  after a restore or reload the next failure is logged afresh.
- Each loaded script file has a cost record: turns (one per entity per tick, plus
  `onDestroy`), wall time, the longest turn and failed turns. Time in imported files counts
  for the script that imports them. `observe_stats` with `scripts: true` returns them slowest
  first, paged (`offset`, `limit`). Without the option the output is unchanged. The record
  starts when the scripts load (a reload or restore starts again); it is a measurement of
  the machine, never read by a simulation and never hashed.
- `perf_sim` reports `allocs_per_tick` when the binary counts allocations; the script budget
  test checks it (decision 0363).

## Why

- Codes and fields, not message text, are what agents match (COMPATIBILITY.md); the position
  as fields saves reading a stack.
- Updating the one held event keeps the log bounded and the first tick visible; a reader
  that already passed it sees the count in `observe_stats` (`errors`).
- Timing every turn costs two clock reads, well under a microsecond against several
  microseconds per turn.
