# 0878: A wide sea takes the wind's tilt at once, and reads its held wind less often

Date: 2026-12-25. Status: accepted. On decisions 0372 (PHY-14), 0864 (`FluidWindRest`) and
0863 (`FluidBands`). Focus 3 (performance).

## Problem

`FluidWindRest` (0864) lets calm water sleep in a steady wind, but only once it has tilted,
and a wide basin tilts slowly: the setup spreads like diffusion, so a 2 km sea that a wind
change sets swinging stays awake for minutes. In a gusty wind the held wind crosses a step
every few seconds somewhere on the sea, and each crossing starts a new swing before the last
ends. Measured (release, 4 cores; a 2 km sea, 256 x 256 cells of 8 m, 10 m deep, stepped
every 4 ticks, wind 10 m/s): steady wind mean 1.5 ms a tick, p99 7.5 ms; gusty (0.5) mean
2.2 ms, p99 10.8 ms; with `FluidBands` mean 3.0 ms, p99 4.2 ms, single ticks of 6 to 26 ms.
All 64 chunks stay awake throughout. A game's water budget is about 1.5 ms mean and 3 ms
p99 for all its water.

Options weighed: (A) set the tilt at once when the held wind changes, behind a switch; (B)
damp the swing harder (changes how every wave moves); (C) change the held wind less often;
(D) step open water at half rate. The game chose A with C; waves made by hands, thrown
things and great waves must still travel, and every machine must agree.

## Decision

A new opt-in component `FluidWindSettle { hold_ticks, held }` on a field's entity, used
with `FluidWindRest`. Without it a field steps exactly as before (every example hash and the
drift hash are unchanged).

- The coarse water takes one wind for the whole field: the mean of the wind read over its
  cells (summed in cell order as f64), held in steps by `FluidWindRest::hold`. Gusts vary
  every few tens of metres; given per cell they drive currents round the sea that never rest
  (tried first: the sea stayed awake). Fine tiles still take the wind where they are, every
  tick, as before.
- The held wind is read again once every `hold_ticks` ticks (0 or 1: every step), and only
  on a field step. With `FluidBands` the read covers every row, not the band's.
- When the held wind changes, `Grid::settle_tilt` moves each connected body of plain water
  (one layer, deep enough to flow, nothing dissolved, no fine tile over it, no volume table)
  straight to the new tilt: the plane whose slope is the body's mean change of lean
  (`Grid::outflow`'s own lean, per cell), about the body's middle, added to the water that is
  there. Whatever already moves on the water keeps moving. Rounding and cells that the plane
  would take below empty leave a remainder, which goes back over the body's cells in the
  order the body was found, evenly, a cubic centimetre more each from the first, until it is
  paid: volumes stay exact. Bodies are labelled in cell order, all in integers, so every
  machine agrees. The changed chunks and those whose push changed wake.
- `held` is written by the engine: the tick of the last read (left out when `hold_ticks` is
  0 or 1, so a scene reloaded from text, whose clock restarts, writes the same text) and the
  held wind per cell as runs of f32 bits. A new scene leaves it "". A text that cannot be
  read is a `fluid.state` error at build.

## Costs and limits

Same sea, gusty 10 m/s, with `FluidWindSettle`: mean 0.38 ms, p99 1.9 ms (`hold_ticks` 0);
mean 0.33 ms, p99 1.8 ms (120); mean 0.46 ms, p99 1.0 ms (120 with `FluidBands`). No chunk is
awake between wind changes. Most of what is left is reading the wind and the step on the
tick the held wind changes.

The tilt is the textbook setup within the trickle cut of 0864. A coarse sea under one mean
wind does not show gust patches on its level; local wind patterns on the water come only
from fine tiles. A hand-made wave crosses a settled basin in the same number of ticks (to 5 %)
as in one the wind tilted slowly. Water in a body that is not plain (two layers, dissolved
ground, under a tile) is not moved by the tilt and tilts the slow way.

Tests in `crates/engine-fluid/tests/wind.rs`: `a_settled_basin_takes_the_tilt_at_once_and_sleeps`,
`a_wave_made_by_hand_still_travels_on_settled_water`,
`the_held_wind_is_read_once_every_hold_ticks_and_saved`,
`settled_wind_gives_the_same_bytes_after_save_and_load_and_on_any_thread_count`, and
`a_gusty_2_km_sea_cost` (ignored, release) for the numbers above.
