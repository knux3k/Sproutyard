# 0622: First-run hardware check picks the quality preset

Date: 2026-12-12. Status: accepted. Focuses 3 (performance), 1 (modularity).

## Context

A game ships with the `high` preset as its default (decision 0610). A player on weak
hardware first meets the game at a frame rate it cannot hold, and must find the options
screen to fix it (roadmap SHP-9).

## Decision

- On the first start of a window that has a settings file, before the window opens, the host
  draws the game's first scene offscreen at a fixed 1280x720, at each preset from `high` down,
  and stores the first preset whose 95th-percentile frame time is at most 1000/60 ms. A
  machine that holds none gets `low`.
- Each preset is timed for at most 0.6 s or 90 frames after 3 warm-up frames, with the GPU
  idle between frames (the slowest of CPU and GPU, not their overlap). A machine that holds
  `high` pays about 0.6 s, the worst case about 1.8 s plus pipeline compiles.
- The choice and the marker `hardware.checked` are written in one settings write
  (`HostSettings::first_run_check`). The marker is a built-in settings key, so the player can
  set it false to run the check again; the quality key stays the player's to change.
- The check is skipped when the marker is set, in a run without a settings file (headless),
  in a run bounded by `--ticks`, and when no frame could be drawn (retried at the next start).
- The decision is `engine_settings::hardware::pick_preset(target, measure)`, pure over
  supplied timings; the drawing is the CLI's `hardware_frames`. Settings stay presentation:
  nothing enters the state hash.

## Alternatives

- Time one preset and scale by a cost table: shorter, but the table would be a guess per
  machine class. Measuring each preset needs no table.
- Use a built-in scene instead of the game's: the game's own scene measures what the player
  will actually run, with no extra asset in the lean binary.

## Consequences

- The first start of a heavy game takes up to a couple of seconds longer.
- Frame times on a machine other than the player's are not checked here; the real GPU
  numbers are an owner check.
