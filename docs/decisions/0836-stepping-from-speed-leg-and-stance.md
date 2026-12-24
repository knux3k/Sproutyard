# 0836: Feet step from speed, leg length and stance, not from clips

Status: accepted. Roadmap package ANI-15 (`roadmap/bodies.md`), plan decision 0830.
Focuses: 1 (modularity), 3 (performance), 4 (graphics).

## Problem

A body may have any number of legs, any leg length and any stance from all fours to upright,
and a game breeds new ones. IK (decision 0456) plants feet that a clip moves; nothing decides
where or when a foot steps, and nobody can make a clip per stance.

## Decision

Component `AnimGait` (legs by pair and side, hips, spine, forward, stance, weight, probe),
stepped in `write_poses` after reacting layers and before `AnimIk`, by
`crates/engine-anim/src/gait.rs`:

- Gait from the Froude number `v^2 / (g * leg)` with bands: stand under 0.002 (out at 0.0008),
  walk to 0.5 (out at 0.4), trot to 2.0 (out at 1.6), run above. Duty factors 0.62, 0.45,
  0.32 (plus 0.08 times weight); pairs shifted 0.25, 0.5, 0.12 of a cycle; sides 0.5 apart.
- Stride `2.3 * leg * Fr^0.3` (relative stride law), but never so long that a planted foot
  is left beyond reach: the cycle quickens until each carrying hip passes over at most 1.8
  times the reach `c = sqrt((0.97 leg)^2 - h^2)` while its foot is down, with a turning
  body's far hips counted at their own speed.
- A foot lands under where its hip will be half a contact later (carried and turned), stays
  planted until its contact is over (after at least half a contact) or until its hip leaves
  it nearly out of reach, then swings on an arc. The swing advances at the rate the cycle
  gives it, faster when late; it never jumps when the gait changes. Standing, a foot more
  than 0.18 of its leg from under its hip steps there, one foot at a time.
- Stance: front pairs carry fully to 0.5, nothing from 0.8; while they carry the spine
  rises only as far as their feet still reach (the back legs bend up to a quarter more to
  allow it), then to 80 degrees by 1. Front pairs that do not carry hang and swing as arms.
  The pitch is absolute, so a rig at rest on two legs or four takes the same numbers.
- The hips sit at a share of the back legs' length (0.94 walking to 0.90 running, less when
  heavy) over the ground under them, bob with the steps and roll into turns no further than
  lifts the outer hips by 3 % of a leg. The end bone keeps its clip height over the ground
  (an ankle stands above its sole). Ground by the ray hook: one ray a tick for the body,
  one per foot in the air.
- No new operation: `AnimGaitState` is read with the component operations and poses with
  `anim_pose`.

## Options not taken

- A clip per stance band blended by stance: needs clips for shapes that do not exist yet.
- Physics-driven legs (a controller per leg): far more cost, and not deterministic without
  the physics step's own rules.

## Numbers

A made four-legged body, legs 0.35 and 1.2 m on a 0.8 m spine, stances 0, 0.25, 0.5, 0.75
and 1, standing, walking, trotting, turning a quarter circle and stopping: no planted foot
moves (0.0 mm), no knee or foot within 0.10 m of the body's axis, every planted foot on the
ground, no foot moves more than six times the body's top speed in a tick. The knight example:
the same. 100 knights stepping two legs and swinging two arms: 0.99 ms a tick on 4 cloud cores
(release), 10 microseconds a knight.
