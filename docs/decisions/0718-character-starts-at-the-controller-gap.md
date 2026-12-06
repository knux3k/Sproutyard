# 0718: A character starts each move at the controller's gap from what it touches

Status: accepted

## Problem

A `CharacterController` placed touching a floor (or resting there after a teleport) sank
through it, a little every step and without end. A plain dynamic capsule on the same floor
stayed put, and a character dropped onto the floor from above rested 1 cm above it.

Cause: Rapier's `KinematicCharacterController::move_shape` keeps its gap (`offset`, 1 % of the
height) only for a shape that starts outside it. A shape that starts inside the gap is let
through by each downward step (gravity of one tick, 2.7 mm at 60 Hz), and Rapier's
penetration fix only acts on a real overlap.

## Decision

Before the move, physics asks for contacts closer than the gap (one contact query per
character per step, `lift_to_gap` in `backend.rs`) and starts the move from a pose pushed out
along the largest push; the push is added to the body's new position. A character already at
or beyond the gap gets a zero push, so a character that stood correctly moves as before.

Test: `crates/marionette-physics/tests/standing_floor.rs`.

## Not chosen

- A constant downward "stick" velocity while grounded: hides the sinking of a character
  that stands, but a character spawned inside the gap still sank until it was grounded.
- Raising Rapier's `normal_nudge_factor`: it only affects sliding, not the first cast.
