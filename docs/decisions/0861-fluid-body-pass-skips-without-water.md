# 0861: The fluid body pass skips when there is no water

Date: 2026-12-24. Status: accepted. On decision 0483. Focus 3 (performance).

## Problem

The fluid module's body pass (PHY-11) asked physics for every dynamic body each tick and
worked out the fluid around each one, even in a world with no `FluidField` and no
`FluidVolume`. Nothing can float there, so every body came out dry and no force was written,
but the probe and the per-body work still ran. A game measured about 4 % more instructions
in a dry world with the module loaded.

## Decision

`body_tick` returns before probing when the world has no fluid field and no `FluidVolume`.
Dry bodies already wrote no force, so results are the same bytes: test
`with_no_water_the_module_leaves_bodies_as_physics_alone_does` lands a crate on a floor with
and without the module and compares scene text after 600 ticks.

Measured with callgrind on 200 crates resting on a floor, 660 ticks, release: the module
added 241.5 million instructions (44 % over physics alone) before and 3.2 million (0.6 %)
after. The rest is the module's other passes, which already stop early without water.
