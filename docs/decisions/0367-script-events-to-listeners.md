# 0367: Scripts listen for events, heard one tick later in id order

Date: 2026-12-10. Status: accepted. Roadmap package SCR-5. Focuses 1 (modularity), 3
(performance).

## Context

`engine.emit` only recorded an event for observation; `engine.send` needs a target. A
script that cares about "a pickup was taken" or "a door opened" anywhere had to poll.

## Decision

- `engine.listen(kind)` (in `start`, usually) adds `kind` to the entity's `EventListen`
  component: sorted, no repeats, at most 32 kinds of at most 64 bytes, part of the scene
  text and the hash. `engine.unlisten(kind)` removes it.
- At each entity's turn, every event of the previous tick in the engine's `EventLog` whose
  kind it listens to reaches `onEvent(self, event)` (`kind`, `tick`, `entity`, `other`,
  `detail`), in log order, after `onMessage` and before timers; at most 256 per turn.
  Turns run in id order, so listeners hear an event in id order one tick after it was
  emitted. Engine events (`collision_started`, `sound`, a module's events) are heard the
  same way as a script's `engine.emit`. Nothing is built unless the previous tick has
  events and the entity listens.
- **Restore**: `Sim::restore` now drops the log's events of the restored tick and later
  (`EventLog::rewind`): a restored world never had them, and a reader of the previous tick
  (listeners, script contact hooks) would otherwise see the future that was left. A
  snapshot also carries the last tick's listened events in the script module's bytes, so a
  snapshot restored into a fresh simulation (stability's resume check, a loaded save) hears
  them too.

## Not done

Events emitted in the `End` stage after the clock advanced are tagged with the next tick
and lost on a restore at that boundary. Systems in TypeScript that run once per tick over a
query stay for the plan refresh (package text).
