# 0823: Who stands near whom

Status: accepted (NAV-9).

## Problem

A game asks every second or so which rows stand near each of several hundred rows (who meets
whom, who quarrels). Without help that is a pass over the whole crowd per question: 500
questions in 10,000 rows read five million rows.

## Decision

- One lookup per crowd, runtime only: never saved, never in the state hash, never read by the
  crowd's own steps. It is built when asked, at most once between two changes of the rows. An
  edit counter on the crowd's runtime goes up on every tick, far slice and call that edits
  rows; the lookup remembers the count it was built at.
- The lookup is two flat arrays sorted together: a `u64` key per row (cell of 2 m in world
  space, z, then y, then x, then the row index) and the row's point. A question visits rows of
  cells along z from its own outward, one binary search per row of cells; once it holds `max`
  rows, the farthest of them narrows the search and ends it at the first row of cells farther
  away. A dense crowd then reads a few cells instead of every row within the radius.
- The build sorts keys in the order of the last build, which is nearly sorted when rows have
  walked a little: an insertion sort with a cap of eight moves a key, past which a full sort
  finishes. No buffer is allocated. The result is the one sorted order either way.
- Questions only read the lookup, so 64 at a time run on the job pool; answers come back in
  the order asked, the same on any thread count.
- Answers: up to `max` (at most 256) rows within `radius` metres, straight through space,
  nearest first, the lower row first at equal distance. The row itself, free slots and
  taken-out rows are left out; an asked row that is free or out gets an empty list. At most
  4,096 rows a call. Distances through space need nothing of their own on round ground.
- Calls: Rust `engine_nav::crowd::near_rows`, `CrowdAccess::near`, the operation
  `crowd_near` and the script call `engine.crowdNear(crowd, rows, radius, max)`.

Rejected: a lookup kept up to date by the crowd step (every tick pays, asked or not); a hash
grid (unordered, so the answer order would need a sort anyway and the memory would grow with
the crowd's spread); cells along the surface (round ground would need its own, and "near" in
a crowd is a matter of metres where the two agree).

## Cost

The plan asked for 500 questions in 10,000 rows under 0.5 ms with the build. Measured on 4
shared cloud cores (`engine_budgets crowd_near_budgets`, `examples/nav-crowd-10k.scene.json`
at 120 s, the lookup built anew each tick): median 0.7 to 0.9 ms, worst 1.3 ms. About half is
the build, which reads every row just written by the tick's worker threads (a cold pass over
10,000 rows on those cores costs 0.25 to 0.45 ms by itself); the questions take the other half.
The budget is set at 1.0 ms; 0.5 ms is not met there. On a machine with uncontended cores the
same work is expected to fit, but that is not measured here.

`f32::floor` was a library call on the baseline x86-64 target and took half of a build; the
lookup floors with a cast and one compare.

## Proof

`cargo test -p engine-nav --test crowd_near`: every answer equals a scan over every row, on
flat ground as the rows walk (four threads) and on round ground; taken-out rows; bad
questions refused. `cargo test -p engine-agent --test crowd_near`: a script asks about 500
rows in one call; the operation answers the same rows. The budget test also checked answers
against a full scan in the 10,000-row crowd while it was tuned.
