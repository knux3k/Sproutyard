# Decision 0745: the first tick of a stability run may take up to 120 s

Date: 2026-12-12. Status: accepted.

## Context

The stability harness counts a run as hung when no tick finishes for `hang_s` (20 s unless a
mode sets more). Tick 0 holds scene load, renderer setup and the first frame, so in render
modes it holds every pipeline build. On main's Windows job (WARP with FXC as DX12 compiler)
that start takes 1.5 to 2 times longer than the same machine needs after it, and GitHub's
Windows runners differ in speed by up to five times. After REN-16 grew the lit shader, 5 to 10
render modes went past 20 s at tick 0 depending on the runner. A worker that is abandoned
keeps building its pipelines in the background, which then slows the next modes into budget
or hang failures of their own. Before REN-16 the same modes passed or failed by runner
(`world-recipe-render` failed at e972180 and passed at 7769df6). PR 418 gave that one mode
`hang_s` 90.

## Decision

Until the first tick finishes, the hang limit is the larger of the mode's `hang_s` and 120 s
(`START_S` in `crates/engine-agent/src/stability.rs`). Every later tick keeps `hang_s`.

## Why

- A slow start on a software GPU is not a hang. Start time is reported per run
  (`first_frame_ms`) and is a performance figure, judged where performance is judged.
- A tick 0 that is really stuck is still caught, after 120 s, well inside the job's limit.
- One rule in the harness instead of a `hang_s` per render mode, which every new render mode
  would have to learn.

## Rejected

- A larger `hang_s` for every render mode in `suite.json`: the same effect, spread over many
  lines, and later ticks would lose the 20 s check.
- Leaving it: main's Windows stability job would stay red or flaky with runner speed.

## Focuses

- Modularity (1): one constant in the harness, no suite change.
- Performance (3): start-up regressions are fixed where they come from (decision 0598,
  Later) and stay visible as `first_frame_ms`.
