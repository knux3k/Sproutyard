# 0517: Hands: one interaction for a mouse, a pad and a tracked hand

Date: 2026-12-07. Status: accepted. Roadmap package INP-6. Focuses: modularity (one
interface for three devices, an optional module), token use (one operation answers what a
hand points at and holds), performance (one ray a hand a tick).

## Context

Grab, hold, throw and haptics existed for tracked controllers only, inside the headset
module (`XrHand`, `Grabbable`, `Held`, `XrHaptics`). A mouse could click the world (decision
0512) but not pick anything up, so a game wrote its interaction twice.

## Decision

1. A new crate and module, `engine-hands` (`HandsModule`, cargo feature `hands`, in the
   standard build; the headset module's crate depends on it). Component
   `Hand { source, reach, strength }`; `source` is `Pointer { camera, grip, trigger, depth }`,
   `Pad { camera, aim_x, aim_y, grip, trigger, depth }` or `Tracked { follow, grip, trigger }`.
   Every source reads recorded actions only: the pointer, a pad's sticks moving a cursor at a
   fixed speed, or the pose the headset module already put on the followed grip entity. So
   all three give the same things: a ray and a pose, a grip amount, a trigger amount.
2. The module writes `HandState` (pose, cursor, grip, trigger, what it holds, the motion
   history a throw uses) and `HandTarget` (entity, point, normal, distance, `kind` and
   whether it is grabbable within reach). Both are hashed simulation state. The kind comes
   from a new core hook, `HitKinds` (`engine_core::module`): modules say what they own
   (navigation: `Agent`; fluids will say `Fluid`); otherwise a dynamic or kinematic body is
   `Body` and anything else `Ground`. The game decides what a grab there means.
3. `Grabbable` and `Held` move to the hands crate with their names and fields; the headset
   crate re-exports them, and both modules register them (the registry now takes the same
   type twice without a problem; a different type under a taken name is still refused). The
   headset module's grab calls the shared helpers in `engine_hands::carry`, whose arithmetic
   is its own from before, step for step: the headset tests and hashes are unchanged. Its
   grip placement runs before `HandSystems::Tick`.
4. Carrying is by velocity, as before, capped at `strength` m/s; a load more than
   `STRAIN_DISTANCE` behind or asking more than `strength` strains, and one trailing beyond
   `reach` drops. A release throws with the hand's recent motion (five ticks), capped at
   `strength`. A second hand on a held object adds `HeldSecond` and the object goes to the
   middle of the two holds; when the first lets go, the second becomes `Held`.
5. A pointer or pad hand sits on the surface under its cursor. What it takes keeps its
   rotation and glides as high above the surface under the cursor as it stood when taken;
   the `depth` action brings it towards the viewer. A tracked hand takes the nearest
   `Grabbable` within reach, else what its ray hits within reach, and keeps the grip offset.
6. Feedback: touch, grab, release, strain and impact go to `HandFeedback` (latest step only,
   not state) for devices: the headset module turns a tracked hand's into haptic pulses; pad
   rumble waits for INP-4; a mouse cursor change is the window's (not built here). They are
   also engine events `hand_*` (hand as `entity`, object as `other`), which the script module
   delivers next tick as `onMessage` to the hand's and the object's scripts.
7. Code grabs and releases with `HandCommand` (scripts: `entity.grab(target)`,
   `entity.release()`; operation `hand_grab`, whose entity 0 lets go); a hold from code ignores the
   grip until released. `hand_state` reports every hand in under 2 KB.

## Rejected

- A tracked source reading pose actions itself: it would copy the headset module's rig and
  play-space code. Following the grip entity reuses it and keeps one place for poses.
- Moving `XrHand` into the hands module: its behaviour is pinned by headset hashes and scene
  files. It stays, and shares the carry code.
- A field for two-hand holds on `Held`: a new field changes the hash of every scene that has
  it. `HeldSecond` is a new optional component.
- Holding a pointer hand at a fixed distance along the ray: the load floats or digs into the
  floor as the cursor moves; riding the surface under the cursor is what players expect.

## Consequences

Two hands cost two rays a tick, plus a distance check over grabbables for tracked hands.
`ViewScale` (WLD-12) does not exist yet; reach and throw are in metres until it does. The
headset module now has one more system (`hand_haptics`), idle without hands.
