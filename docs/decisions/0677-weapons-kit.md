# 0677: Weapons kit

Date: 2026-12-09. Status: accepted (KIT-11). Focuses 1 (modularity), 2 (limited context),
3 (performance).

## Decision

- The kit `weapons` has `weapon.ts` (a module the holder's script imports), `weapon_body.ts`
  (the whole script), an input map with the actions `fire` and `reload`, and two test helpers
  (`dummy.ts`, a target that counts hits; `trigger.ts`, which sends `fire` at set ticks).
- One weapon per holder, all state in `self.state.weapon`. `kind` is `projectile`, `ray` or
  `melee`. It fires on the message `fire` (optional world `dir`), on `weapon.fire(self)`, or
  on the input action named in `action` (`auto` fires while it is held).
- Projectiles are moved by the holder's own turn, not by a script each: every tick each shot
  sweeps a ball (`engine.shapeCast`, radius `radius`) from where it is to where it will be.
  The first collider on the way stops it, so a shot of any speed cannot pass through a wall
  of any thickness. The drawn shots are a pool of `pool` entities made once, switched on and
  off with `Inactive`, with no collider, so queries never meet them. With every pool entity
  in flight, the oldest shot is taken back.
- Rays are one `engine.raycast` on the tick it fires. Melee is a swing: a ball `reach` metres
  ahead, live from `windup` for `active` seconds, an `engine.overlap` each live tick, each
  target struck once a swing.
- A hit sends `damage {amount, knock, weapon}` to a target with a script (and the `hurts`
  tag when set), the same message the health and enemies kits read, and adds the push to a
  dynamic body's `ExternalImpulse`. Every stop emits `weapon.impact`, every damage
  `weapon.hit`.
- Ammunition: `mag` rounds (0: none needed), `reserve` (-1: endless), `reload_seconds`. An
  empty trigger emits `weapon.empty` and starts a reload when `auto_reload`. The message
  `ammo {amount}` adds to the reserve (what the pickups kit would send).
- Sounds are names (`builtin:beep` to fire, `builtin:thud` on a hit by default) played with
  `engine.playSound` at the muzzle and the hit point.

## Why

- A swept query each tick is exact and deterministic. The physics engine's continuous
  collision would also stop a fast body, but it needs a dynamic body and a script per shot to
  hear the contact, and contacts arrive a tick late.
- One turn per holder rather than one per shot: the per-turn script cost is most of a kit's
  cost (decision 0676). 100 turrets with about 80 shots in flight run at 4.4 ms a tick mean
  (8.1 ms p99) in a release build on a 4-core cloud CPU; the same turrets idle cost 2.3 ms.
- Damage as the shared message keeps the kits apart: a weapon does not import the health kit.

## Rejected

- A spawned entity per shot: ids are never reused, so a long fight would grow the scene.
- Moving shots and testing where they land (no sweep): a 150 m/s shot moves 2.5 m a tick
  and skips a 4 cm wall, which the kit's test shows it does not.
- Aim from a parent's transform: the kit reads the holder's own `Transform`, so the weapon
  script runs on the holder (a player, an enemy or a turret), not on a child.

## Consequences

- Shots see the physics world as the last step left it, so a moving target is one tick
  behind; a shot that starts inside a collider other than the holder stops there.
- The kit never moves a character itself: `knock` reaches a character only through the
  `damage` message, for its own script to use.
- Cost: see `kit.json`.
