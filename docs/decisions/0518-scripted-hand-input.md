# 0518: Scripted hand steps become recorded input

Date: 2026-12-07. Status: accepted. Roadmap package INP-6. Focuses: token use (an agent
writes five steps, not hundreds of input events), modularity.

## Context

Every interaction must be testable headless and replay to its hash. Moving a hand means
different input per device: pointer fractions through a camera, a pad stick held for the
right number of ticks, or tracked poses in a rig's play space.

## Decision

1. Operation `input_script` writes an input events file from steps. A step names a hand
   and any of `aim` (a world point), `over` (ticks to glide from the last aim), `grip`,
   `trigger`, `depth`. The scene is read as loaded for cameras, rigs and hands. Plain events
   are not taken: the tool listing has a byte budget (decision 0657), and an agent can write
   those directly.
2. Pointer hands get `pointer.x`, `pointer.y` and `pointer.inside` from `worldToScreen`
   through the hand's camera. Pad hands get stick values computed with the hands module's
   own cursor arithmetic (`engine_hands::steps::pad_events`), so the cursor lands on the
   aim; the stick is let go on arrival. Tracked hands get the followed grip's pose in its
   rig's play space (`engine_xr::steps::tracked_events`). Grip, trigger and depth are
   directly set actions; a depth is one push (set, then 0 on the next tick).
3. A directly set action whose first value is 0 is now recorded as well: it exists in the
   hashed `ActionState` from then on, so a replay must set it too. Before, such a run did
   not replay to its hash (a tracked pose with a zero component showed it).

## Rejected

- Hand steps inside the input events file: that format is read before any world exists and
  must stay device-level. The operation resolves steps against the scene once.

## Consequences

A recording made after this change may hold a few more events (a 0 the first time a direct
action is set); old recordings replay as before, and no state hash changes.
