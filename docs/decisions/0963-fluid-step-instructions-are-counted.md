# 0963: A fluid step's instructions are counted

Date: 2026-12-27. Status: accepted.

## Problem

Over two days a step of a small pond with fine tiles came to cost 8 % more instructions, with
the same state hash, and no check noticed. Measured version by version:

- The compiler stopped building `Grid::neighbours` into the loops that call it, after a change
  elsewhere in the crate (PR 579): 4.5 %. A later change (0962) made it do so again, by luck.
- Counted air water (WLD-23) marks the chunks whose flows changed, by comparing every cell's
  flows before and after (PR 554): 4 %. Every fluid paid, fine tiles too, and only the calm
  search of counted air water reads the marks.

## Decision

- `Grid::track`: steps keep the marks only after the first calm search asked for them. That
  search goes through the whole field, so nothing before it is needed. Fine tiles never do.
- `neighbours` writes its four lookups out instead of mapping an array.
- `outflow` is built twice: with and without the questions that only a grid under fine tiles
  or one with `FluidSettle` needs (0896, 0960). Asked on every face, they cost 4 % of a step.
- `scripts/fluid-step-cost.sh` counts the instructions of 100 ticks of that pond under valgrind
  and fails 2 % above today's count. The count repeats within 0.05 %, where times on a shared
  machine move by more than what was lost. The budgets job runs it on main and in full runs.

The limit holds for the pinned toolchain; a new one needs a new count. A change that earns its
cost raises it in the same pull request.

## Result

1,724 to 1,677 million instructions on main as it was, and 1,639 million together with decisions
0875 to 0899, 0960 and 0961. State hashes do not change.
