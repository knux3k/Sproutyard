# 0538: A panel's facing around a local up axis

Date: 2026-12-10. Status: accepted. Roadmap package UI-7.
Focuses: modularity; graphics.

## Context

`UiFace::Yaw` turns about the world's +Y. On a round world a panel should stay upright by the
local up, which differs by place.

## Decision

A component `UiFaceAxis { axis, from }` on a panel with `face` `Yaw` or `Camera`: `axis` is
the up direction in world axes, or in the axes of the entity with scene id `from`. `facing`
takes the up vector as an argument; with +Y the arithmetic is the old one operation for
operation (`z -= up * z.dot(up)` leaves x and z untouched), so every pinned hash stays. No
change to `UiPanel`.

## Focuses

Modularity: one small optional component. Round worlds (the `round-worlds` skill) can keep
a name tag upright on any planet.
