# 0736: Doors, switches and platforms kit

Date: 2026-12-10. Status: accepted (KIT-4). Focuses 1 (modularity), 2 (limited context),
3 (performance). The kits area had no spare number left (see 0731, 0735).

## Decision

- The kit `mechanisms` is four scripts: `switch.ts`, `combine.ts` and `mover.ts` are each a whole
  script for one entity, and `mech.ts` is the small module (`send`, `signal`) they share.
- Parts talk on named channels, each a level (on or off). A level is sent as the message
  `signal {channel, on, from}` to every entity tagged `mech`; each listener keeps the levels it
  needs in its own script state (a combiner its inputs, a mover its own `on`), so saves, replays
  and hashes need nothing else. A change is rare, so telling every `mech` entity is cheaper to
  think about than a subscription list, and a game with thousands of mechanisms can tag per room.
- A switch has three modes: `plate` (on while a tagged entity is inside), `toggle` (each entry
  flips) and `button` (each entry sets on). The entities that count are those with the tag `tag`
  (`player`), counted in and out, so two things on one plate keep it pressed until both leave.
- `combine.ts` gives "all of these", "any of these" and "none of these" over its inputs, and
  sets one output channel only when the result changes.
- `mover.ts` moves a kinematic body from where it starts by `offset` along an easing curve
  (`QuadInOut`) in `seconds`. Its progress `p` is state and the pose is a pure function of it,
  written only while it moves, so a character with `ride_platforms` (PHY-1) is carried, a pause
  holds it and a load continues it. `follow` goes to the far place while its channel is on
  (a door, a lift), turning round in the middle if the level changes; `patrol` goes there and
  back while its channel is on (always for an empty channel), waiting `wait` seconds at each end.
- Events: `switch.changed {channel, on}`, `combine.changed {out, on}`, `mover.start {to}`,
  `mover.arrived {at}`.

## Why not other ways

- Tweens (`engine.tween`): they write one field a tick from their own start, and a reversal
  half-way would restart the timing. A progress number turns round at once.
- Physics joints or a prismatic motor: a door must stand still when closed and a lift must be a
  kinematic body the character controller already knows how to ride.

## Not done

Keyed doors (the pickups kit's lock does that), timed plates that let go after a delay (a switch
`switch_set` from a timer script does it), and sound or particles on arrival (the effects kit).
