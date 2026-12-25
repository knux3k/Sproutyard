# 0894: A fluid field can rest by a switch and stay drawn

Date: 2026-12-25. Status: accepted. A part of CORE-12 (modules that rest by name, roadmap
core.md) taken early for fluid fields; focus 3 (performance).

## Problem

A game that changes much at once, such as skipping a day, may want water to stop stepping
for a while and settle the changes later, but keep it in view. `Inactive` (decision 0342)
stops the step but also hides the water, and the general "modules that rest" package
(CORE-12) is further off.

## Decision

A marker component `FluidRest` `{}` on a field's entity, saved and hashed like any
component. While it is there, `fluid_tick` skips the field after reading changed ground:
its fine tiles neither follow their foci nor step, and its coarse grid, gases, sources and
sinks do not step. `sample`, `add`, `remove`, `fill_level` and the reads work as ever, and
the surface is still drawn, with changed chunks rebuilt at most `chunks_per_tick` a tick.
An edit, or ground read again, marks its chunks awake as usual. They step once the marker is
taken off, and the result is the same as if the water had been poured at that moment into
a field that never rested (`a_resting_field_holds_its_water_and_steps_what_changed_once_lifted`).
Without the marker nothing changes: all fluid tests pass and the drift hash is unchanged.

Bands (`FluidBands`) keep their phase by the clock, so after a rest the field picks up
the band that tick names. Sources and sinks add and take nothing while resting; a game that
wants their volume can add it itself.

Tests: `a_resting_field_holds_its_water_and_steps_what_changed_once_lifted` (tests/fluid.rs:
water held, edit taken, the same bytes after a save and load while resting, the same chunks
after lifting as never resting) and `a_resting_field_is_still_drawn_and_an_edit_redraws_it`
(tests/draw.rs).
