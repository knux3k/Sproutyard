# 0864: Calm water sleeps in a steady wind; a field can turn the wind off its water

Date: 2026-12-24. Status: accepted. On decision 0372 (PHY-14). Focus 3 (performance).

## Problem

With any wind over a field, every coarse step woke every wet chunk (`Grid::stir_wet`) and
every fine tile with wind on its water, whether the wind had changed or not. A large lake or
sea in a light breeze cost as much as moving water, all the time: a 256 x 256 lake of 2 m
cells steps in 0.02 ms when still and in about 10 ms in a 10 m/s wind (`wind_on_water_cost`).

Waking only where the wind changed was not enough on its own. Water tilted by the wind never
came to rest: its lean is whole micrometres, and its head differences settle a hair over the
level band, where a pull that took hundreds of steps to move one cubic centimetre kept it
creeping downwind, each face growing a trickle, moving a cubic centimetre and starting again.

## Decision

Two opt-in components on a field's entity. Without either, a field steps exactly as before.

- `FluidNoWind`: the wind never pushes this field's water and never wakes it (gases still
  blow). The same bytes as still air.
- `FluidWindRest { calm_mps, step_mps }` (3 and 1 by default): the wind on the water is held
  in steps of `step_mps` along each axis, and a wind under `calm_mps` leaves the water alone.
  A sleeping chunk wakes only where a wet cell's push changed since the last step (the coarse
  grid compares its last push; a tile compares per cell). On faces the wind leans, a trickle
  under one cubic centimetre a step whose pull adds less than 1/64 cm3 a step fades instead
  of building up (`Grid::wind_min_pull`), so tilted water comes to rest.

Nothing new is saved. The last push lives beside the grid and is empty after a load, so the
first step after a load wakes every wet chunk, as a load already did; stepping water at rest
under the same push changes nothing, so a reloaded field gives the same bytes. The rule that
made sleep exact (a face that gave 0 gives 0 again for the same depths) holds with the new
cut, which depends only on the face's own numbers.

## Costs and limits

Measured, release, 4 cores, 256 x 256 lake of 2 m cells 1 m deep, stepped every tick:
still 0.02 ms; plain wind 9.5 to 12.9 ms; `FluidWindRest` in a steady 2 m/s wind 0.6 ms
with no chunk awake (reading the wind per 8 m block and comparing pushes); in a gusty 10 m/s
wind about 10 ms, every chunk awake, as before. A field that steps every 4 ticks pays a
quarter of it per tick.

A wind above the calm still wakes the water until it has tilted, and a wide shallow basin
takes long to tilt: the water's own viscosity makes the setup spread like diffusion, so a
512 m lake had reached about half its setup after 55,000 ticks and was still awake. Small
basins rest (64 m: about 6,000 ticks at 8 m/s, 12,000 after the wind doubles). The tilt at
rest falls a little short of the textbook setup (about 0.7 of it in 0.3 m of water at 8 m/s)
because of the trickle cut. Gusts that cross a step wake the chunks they cross.

Tests in `crates/engine-fluid/tests/wind.rs`: `calm_water_sleeps_in_a_steady_wind_with_wind_rest`,
`a_changed_wind_wakes_rested_water_and_it_rests_again`,
`a_light_wind_under_the_calm_leaves_water_asleep_and_as_in_still_air`,
`no_wind_on_a_field_moves_nothing_and_matches_still_air`,
`wind_rest_gives_the_same_bytes_after_save_and_load_and_on_any_thread_count`, and
`wind_on_water_cost` (ignored, release) for the numbers above.
