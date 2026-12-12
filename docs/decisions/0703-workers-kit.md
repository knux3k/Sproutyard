# 0703: Workers kit, and two crowd calls for scripts

Date: 2026-12-11. Status: accepted (KIT-20). Focuses 1 (modularity), 2 (limited context),
3 (performance). Number taken from the documentation area's spare (0703).

## Decision

- Script calls `engine.crowdGoalRow(crowd, row, goal)` and `engine.crowdSetData(crowd, row,
  tag, [a, b])`, through two new function pointers on `CrowdAccess`. NAV-5 gave scripts goals
  by filter only, so a script could not send one chosen worker anywhere, and could not set
  the two numbers a row keeps for the game. The module already had `set_row_data`; the goal
  call is `set_row_goal`, direct by index (no scan of every row, no set built per call). A
  row already heading to that goal is left as it is. A scene without a crowd is unchanged.
- The kit `workers` is one script on the Crowd entity: `workers.ts` (module) and
  `board_body.ts` (whole script), `taker.ts` for the tests. Workers are rows; per row data
  lives in arrays of `self.state.workers` indexed by row, so saves, replays and hashes see it,
  and a row taken out keeps its job and needs. A row's `data` shows `[phase, job]`.
- Two slow systems (CORE-10): `think` over all rows once per `think_seconds` (needs run
  down by a fixed amount a visit, arrivals handled) and `match` once per `match_seconds`.
  Matching goes job by job, highest priority first; free workers sorted by distance to the
  job's first place, row number breaking ties, so the choice is the same on every run.
- A need at or below its `low` mark sends the worker to the need's place, keeps its job,
  refills there and sends it back to the same job.

## Consequences

- 2,000 workers: p99 5.8 ms a tick over 600 ticks, 3.4 ms over 12,000 (release).
- Loads are units in a worker's hands: removing a loaded row loses them.
