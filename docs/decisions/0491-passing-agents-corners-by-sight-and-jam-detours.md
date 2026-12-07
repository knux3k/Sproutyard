# 0491: Passing agents take corners by sight and plan round jams

Date: 2026-12-07. Status: accepted. Package NAV-4.

## Decision

An agent with `NavPassing { corner_sight, jam_cost }` (defaults 4 m and 4 m) differs from
one without it in four rules, all in the navigation crate:

1. **Corners by sight.** A route corner counts as passed within `corner_sight` metres as
   soon as the corner after it is in sight for the whole body: the centre line and the two
   lines a radius to either side cross only open cells. Without passing a corner must be
   touched (within the radius). A line test samples every half cell and can miss a cell's
   corner, and a steered body sways; the side lines keep a corner taken by sight from
   leading the agent into a blocked cell.
2. **Stuck means no headway.** The agent counts a tick as stuck when it gains less than a
   quarter of its top speed toward its target (without passing: when it moves slower than
   5%). In a crowd an agent is pushed about without getting anywhere and never stands
   still. After 45 such ticks it plans again, as before.
3. **Detours round jams.** When such an agent plans again, the cells under and next to the
   neighbours in its buckets (the same neighbour buckets as steering) that are not walking
   its way at 0.5 m/s or more cost `jam_cost` metres more to step into, in its own A*
   search (`search::astar_avoiding`; not shared with other agents). A way round wins when
   it is shorter than the jam's extra cost; with no other way it still goes through.
4. **Lost agents plan again.** When the agent is blocked by a cell and the cell it walks
   back to has no line to its next corner, it plans again from there at once instead of
   circling between the two.

## Why

Measured in decision 0490: with these rules all 1,000 agents of the crossing arrive in 80 s
(without: 948 in 200 s). Each rule removes one measured jam: crowds on one pillar corner
(1), agents jostled for minutes without counting as stuck (2), streams head-on in a gap or
a one-agent slot (3), and single agents circling beside a pillar after a push (4).

Deterministic: the jam cells come from the sorted buckets in agent order and are sorted;
searches are integer, ties broken by cell index; every rule reads only this tick's
positions and velocities and is applied in the serial parts of the tick, or per agent with
results written by index, so 1 and 4 job threads give the same state (test
`passing_runs_match_on_one_and_many_threads_and_after_a_snapshot`). Nothing new is saved:
the component is in the scene, and the navigation runtime's snapshot is unchanged.

## Consequences

- Cost: about 0.2 ms more a tick than the same crowd without passing while the streams
  meet (`perf_sim` from 30 to 60 s: 1.35 against 1.14 ms, p99 3.4 against 2.0 ms, 4 cloud
  cores), from the line tests of rule 1 and the agents' own searches of rule 3 (capped by
  `searches_per_tick` like every search).
- On the round-world crowd (`planet-crowd`, 2,000 agents, not a crossing) the component
  changes little: 1,987 arrive against 1,982 without it.
- The neighbour buckets are now built before the route phase (they were built before
  steering); the same buckets serve both, so agents without passing are unchanged.
- A jam detour can choose a much longer way when `jam_cost` is high; 0 turns rule 3 off,
  and `corner_sight` 0 turns rule 1 off. Rules 2 and 4 always apply with the component.
