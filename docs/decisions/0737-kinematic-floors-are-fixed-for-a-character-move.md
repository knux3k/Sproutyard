# 0737: Resting kinematic floors are fixed for a character's move

Status: accepted

## Problem

A `CharacterController` walking on a floor that is a kinematic body stopped within half a
metre and never moved on, though input kept asking. Both kinds of kinematic floor did it: a
`RigidBody` `Kinematic` floor, and a bare `Collider` on a child entity, which follows its
parent as a kinematic body (decision 0272). glTF levels met it first: their collider nodes
are children, and the import worked around it by making each one `Fixed`.

Cause: Rapier's `KinematicCharacterController::move_shape` (0.36), for each surface touched
during a slide whose body is kinematic, sets the part of the remaining move along the
surface normal to that body's own normal speed, to carry the character with a moving
platform. For a body at rest that is zero, which also removes the small push off the surface
(`normal_nudge_factor`) that lets a slide clear the controller's gap. Once the character is
within the gap and the contact normal tilts a few millionths toward the walk (float noise in
the capsule-box contact), every cast along the floor hits at distance zero and all 20 slide
steps are spent in place.

## Decision

Before each character move, physics finds the kinematic bodies the move can touch (the
shape's box from start to end, widened by the controller's ground prediction), and turns
those at rest (zero velocity) into fixed bodies for the move only. The body a rider stands
on with `ride_platforms` (decision 0470) is turned the same way whether it moves or not,
since its motion is added after the move; before, it was velocity-based with zero velocity,
which still met the same branch. Each is turned back right after with its own type and
velocity. Other characters are kinematic bodies too and are left alone, so characters that
bump each other behave as before. Because the bodies are fixed when the gap push of decision
0718 is measured, a character placed on a resting kinematic floor also starts at the gap.

A character on a resting kinematic or child floor now moves bit for bit as on a fixed one.
Cost: one box query per character per step, and two body type changes per body found.

## Pinned hashes that moved

`examples/moving-platforms.test.json` (`7951b24e...` to `ac60864f...`): its riders now rest at the
same gap as on a fixed floor, 0.05 mm higher than before; every assertion of the scenario
(no slips, ground per rider) passes as before. The mechanisms kit (decision 0736, merged
first) moves its characters on kinematic platforms, so its three scenarios were re-pinned:
`kits/mechanisms/tests/kit-mechanisms.test.json` and `kit-mechanisms-look.test.json`
(`19b4336d...` to `1e5a2cd6...`, reference image still within its limit) and
`kit-mechanisms-two.test.json` (`a691a4d5...` to `fbe4d943...`); their other assertions pass
as before. The drift hash, the frozen format runs and
every other game, kit and example scenario are unchanged.

Test: `crates/engine-physics/tests/kinematic_floor.rs` (stopped after 0.13 m before, both
cases).

## Not covered

A character without `ride_platforms` on a moving kinematic floor still meets Rapier's branch
and can stop walking; Rapier's own carry is kept for it. Walking on moving floors wants
`CharacterOptions.ride_platforms`.

## Not chosen

- Make every child collider `Fixed`: a child moves with its parent, and a fixed body that
  is moved every step is wrong for Rapier (no velocity for what it pushes).
- Patch Rapier's controller: a fork to carry; worth an upstream report instead.
- A query view whose bodies set hides kinematic bodies from the controller: it would also
  drop Rapier's carry for moving platforms without riding, and let autostep climb dynamic
  bodies.
