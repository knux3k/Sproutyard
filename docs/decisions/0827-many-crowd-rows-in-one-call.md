# 0827: Many crowd rows in one call, each to its own point

Status: accepted (after NAV-8; numbers from the crowd block of decision 0820).

## Problem

A game that gives each of hundreds of rows a place of its own added and sent them one call at a
time. A script call costs about 3.5 µs, so 500 rows cost about 2 ms of script time in the tick
they were sent, more than the crowd's own work that tick. The batch calls took one target or
one scattered spot for all their rows.

## Decision

- Rust: `engine_nav::crowd::add_rows_at(world, crowd, points, goal, kind, tag)` adds one row
  at each point (each moved to the nearest open cell, as `add_rows` does) and returns the rows
  in the points' order. `send_rows_each(world, crowd, rows, targets)` sends each row to the
  target at the same place, as `send_row` does for one.
- All or nothing: a batch is checked whole before any row changes (lists of equal length, at
  most `MANY_ROWS` = 10,000, finite points, every row present, every followed row or entity
  there, room for every new row). A game never has to find out which half of a batch went.
- `CrowdAccess::add_many` and `send_many` carry them to scripts:
  `engine.crowdAddMany(crowd, points, goal, kind?, tag?)` returns the rows;
  `engine.crowdSendMany(crowd, rows, points)` returns how many. Points cross into the engine
  as one flat array of x, y, z, so a call is one conversion, not one object per row.
- Operations: `crowd_add` takes `points` (then `count`, `at` and `spread` are unused; `at`
  now defaults to the origin when left out); `crowd_send` takes `to_points`, one per row of
  `rows`. No new operation: the crowd listing grows about 170 bytes.
- Scripts send points only. A batch of followers (`{ row }`, `{ entity }`) is rare and the
  Rust call and the operation's single target cover it.

Rejected: a new pair of operations (more listing for the same meaning); half-applied batches
with a list of refusals (a game would have to undo or retry part of one).
