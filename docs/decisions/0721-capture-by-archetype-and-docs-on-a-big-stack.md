# 0721: Save capture copies by archetype, and the docs command builds on a big stack

Status: accepted

## Problem

Main went red twice at once after four merges.

1. `sproutyard docs --check` died on Windows with no output (the `repo_hygiene` docs test, and
   once the `compat` test). Building the CLI reference calls clap's derived `Cli::command()`,
   whose frame is near 900 KB in a debug build, on the 1 MB Windows main thread. Decision
   0705 moved only argument parsing to a big stack.
2. The release budgets for a 4x factory save (`Sim::capture`, `save_write`) climbed 1.48, 1.72,
   2.33, 2.89 and then 4.08 ms against a 4 ms limit. `scene::capture` asked every entity about
   every registered component type, so its cost grew with each type any package registered.

## Decision

- `cli_reference` in `engine-cli` builds the CLI text and the command for the surface file on a
  16 MB thread (as `parse_args` does) and returns them by value.
- `scene::capture` works out, once per archetype, which registered component types the
  archetype holds, and each entity copies only those. The captured data and the scene text are
  unchanged (the capture tests still hold).
- The budgets stay as they were: the same job measured 0.27 ms (capture) and 0.37 ms (save
  game) on the CI runner after the change, so no limit was moved.
- The compat and hygiene docs tests print the exit status and stderr, so a process that dies
  before it prints says why.

## Consequences

A new component type no longer slows every save of an existing scene. Other places that probe
every registered type per entity (`extract`, used for scene text) are the next to look at if a
budget moves.
