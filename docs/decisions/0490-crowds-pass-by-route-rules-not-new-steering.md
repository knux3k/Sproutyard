# 0490: Crowds pass by route rules, not by a new steering rule

Date: 2026-12-07. Status: accepted. Package NAV-4.

## Decision

Opt-in passing for navigation agents is a new optional component `NavPassing` beside
`NavAgent`. It keeps the shared steering rule (decision 0232: sidestep each predicted close
approach, push apart on overlap) and changes how an agent follows and re-plans its route:
corners taken by sight, detours round jams, a new plan when pushed off the route (decision
0491 has the rules). Without the component nothing changes, so every existing scene hashes
as before.

## Why

Measured on the crossing (`examples/nav-flat-crowd.scene.json`: 1,000 agents in four
streams that meet head-on in the gaps of two walls and a 5 × 5 field of pillars; release
build, 4 cloud cores, `Sim::step` including physics). "First 60 s" is the mean tick while
the streams meet. Arrived out of 1,000:

| Rule | 40 s | 60 s | 80 s | 200 s | All arrived | First 60 s |
| --- | --- | --- | --- | --- | --- | --- |
| Today (no component) | 99 | 401 | 651 | 948 | never | 1.03 ms |
| Steering only: keep to the right | 47 | 128 | 249 | 768 | never | |
| Steering only: reciprocal (ORCA) | 24 | 111 | 291 | 898 | never | |
| Steering only: yield by id (ORCA, 1/4 to 3/4 of the turn) | 21 | 116 | 247 | 890 | never | |
| Route rules + today's steering (chosen) | 139 | 740 | 1,000 | 1,000 | 80 s | 1.38 ms |
| Route rules + keep to the right (also 1 m lanes) | 83 | 585 | 996 | 1,000 | 90 s | 2.42 ms |
| Route rules + reciprocal | 38 | 353 | 781 | 995 | never | 1.87 ms |
| Route rules + yield by id | 38 | 340 | 810 | 994 | never | 2.02 ms |

Each candidate was deterministic and cheap per agent (a capped neighbour list, integer or
fixed-order float work). None of the steering rules alone beat today's: the jams are not
two agents failing to pick a side but whole streams that must touch the same corner cell of
a pillar, a slot one agent wide between a wall's end and a pillar, and agents pushed off
their route that circle back to a cell from which their next corner is hidden. The route
rules clear those; on top of them the plain sidestep is both the fastest to empty the room
and the cheapest. Reciprocal avoidance holds bodies apart better but stalls in the slot (it
knows no walls, so agents pressed into a pillar's edge stop), and a kept side or lanes
spend line tests every tick and slow the streams.

The candidates as measured are in the history of the package's pull request (commit
"NAV-4: measuring candidates for passing crowds"), with the measuring test.

## Rejected

- Reciprocal avoidance with walls as constraints (ORCA obstacle lines): more code and cost
  for a rule that, even with the route rules, stalled at 995.
- A density cost in every search: a cost per cell for all agents is NAV-2's job (area
  costs); here only a jammed agent pays it, in its own search.

## Consequences

- `examples/nav-passing-crowd.scene.json` (the crossing with the component), stability
  mode `nav-passing-crowd`, a line in the determinism hash set, and a budget line in
  `engine_budgets` `navigation_budgets` under the flat crowd's 3.0 ms.
- The steering code is unchanged: the round-world crowd and every scene without the
  component keep their hashes.
