# 0678: Top-down and twin-stick movement kit

Date: 2026-12-09. Status: accepted (KIT-8). Focuses 1 (modularity), 2 (limited context),
3 (performance).

## Decision

- The kit `topdown` has `topdown.ts` (the whole script, or a module a player script imports:
  `init`, `drive(self, pad())`, `aim(self)`, `dodging(self)`), a capsule prefab with a nose
  on local +Z, and an input map with `move_x`, `move_y`, `aim_x`, `aim_y` and `dodge`.
- The ground is the X/Z plane seen from above. Stick up and W are -Z. Movement accelerates
  towards the stick times `speed` by `accel` and stops by `decel` (m/s²), free or snapped to
  eight directions (`eight_way`), with dead zones for both sticks.
- The body is a 3D `CharacterController`; the kit writes a world `MoveIntent` (only when the
  velocity changes) and turns the `Transform` about +Y so local +Z points along the aim. The
  weapons kit fires along the holder's local +Z by default, so a gun on the same entity shoots
  where the player aims without any glue.
- Aim (`aim`): `auto` takes the right stick when it is past its dead zone, and the pointer
  once it moves; until either is used it follows the movement. A pointer aim cuts
  `engine.screenRay` with the plane `aim_height` above the body and keeps aiming at the spot
  under a resting cursor while the body moves. `stick`, `pointer` and `move` use one source.
- Dodge: a fixed speed (`dodge_speed`) for `dodge_seconds` along the movement, or along the
  aim when standing still, then `dodge_cooldown` before the next; event `topdown.dodge`.
  `dodging(self)` lets a game skip damage meanwhile; the kit does not touch health itself.
- All state is in `self.state.move` (velocity, aim, last pointer, dodge counters).

## Why

- The pointer arrives as recorded actions (`pointer.*`, decision 0512) and the ray comes from
  the camera's components, so a pad replay and a mouse replay are both plain recordings. The
  kit's tests show that a pad and a keyboard-and-pointer recording of the same moves end
  within 0.2 mm of each other (the pointer's values are 32-bit floats).
- A resting cursor must not take the aim back from a stick, so the pointer counts only once
  it moves; this is the usual rule in twin-stick games played with both devices.
- `MoveIntent` already carries a world velocity to the controller and caps it at its speed;
  writing it only on a change keeps the component untouched while a character stands or runs
  at full speed.

## Rejected

- Movement relative to the camera's yaw: arenas are seen from one fixed side; a game with a
  turning camera turns the stick before `drive` (the controls are a plain struct).
- Driving `CharacterInput`: it is relative to the body's facing, which follows the aim, so a
  twin-stick player would strafe wrongly.
- Invulnerability inside the kit: it would reach into the health kit's state.

## Consequences

- `CharacterController.speed` must be at least `dodge_speed`, as the prefab sets it.
- Cost: see `kit.json`.
