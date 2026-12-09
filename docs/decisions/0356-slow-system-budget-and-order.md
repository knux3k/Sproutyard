# 0356: Slow systems: a budget in units, and who waits

Date: 2026-12-09. Status: accepted. Focuses 3 (performance), 1 (modularity).
Roadmap package CORE-10.

## Context

Slow systems (decision 0355) spread each one's work over its period, but several can still be
due in the same tick. A game needs a cap on the whole, and the cap must give the same answer on
every machine.

## Options

1. A cap in measured time. Not deterministic (0355, option 2).
2. Cut every due slice down to fit. A slice of a pass would depend on the others' sizes, and a
   system could be cut to nothing tick after tick.
3. A cap in units over all slices of a tick; a system that does not fit waits whole, and
   waiting moves it forward next tick.

## Decision

Option 3. The opt-in resource `SlowSystems { budget_units }` (at least 1; leave it out for no
cap) holds the cap. Each tick the due systems are taken in the order (ticks waited in a row,
most first; then name). The first always runs, even when its slice alone is over the cap, so
none can starve; each later one runs while the total stays within the cap, else it waits a
tick. A waiting system's next slice is larger by what it missed: nothing is skipped, its pass
only ends later. Two systems that cannot share a tick therefore alternate in a fixed order,
and `waited` in the cursor counts the ticks each one gave up.

## Consequences

- A budget smaller than one system's slice lets that system run alone in its tick: the cap is
  a limit on what joins a tick, not on a single slice.
- A system that fell behind catches up in one larger slice when the budget lets it. A game that
  needs smoother catch-up gives the system a shorter period or a larger budget.
