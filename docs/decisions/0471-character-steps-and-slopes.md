# 0471: Character steps, slopes and snapping from a scene

Date: 2026-12-02. Status: accepted. Package PHY-1. Focuses 1 (modularity), 3 (performance).

## Context

The character step built `KinematicCharacterController::default()` every tick: no stepping
up, 45° climb and slide limits, and snapping within a fifth of the character's height. A
scene could not change any of it, and `CharacterController` cannot get new fields without
changing every pinned hash.

## Options

1. New fields on `CharacterController`: changes every scene's hash.
2. The same fields on the new optional `CharacterOptions` (decision 0470), mapped straight to
   Rapier's settings.
3. A resource with one set of settings for the whole scene: games mix characters (a player, a
   small drone) that need different steps.

## Decision

Option 2. `step_height` (metres, 0 = off) and `step_min_width` map to Rapier's autostep with
absolute lengths and `include_dynamic_bodies: false` (a character does not climb onto a crate
it is pushing); `max_climb_slope` and `min_slide_slope` are degrees, as Unity's `slopeLimit`,
converted to radians; `snap_distance` is metres, 0 = no snapping. Without the component the
controller is built exactly as before.

## Consequences

- With `step_height` 0.3 a character climbs 0.25 m steps and is stopped by 0.4 m ones
  (test `steps_climbs_low_steps_and_refuses_high_ones`).
- Rapier documents autostep as its most expensive controller feature; it runs only for
  characters whose options turn it on.
